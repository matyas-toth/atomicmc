"""Declarative scenario specification and deterministic Protocol 772 execution engine."""

from __future__ import annotations

import dataclasses
import inspect
import re
import time
from typing import Any, Callable

from .golden import scenario_definition_hash
from .mc_protocol import ProtocolClient
from .mca_reader import read_region_box
from .normalize import normalize_slot, normalize_value
from .registries import get_catalog
from .servers import ManagedServer

DEFAULT_GAMERULES: dict[str, str] = {
    "doDaylightCycle": "false",
    "doWeatherCycle": "false",
    "doMobSpawning": "false",
    "randomTickSpeed": "0",
    "doInsomnia": "false",
    "doPatrolSpawning": "false",
    "doTraderSpawning": "false",
}


# What a new world has; a rule changed by one scenario goes back to this before the next.
RULE_DEFAULTS: dict[str, str] = {
    "doFireTick": "true", "allowFireTicksAwayFromPlayer": "false", "mobGriefing": "true", "keepInventory": "false",
    "doMobSpawning": "true", "doMobLoot": "true", "projectilesCanBreakBlocks": "true", "doTileDrops": "true",
    "doEntityDrops": "true", "commandBlockOutput": "true", "naturalRegeneration": "true", "doDaylightCycle": "true",
    "logAdminCommands": "true", "showDeathMessages": "true", "randomTickSpeed": "3", "sendCommandFeedback": "true",
    "reducedDebugInfo": "false", "spectatorsGenerateChunks": "true", "spawnRadius": "10", "disablePlayerMovementCheck": "false",
    "disableElytraMovementCheck": "false", "maxEntityCramming": "24", "doWeatherCycle": "true", "doLimitedCrafting": "false",
    "maxCommandChainLength": "65536", "maxCommandForkCount": "65536", "commandModificationBlockLimit": "32768",
    "announceAdvancements": "true", "disableRaids": "false", "doInsomnia": "true", "doImmediateRespawn": "false",
    "playersNetherPortalDefaultDelay": "80", "playersNetherPortalCreativeDelay": "0", "drowningDamage": "true",
    "fallDamage": "true", "fireDamage": "true", "freezeDamage": "true", "doPatrolSpawning": "true", "doTraderSpawning": "true",
    "doWardenSpawning": "true", "forgiveDeadPlayers": "true", "universalAnger": "false", "playersSleepingPercentage": "100",
    "blockExplosionDropDecay": "true", "mobExplosionDropDecay": "true", "tntExplosionDropDecay": "false",
    "snowAccumulationHeight": "1", "waterSourceConversion": "true", "lavaSourceConversion": "false",
    "globalSoundEvents": "true", "doVinesSpread": "true", "enderPearlsVanishOnDeath": "true", "minecartMaxSpeed": "8",
    "spawnChunkRadius": "2", "tntExplodes": "true", "locatorBar": "true",
}


@dataclasses.dataclass
class Scenario:
    """Declarative parity scenario definition."""

    id: str
    category: str
    description: str
    run_fn: Callable[["ScenarioContext"], None]
    seed: int = 42424242
    level_type: str = "flat"  # "flat" or "normal"
    difficulty: str = "normal"
    gamerules: dict[str, str] = dataclasses.field(default_factory=lambda: dict(DEFAULT_GAMERULES))
    needs_second_bot: bool = False
    needs_fresh_server: bool = False  # True for persistence/worldgen/custom-seed scenarios
    use_tick_freeze: bool = True
    generated: bool = False
    meta: dict[str, Any] = dataclasses.field(default_factory=dict)

    def definition_dict(self) -> dict[str, Any]:
        """Deterministic representation hashed into golden files to detect scenario changes."""
        src = ""
        try:
            src = inspect.getsource(self.run_fn)
        except OSError:
            src = self.run_fn.__name__
        return {
            "id": self.id,
            "category": self.category,
            "description": self.description,
            "seed": self.seed,
            "level_type": self.level_type,
            "difficulty": self.difficulty,
            "gamerules": self.gamerules,
            "needs_second_bot": self.needs_second_bot,
            "needs_fresh_server": self.needs_fresh_server,
            "use_tick_freeze": self.use_tick_freeze,
            "generated": self.generated,
            "meta": self.meta,
            "fn_source": src,
        }

    def definition_hash(self) -> str:
        return scenario_definition_hash(self.definition_dict())


class ScenarioContext:
    """Live execution context bound to one or two Protocol 772 bots and a ManagedServer."""

    def __init__(
        self,
        server: ManagedServer,
        bot: ProtocolClient,
        bot2: ProtocolClient | None,
        origin: tuple[int, int, int],
        scenario: Scenario,
    ) -> None:
        self.server = server
        self.bot = bot
        self.bot2 = bot2
        self.ox, self.oy, self.oz = origin
        self.scenario = scenario
        self.checks: dict[str, dict[str, Any]] = {}
        self.logical_tick: int = 0
        self.tick_freeze_worked: bool = False
        self.tick_step_worked: bool = False
        self._gametime_barrier: bool = True
        self.unsupported_commands: list[str] = []

    def abs_pos(self, dx: int, dy: int, dz: int) -> tuple[int, int, int]:
        return (self.ox + dx, self.oy + dy, self.oz + dz)

    def abs_fpos(self, dx: float, dy: float, dz: float) -> tuple[float, float, float]:
        return (self.ox + dx, self.oy + dy, self.oz + dz)

    def record_check(
        self,
        name: str,
        value: Any,
        *,
        kind: str = "exact",
        eps: float = 1e-5,
        tick_window: int = 0,
        alpha: float = 0.01,
    ) -> None:
        norm = normalize_value(value, self_eid=self.bot.entity_id)
        entry: dict[str, Any] = {"kind": kind, "value": norm}
        if kind == "tolerance":
            entry["eps"] = eps
        elif kind == "tick_window":
            entry["tick_window"] = tick_window
        elif kind == "distribution":
            entry["alpha"] = alpha
        self.checks[name] = entry

    def cmd(self, command: str, bot: ProtocolClient | None = None, wait: float = 0.08) -> list[str]:
        b = bot or self.bot
        start_idx = len(b.chat_log)
        b.send_command(command)
        if wait > 0:
            b.drain(wait)
        new_lines = b.chat_log[start_idx:]
        return new_lines

    def ask(self, command: str) -> list[str]:
        """Chat lines a command caused. Commands run in order, so a command with a known answer sent
        right after marks the end of the replies however busy the server is."""
        end = "commands.random.error.range_too_large"
        start = len(self.bot.chat_log)
        self.bot.send_command(command)
        self.bot.send_command("random value ..0")
        self.bot.drain_until(lambda c: any(end in x for x in c.chat_log[start:]), timeout=20.0)
        return [x for x in self.bot.chat_log[start:] if end not in x]

    def ticks(self, n: int) -> None:
        """Let the world go on for so many ticks, however long a busy server takes for them."""

        def now() -> int:
            for _ in range(5):
                m = re.findall(r"\d+", str(self.ask("time query gametime")))
                if m:
                    return int(m[-1])
            return 0

        end = now() + n
        for _ in range(200):
            left = end - now()
            if left <= 0:
                return
            self.bot.drain(left * 0.05)

    def cmd_expect_chat(
        self, command: str, bot: ProtocolClient | None = None, timeout: float = 1.0
    ) -> list[str]:
        b = bot or self.bot
        start_idx = len(b.chat_log)
        b.send_command(command)
        b.drain_until(lambda c: len(c.chat_log) > start_idx, timeout=timeout)
        b.drain(0.04)
        return b.chat_log[start_idx:]

    def freeze_ticks(self) -> bool:
        self.bot.tick_frozen = False
        self.bot.drain(0.08)
        ok = False
        for _ in range(2):
            start_idx = len(self.bot.chat_log)
            self.bot.send_command("tick freeze")
            self.bot.drain_until(lambda c: c.tick_frozen, timeout=2.5)
            self.bot.drain(0.04)
            lines = self.bot.chat_log[start_idx:]
            ok = self.bot.tick_frozen or any(
                "commands.tick.status.frozen" in l.lower() for l in lines
            )
            if ok:
                break
        if not ok:
            q_start = len(self.bot.chat_log)
            self.bot.send_command("tick query")
            self.bot.drain_until(
                lambda c: any("percentiles" in l.lower() or "frozen" in l.lower() for l in c.chat_log[q_start:]),
                timeout=1.5,
            )
            ok = self.bot.tick_frozen or any("frozen" in l.lower() for l in self.bot.chat_log[q_start:])
        if ok:
            # Only accelerate tick rate AFTER freeze is confirmed so server never runs free at 200 TPS!
            start_r = len(self.bot.chat_log)
            self.bot.send_command("tick rate 200")
            self.server.__dict__["fast"] = True
            self.bot.drain_until(
                lambda c: any("tick.rate" in l.lower() or "200" in l for l in c.chat_log[start_r:]),
                timeout=1.5,
            )
            self.bot.drain(0.04)
        self.tick_freeze_worked = ok
        if not ok:
            self.unsupported_commands.append("tick freeze")
        return ok

    def unfreeze_ticks(self) -> None:
        self.cmd("tick unfreeze", wait=0.06)

    def restart_and_reconnect(self) -> None:
        """Save world, cleanly stop & restart the server on the same data directory, and reconnect bot."""
        vhost = self.bot.virtual_host
        uname = self.bot.username
        host = self.bot.host
        port = self.bot.port
        self.cmd("tick unfreeze", wait=0.05)
        self.server.save_all()
        self.bot.close()
        if self.bot2 is not None:
            self.bot2.close()
        self.server.restart(timeout=240.0)
        self.bot = ProtocolClient.connect(host, port, username=uname, virtual_host=vhost, view_distance=4)
        self.bot.drain(0.25)
        if self.scenario.use_tick_freeze:
            self.freeze_ticks()
        self.bot.clear_capture()

    _GAMETIME_RE = re.compile(r"(?:commands\.time\.query\(|The time is )(-?\d+)")

    def _query_gametime(self) -> int | None:
        """Return world game time via `/time query gametime`; disables the step barrier if unavailable."""
        start_idx = len(self.bot.chat_log)
        self.bot.send_command("time query gametime")
        found: list[int] = []

        def _got(c: ProtocolClient) -> bool:
            for line in c.chat_log[start_idx:]:
                m = self._GAMETIME_RE.search(line)
                if m:
                    found.append(int(m.group(1)))
                    return True
                if "unknown" in line.lower() or "incorrect" in line.lower():
                    return True
            return False

        self.bot.drain_until(_got, timeout=1.5)
        if not found:
            self._gametime_barrier = False
            return None
        return found[0]

    def step_ticks(self, n: int) -> bool:
        """Advance exactly `n` server ticks using `/tick step N`."""
        if n <= 0:
            return True
        if self.tick_freeze_worked:
            gt_before = self._query_gametime() if self._gametime_barrier else None
            ev_before = len(self.bot.events)
            self.bot.send_command(f"tick step {n}")
            # Wait for step acknowledgment (`ticking_step` or chat `step.success`)
            def _ack(c: ProtocolClient) -> bool:
                for ev in c.events[ev_before:]:
                    if ev["type"] == "ticking_step":
                        return True
                    if ev["type"] == "system_chat" and "step.success" in ev.get("text", ""):
                        return True
                return False

            ok = self.bot.drain_until(_ack, timeout=1.5)
            # At 200 TPS (5ms/tick), wait full duration (7.5ms/tick + 50ms margin) so all N ticks
            # finish completely under parallel worker load, then drain `tick query` cleanly.
            self.bot.drain(max(0.055, n * 0.0075 + 0.045))
            if ok:
                q_start = len(self.bot.chat_log)
                self.bot.send_command("tick query")
                self.bot.drain_until(
                    lambda c: any(
                        "percentiles" in l.lower() or "target" in l.lower()
                        for l in c.chat_log[q_start:]
                    ),
                    timeout=1.0,
                )
            if gt_before is not None:
                # Step barrier: world game time only advances on real ticks, so wait until it has
                # advanced by exactly `n`. Replies are ordered after every packet emitted by those
                # ticks, so all block/entity updates of the stepped ticks are in hand afterwards.
                deadline = time.monotonic() + max(3.0, n * 0.05)
                while time.monotonic() < deadline:
                    gt_now = self._query_gametime()
                    if gt_now is None or gt_now >= gt_before + n:
                        break
                    self.bot.drain(0.01)
            self.bot.drain(0.025)
            if self.bot2 is not None:
                self.bot2.drain(0.015)
            self.tick_step_worked = self.tick_step_worked or ok
            self.logical_tick += n
            self.bot.server_tick = self.logical_tick
            if self.bot2 is not None:
                self.bot2.server_tick = self.logical_tick
            return ok
        else:
            # Server does not support `/tick freeze`/`/tick step` — do NOT work around silently;
            # record the missing command and let real-time drain run briefly so downstream
            # gameplay diffs are still captured.
            if "tick step" not in self.unsupported_commands:
                self.unsupported_commands.append("tick step")
            self.bot.send_command(f"tick step {n}")
            wait_s = min(n * 0.055, 1.5)
            self.bot.drain(wait_s)
            if self.bot2 is not None:
                self.bot2.drain(0.05)
            self.logical_tick += n
            self.bot.server_tick = self.logical_tick
            if self.bot2 is not None:
                self.bot2.server_tick = self.logical_tick
            return False

    def setup_arena(self) -> None:
        """Prepare clean deterministic environment at `(self.ox, self.oy, self.oz)`."""
        if self.bot.open_window_id:
            self.bot.send_container_close(self.bot.open_window_id)
            self.bot.open_window_id = 0
            self.bot.open_window_slots = []
        self.bot.clear_capture()
        if self.bot2 is not None:
            self.bot2.clear_capture()
        # Unfreeze cleanly during setup commands and wait for ack
        self.cmd_expect_chat("tick unfreeze", timeout=0.8)
        if not self.scenario.use_tick_freeze and self.server.__dict__.get("fast"):
            # Scenarios that step through frozen ticks speed them up.
            self.cmd("tick rate 20", wait=0.04)
            self.server.__dict__["fast"] = False
        self.cmd(f"difficulty {self.scenario.difficulty}", wait=0.04)
        touched = self.server.__dict__.setdefault("touched_rules", set())
        for b in (self.bot, self.bot2):
            if b is not None:
                touched |= b.touched_rules
                b.touched_rules.clear()
        for gr in sorted((touched & RULE_DEFAULTS.keys()) - self.scenario.gamerules.keys()):
            self.cmd(f"gamerule {gr} {RULE_DEFAULTS[gr]}", wait=0.02)
        touched.clear()
        for gr, val in self.scenario.gamerules.items():
            self.cmd(f"gamerule {gr} {val}", wait=0.02)
        self.cmd("time set 6000", wait=0.02)
        self.cmd("weather clear", wait=0.02)

        # Clear what the previous scenario left while its chunks are still loaded: the fresh player
        # would otherwise pick up old experience orbs on arrival.
        self._clear_entities()
        # Teleport player(s) to fresh arena cell and wait for chunk to load BEFORE filling floor!
        self.fresh_player(self.bot)
        if self.bot2 is not None:
            self.fresh_player(self.bot2)
        self._heard()
        self.bot.blocks_seen.clear()
        self.cmd(f"tp {self.bot.username} {self.ox + 0.5} {self.oy} {self.oz + 0.5} 0 0", wait=0.12)
        self.bot.send_move(self.ox + 0.5, float(self.oy), self.oz + 0.5, 0.0, 0.0, True)
        target_chunk = (self.ox // 16, self.oz // 16)
        self.bot.drain_until(lambda c: target_chunk in c.chunks, timeout=3.0)
        if self.scenario.level_type == "flat":
            # Build clean 17x17 stone floor at y-1 and clear air box above it so arenas are 100% identical
            self.cmd(f"fill {self.ox - 8} {self.oy - 2} {self.oz - 8} {self.ox + 8} {self.oy - 1} {self.oz + 8} stone", wait=0.06)
            self.cmd(f"fill {self.ox - 8} {self.oy} {self.oz - 8} {self.ox + 8} {self.oy + 12} {self.oz + 8} air", wait=0.06)
        self._clear_entities()
        self.reset_player(self.bot, self.ox + 0.5, float(self.oy), self.oz + 0.5)
        if self.bot2 is not None:
            self.reset_player(self.bot2, self.ox + 2.5, float(self.oy), self.oz + 0.5)
        self._heard()
        # Advancements are announced once: every scenario gets them anew.
        self.cmd_expect_chat("advancement revoke @a everything", timeout=1.0)
        self.bot.drain(0.1)

        # Freeze ticks if scenario uses tick-stepping
        self.logical_tick = 0
        self.bot.server_tick = 0
        if self.bot2 is not None:
            self.bot2.server_tick = 0
        if self.scenario.use_tick_freeze:
            self.freeze_ticks()
        self.bot.clear_capture()
        if self.bot2 is not None:
            self.bot2.clear_capture()

    def _heard(self) -> None:
        """Now and then Paper takes the chat of a respawned client for switched off, and drops its
        commands, until it hears the client's options again."""
        end = "commands.random.error.range_too_large"
        for _ in range(20):
            start = len(self.bot.chat_log)
            self.bot.send_command("random value ..0")
            self.bot.drain_until(lambda c: any(end in x or "chat.disabled" in x for x in c.chat_log[start:]), timeout=2.0)
            if any(end in x for x in self.bot.chat_log[start:]):
                return
            self.bot._send_packet(0x0D, bytes([5, *b"en_us", 4, 0, 1, 0x7F, 1, 0, 1, 0]))

    def _clear_entities(self) -> None:
        # Teleport leftover mobs into the void first so `/kill` never drops ghost XP orbs/items!
        near = f"@e[type=!player,x={self.ox},y={self.oy},z={self.oz},distance=..28]"
        self.cmd(f"tp {near} {self.ox} -200 {self.oz}", wait=0.04)
        self.cmd(f"kill {near}", wait=0.05)

    def respawn_if_dead(self, bot: ProtocolClient | None = None) -> None:
        b = bot or self.bot
        if b.health <= 0.0:
            b.send_client_command(0)  # PERFORM_RESPAWN
            b.drain_until(lambda c: c.health > 0.0, timeout=2.0)
            b.drain(0.08)

    def fresh_player(self, bot: ProtocolClient) -> None:
        """Kill and respawn the player. No command resets exhaustion, saturation, the food timer
        or the total experience, so without this a scenario would see what earlier ones left."""
        self.respawn_if_dead(bot)
        self.cmd(f"gamemode survival {bot.username}", wait=0.02)
        self.cmd(f"clear {bot.username}", wait=0.02)
        self.cmd(f"xp set {bot.username} 0 levels", wait=0.02)
        self.cmd(f"xp set {bot.username} 0 points", wait=0.02)
        self.cmd(f"kill {bot.username}", wait=0.0)
        bot.drain_until(lambda c: c.health <= 0.0, timeout=2.0)
        self.respawn_if_dead(bot)

    def reset_player(self, bot: ProtocolClient, x: float, y: float, z: float) -> None:
        self.respawn_if_dead(bot)
        self.cmd(f"gamemode survival {bot.username}", wait=0.03)
        self.cmd(f"clear {bot.username}", wait=0.03)
        self.cmd(f"effect clear {bot.username}", wait=0.03)
        self.cmd(f"xp set {bot.username} 0 points", wait=0.02)
        self.cmd(f"xp set {bot.username} 0 levels", wait=0.02)
        bot.drain_until(lambda c: c.xp_total == 0 and c.xp_level == 0, timeout=0.5)
        # Restore full 20 HP and 20 food via instant_health + saturation
        self.cmd(f"effect give {bot.username} instant_health 1 10 true", wait=0.02)
        self.cmd(f"effect give {bot.username} saturation 1 20 true", wait=0.02)
        self.cmd(f"tp {bot.username} {x} {y} {z} 0 0", wait=0.06)
        bot.send_move(x, y, z, 0.0, 0.0, True)
        bot.drain(0.1)

    def setblock(self, dx: int, dy: int, dz: int, block: str) -> tuple[int, int, int]:
        x, y, z = self.abs_pos(dx, dy, dz)
        self.cmd(f"setblock {x} {y} {z} {block}", wait=0.04)
        return (x, y, z)

    def fill(self, x0: int, y0: int, z0: int, x1: int, y1: int, z1: int, block: str) -> None:
        ax0, ay0, az0 = self.abs_pos(x0, y0, z0)
        ax1, ay1, az1 = self.abs_pos(x1, y1, z1)
        self.cmd(f"fill {ax0} {ay0} {az0} {ax1} {ay1} {az1} {block}", wait=0.05)

    def give(self, item: str, count: int = 1, bot: ProtocolClient | None = None) -> None:
        b = bot or self.bot
        base_item = item.split("[", 1)[0]
        full = base_item if base_item.startswith("minecraft:") else f"minecraft:{base_item}"
        ev_before = len(b.events)
        self.cmd(f"give {b.username} {item} {count}", wait=0.04)
        b.drain_until(
            lambda c: any(
                ev["type"] == "container_set_slot" and (ev.get("item") or {}).get("item") == full
                for ev in c.events[ev_before:]
            )
            or any(s is not None and s.get("item") == full for s in c.player_inventory),
            timeout=1.2,
        )

    def select_hotbar_item(self, item_name: str, bot: ProtocolClient | None = None) -> int:
        b = bot or self.bot
        full = item_name if item_name.startswith("minecraft:") else f"minecraft:{item_name}"
        for i in range(9):
            slot = b.player_inventory[36 + i] if len(b.player_inventory) > 36 + i else None
            if slot is not None and slot.get("item") == full:
                b.send_set_held_slot(i)
                b.drain(0.03)
                return i
        b.send_set_held_slot(0)
        b.drain(0.03)
        return 0

    def summon(
        self, entity: str, dx: float, dy: float, dz: float, nbt: str = ""
    ) -> int | None:
        x, y, z = self.abs_fpos(dx, dy, dz)
        clean = entity[10:] if entity.startswith("minecraft:") else entity
        full = f"minecraft:{clean}"
        ev_start = len(self.bot.events)
        cmd_s = f"summon {clean} {x} {y} {z}" + (f" {nbt}" if nbt else "")
        self.cmd(cmd_s, wait=0.06)
        # When ticks are frozen, ChunkMap.tick() only broadcasts CB_ADD_ENTITY during a tick step!
        if self.tick_freeze_worked:
            self.step_ticks(1)
        self.bot.drain_until(
            lambda c: any(
                ev["type"] == "add_entity" and ev.get("entity_type") == full
                for ev in c.events[ev_start:]
            ),
            timeout=0.8,
        )
        for ev in reversed(self.bot.events[ev_start:]):
            if ev["type"] == "add_entity" and ev.get("entity_type") == full:
                return ev["entity_id"]
        return None

    def query_data_get(self, target: str, path: str = "") -> str:
        """Execute `/data get <target> [path]` and return the raw chat response line."""
        t = target.strip()
        if not t.startswith(("entity ", "block ", "storage ")):
            t = f"entity {t}"
        cmd_s = f"data get {t}" + (f" {path}" if path else "")
        self.bot.drain(0.01)
        start_idx = len(self.bot.chat_log)
        self.bot.send_command(cmd_s)

        def _is_data_reply(line: str) -> bool:
            ll = line.lower()
            return (
                "commands.data." in ll
                or "has the following" in ll
                or "notfound" in ll
                or "no entity" in ll
                or "found no" in ll
                or "unknown" in ll
                or "not a block entity" in ll
            )

        # Generous reply timeout: right after a restart the server can be busy loading chunks/entities.
        # A server that never answers still yields <NO_RESPONSE>, so this does not loosen the check.
        self.bot.drain_until(
            lambda c: any(_is_data_reply(l) for l in c.chat_log[start_idx:]),
            timeout=5.0,
        )
        lines = self.bot.chat_log[start_idx:]
        matching = [l for l in lines if _is_data_reply(l)]
        if matching:
            return matching[-1]
        if lines:
            return lines[-1]
        self.unsupported_commands.append("data get")
        return "<NO_RESPONSE>"

    def query_attribute_get(self, target: str, attribute: str) -> float | None:
        """Execute `/attribute <target> <attribute> get` and parse the returned float value."""
        self.bot.drain(0.01)
        start_idx = len(self.bot.chat_log)
        self.bot.send_command(f"attribute {target} {attribute} get")

        def _is_attr_reply(line: str) -> bool:
            ll = line.lower()
            return "commands.attribute." in ll or "attribute " in ll or "notfound" in ll or "unknown" in ll

        self.bot.drain_until(
            lambda c: any(_is_attr_reply(l) for l in c.chat_log[start_idx:]),
            timeout=0.7,
        )
        lines = self.bot.chat_log[start_idx:]
        matching = [l for l in lines if _is_attr_reply(l)]
        if not matching:
            if not lines:
                self.unsupported_commands.append("attribute get")
            return None
        txt = matching[-1]
        if "notfound" in txt.lower() or "no_such" in txt.lower() or "unknown" in txt.lower():
            return None
        # Paper: "commands.attribute.value.get.success(OracleA, attribute.name.max_health, 20.0)"
        nums = re.findall(r"-?\d+(?:\.\d+)?", txt)
        if not nums:
            return None
        try:
            return float(nums[-1])
        except ValueError:
            return None

    def query_block_state_via_execute(self, dx: int, dy: int, dz: int, expected_block: str) -> bool:
        x, y, z = self.abs_pos(dx, dy, dz)
        lines = self.cmd_expect_chat(
            f"execute if block {x} {y} {z} {expected_block} run say BLOCK_MATCH_YES",
            timeout=0.5,
        )
        return any("BLOCK_MATCH_YES" in l for l in lines)

    def get_block(self, dx: int, dy: int, dz: int) -> str | None:
        x, y, z = self.abs_pos(dx, dy, dz)
        return self.bot.get_block_from_chunks(x, y, z)

    def snapshot_inventory(self, bot: ProtocolClient | None = None) -> dict[str, Any]:
        b = bot or self.bot
        non_empty = {}
        for idx, s in enumerate(b.player_inventory):
            ns = normalize_slot(s)
            if ns is not None:
                non_empty[str(idx)] = ns
        return {
            "slots": non_empty,
            "cursor": normalize_slot(b.cursor),
        }

    def snapshot_open_container(self) -> dict[str, Any]:
        non_empty = {}
        for idx, s in enumerate(self.bot.open_window_slots):
            ns = normalize_slot(s)
            if ns is not None:
                non_empty[str(idx)] = ns
        return {
            "menu_type": self.bot.open_window_type,
            "slots": non_empty,
            "cursor": normalize_slot(self.bot.cursor),
            "properties": {str(k): v for k, v in sorted(self.bot.container_properties.items())},
        }

    def observe_mca_box(
        self, x0: int, y0: int, z0: int, x1: int, y1: int, z1: int, dim_subdir: str = ""
    ) -> dict[str, Any]:
        self.server.save_all()
        ax0, ay0, az0 = self.abs_pos(x0, y0, z0)
        ax1, ay1, az1 = self.abs_pos(x1, y1, z1)
        raw = read_region_box(self.server.world_dir, ax0, ay0, az0, ax1, ay1, az1, dim_subdir=dim_subdir)
        # Re-key coordinates relative to arena origin so scenarios are position-invariant!
        rel_blocks: dict[str, str] = {}
        for k, v in raw["blocks"].items():
            bx, by, bz = (int(p) for p in k.split(","))
            rel_blocks[f"{bx - self.ox},{by - self.oy},{bz - self.oz}"] = v
        rel_bes = []
        for be in raw["block_entities"]:
            be2 = dict(be)
            if "x" in be2:
                be2["x"] = int(be2["x"]) - self.ox
            if "y" in be2:
                be2["y"] = int(be2["y"]) - self.oy
            if "z" in be2:
                be2["z"] = int(be2["z"]) - self.oz
            rel_bes.append(be2)
        rel_ents = []
        for ent in raw["entities"]:
            e2 = dict(ent)
            if "Pos" in e2 and len(e2["Pos"]) == 3:
                e2["Pos"] = [
                    round(float(e2["Pos"][0]) - self.ox, 4),
                    round(float(e2["Pos"][1]) - self.oy, 4),
                    round(float(e2["Pos"][2]) - self.oz, 4),
                ]
            rel_ents.append(e2)
        return {
            "mca_present": raw["mca_present"],
            "blocks": rel_blocks,
            "block_entities": rel_bes,
            "entities": rel_ents,
        }

    def capture_worldgen_chunks(
        self,
        dimension: str,
        chunk_coords: list[tuple[int, int]],
        structure_queries: list[str],
    ) -> dict[str, Any]:
        """Teleport into `dimension`, load `chunk_coords`, and capture full block-state, biome, heightmap & structure data."""
        cat = get_catalog()
        dim_id = f"minecraft:{dimension}" if not dimension.startswith("minecraft:") else dimension
        # Creative mode prevents bot dying in Nether lava or End void during worldgen inspection.
        # Keep ticks UNFROZEN while loading chunks so Paper's chunk loader streams all 4/4 chunks!
        # Only clear cached chunks when switching dimensions — if already in `overworld`,
        # Paper already sent initial chunks around (0,0) during login and won't resend them!
        self.respawn_if_dead(self.bot)
        self.cmd(f"gamemode creative {self.bot.username}", wait=0.05)
        self.cmd("tick unfreeze", wait=0.05)
        if self.bot.dimension != dim_id:
            self.bot.chunks.clear()
        self.bot.blocks_seen.clear()
        self.cmd(f"execute in {dim_id} run tp {self.bot.username} 8 100 8", wait=0.5)
        self.bot.send_move(8.0, 100.0, 8.0, 0.0, 0.0, False)
        self.bot.drain_until(
            lambda c: all(k in c.chunks for k in chunk_coords), timeout=20.0
        )

        captured_chunks: dict[str, Any] = {}
        for cx, cz in chunk_coords:
            if (cx, cz) not in self.bot.chunks:
                self.cmd(f"execute in {dim_id} run tp {self.bot.username} {cx * 16 + 8} 100 {cz * 16 + 8}", wait=0.5)
                self.bot.send_move(float(cx * 16 + 8), 100.0, float(cz * 16 + 8), 0.0, 0.0, False)
                self.bot.drain_until(lambda c, k=(cx, cz): k in c.chunks, timeout=25.0)
            ch = self.bot.chunks.get((cx, cz))
            if ch is None:
                continue
            blocks_flat: list[int] = []
            for sec in ch["sections_blocks"]:
                blocks_flat.extend(sec)
            biomes_flat: list[int] = []
            for sec in ch["sections_biomes"]:
                biomes_flat.extend(sec)
            hm = ch["heightmaps"].get("WORLD_SURFACE") or ch["heightmaps"].get("MOTION_BLOCKING") or []
            if not hm:
                min_y = ch["min_y"]
                n_sec = len(ch["sections_blocks"])
                hm = []
                for lz in range(16):
                    for lx in range(16):
                        top = min_y
                        for si in range(n_sec - 1, -1, -1):
                            sec = ch["sections_blocks"][si]
                            found = False
                            for ly in range(15, -1, -1):
                                st = sec[ly * 256 + lz * 16 + lx]
                                if st != 0:
                                    top = min_y + si * 16 + ly + 1
                                    found = True
                                    break
                            if found:
                                break
                        hm.append(top)
            captured_chunks[f"{cx},{cz}"] = {
                "blocks": blocks_flat,
                "biomes": biomes_flat,
                "heightmap": hm,
            }

        # Always teleport back to canonical origin (8, 100, 8) before `/locate structure`
        # so structure search origin is 100% identical across every run!
        self.cmd(f"execute in {dim_id} run tp {self.bot.username} 8 100 8", wait=0.3)
        self.bot.send_move(8.0, 100.0, 8.0, 0.0, 0.0, False)
        self.bot.drain(0.1)

        struct_results: dict[str, Any] = {}
        for st_name in structure_queries:
            start_idx = len(self.bot.chat_log)
            self.bot.send_command(f"locate structure minecraft:{st_name}")
            self.bot.drain_until(
                lambda c: any(
                    "locate.structure" in l.lower() or "could not find" in l.lower() or "unknown" in l.lower()
                    for l in c.chat_log[start_idx:]
                ),
                timeout=8.0,
            )
            lines = self.bot.chat_log[start_idx:]
            matching = [
                l for l in lines
                if "locate.structure" in l.lower() or "could not find" in l.lower() or "unknown" in l.lower()
            ]
            txt = matching[-1] if matching else (lines[-1] if lines else "<NO_RESPONSE>")
            m = re.search(r"(-?\d+),\s*(?:~|-?\d+),\s*(-?\d+)", txt)
            if m:
                struct_results[st_name] = [int(m.group(1)), int(m.group(2))]
            else:
                struct_results[st_name] = txt[:120]

        return {
            "seed": self.scenario.seed,
            "dimension": dim_id,
            "chunks": captured_chunks,
            "structures": struct_results,
        }
