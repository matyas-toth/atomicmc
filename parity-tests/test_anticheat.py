"""Acceptance test of the plugin `anticheat`: honest clients never notice it, cheating ones get nowhere.

The honest ones move like the vanilla client: the same speed, friction, gravity and steps."""

import math
import re
import select
import shutil
import subprocess
import time
import unittest
from pathlib import Path

import test_layout as layout
from harness import mc_protocol as mc

PLUGINS = Path(__file__).resolve().parent.parent / "plugins"
TARGET = "wasm32-unknown-unknown"
FLOOR = -60.0
ENTITY_EVENT, EXPLODE, MOTION, MOVE_VEHICLE = 0x1E, 0x20, 0x5E, 0x32


class Body:
    """A client that knows the blocks of its lane and how players move among them."""

    def __init__(self, test, admin, n):
        self.name, self.boxes, self.pulled, self.highest = f"Mover{n}", [], 0, FLOOR
        self.x, self.y, self.z = n * 100 + 0.5, FLOOR, 0.5
        self.v, self.ground, self.speed, self.jump, self.sprints = [0.0] * 3, True, 0.1, 0.42, False
        self.admin, self.test, self.x0 = admin, test, n * 100
        self.floors = [(-1000.0, -1e6, FLOOR, 1e6, 0.6)]
        self.bot = test.connect(self.name)
        self.bot.packet_tap = self
        self.mail, self.delay, self.answers, self.lies = [], 0.0, False, False
        self.fisher, self.reeled = None, 0
        x = self.x0
        self.run(f"forceload add {x - 4} -16 {x + 4} 130", "forceload")
        self.run(f"effect give {self.name} resistance 1000 4 true", "effect")
        self.run(f"tp {self.name} {self.x} {self.y} {self.z} 0 0", "teleport")
        for z in range(-10, 130, 35):
            admin.send_command(f"fill {x - 4} -60 {z} {x + 4} -35 {z + 34} air")
        admin.drain(0.2)
        self.bot.drain(0.6)
        self.pulled = 0

    def run(self, command, expected):
        self.test.command(self.admin, command, expected)

    def box(self, y0, z0, y1, z1, block, slip=0.6, state="", solid=True):
        """Blocks across the lane, for the server and for the client."""
        x = self.x0
        self.admin.send_command(f"fill {x - 3} {math.floor(y0)} {z0} {x + 3} {math.ceil(y1) - 1} {z1 - 1} {block}{state}")
        self.admin.drain(0.05)
        if solid:
            self.boxes.append((y0, z0, y1, z1, slip))

    def add(self, pid, payload):
        r = mc.PacketReader(payload)
        if pid == mc.CB_PLAYER_POSITION:
            self.pulled += 1
            r.read_varint()
            self.x, self.y, self.z = r.read_f64(), r.read_f64(), r.read_f64()
            self.v = [0.0] * 3
            self.answers = True
        elif pid == MOTION and r.read_varint() == self.bot.entity_id:
            self.v = [r.read_i16() / 8000 for _ in range(3)]
        elif pid == EXPLODE:
            r.read_bytes(24)
            if r.read_bool():
                self.v = [a + r.read_f64() for a in self.v]
        elif pid == ENTITY_EVENT and self.fisher and payload[4] == 31:
            # `FishingHook.pullEntity`, which the client of who is on the hook does by itself. The hook is in its chest.
            f, self.reeled = self.fisher, self.reeled + 1
            hook = (self.x, self.y + 1.8 * 0.8, self.z)
            self.v = [v + (a - b) * 0.1 for v, a, b in zip(self.v, (f.x, f.y, f.z), hook)]
        elif pid == MOVE_VEHICLE:
            self.pulled += 1
            self.x, self.y, self.z = r.read_f64(), r.read_f64(), r.read_f64()
            self.v = [0.0] * 3
            self.bot.send_move_vehicle(self.x, self.y, self.z, on_ground=False)

    def solids(self):
        yield from self.floors
        yield from self.boxes

    def collide(self, y, z, dy, dz):
        for y0, z0, y1, z1, _ in self.solids():
            if z + 0.3 > z0 + 1e-7 and z - 0.3 < z1 - 1e-7:
                if dy < 0 and y >= y1 - 1e-7:
                    dy = max(dy, y1 - y)
                elif dy > 0 and y + 1.8 <= y0 + 1e-7:
                    dy = min(dy, y0 - y - 1.8)
        y += dy
        for y0, z0, y1, z1, _ in self.solids():
            if y + 1.8 > y0 + 1e-7 and y < y1 - 1e-7:
                if dz > 0 and z + 0.3 <= z0 + 1e-7:
                    dz = min(dz, z0 - z - 0.3)
                elif dz < 0 and z - 0.3 >= z1 - 1e-7:
                    dz = max(dz, z1 - z + 0.3)
        return dy, dz

    def tick(self, ahead=1.0, sprint=True, jump=False):
        """One tick of `LivingEntity.travel`, straight to the south."""
        v = [0.0 if abs(a) < 0.003 else a for a in self.v]
        if sprint != self.sprints:
            self.sprints = sprint
            self.bot.send_player_command(1 if sprint else 2)
        slip = 1.0
        if self.ground:
            slip = next((s for y0, z0, y1, z1, s in reversed(list(self.solids())) if y0 <= self.y - 0.5 < y1 and z0 <= self.z < z1), 0.6)
            if jump:
                v[1] = max(v[1], self.jump)
                if sprint:
                    v[2] += 0.2
        speed = self.speed * (1.3 if sprint else 1.0)
        keys = speed * 0.21600002 / slip ** 3 if self.ground else 0.02 * (1.3 if sprint else 1.0)
        v[2] += ahead * 0.98 * keys
        dy, dz = self.collide(self.y, self.z, v[1], v[2])
        if abs(dz - v[2]) > 1e-9 and (self.ground or dy != v[1] and v[1] < 0):
            up, _ = self.collide(self.y, self.z, 0.6, 0.0)
            _, over = self.collide(self.y + up, self.z, 0.0, v[2])
            if abs(over) > abs(dz):
                down, _ = self.collide(self.y + up, self.z + over, -up, 0.0)
                dy, dz = up + down, over
        landed = dy != v[1] and v[1] < 0
        wall = abs(dz - v[2]) > 1e-9
        before = self.v
        self.x, self.y, self.z = self.x + v[0], self.y + dy, self.z + dz
        if dy != v[1]:
            v[1] = 0.0
        if wall:
            v[2] = 0.0
        self.v = [v[0] * slip * 0.91, (v[1] - 0.08) * 0.98, v[2] * slip * 0.91]
        self.ground = landed
        self.send()
        return before

    def send(self, wait=True):
        # Meteor's NoFall says that it stands as soon as it falls fast.
        self.bot.send_move(self.x, self.y, self.z, on_ground=self.ground or self.lies and self.v[1] < -0.5)
        self.bot.send_tick_end()

    def hear(self):
        """Reads what is there. Only for a connection that has something."""
        packet = self.bot._recv_packet(timeout=0.001)
        while packet is not None:
            self.mail.append((time.monotonic() + self.delay, packet))
            packet = self.bot._try_pop_packet()
        self.read()

    def read(self):
        """Takes in what has arrived. Like the game, it answers a teleport with a movement of its own."""
        while self.mail and self.mail[0][0] <= time.monotonic():
            self.bot._handle_play_packet(*self.mail.pop(0)[1])
            if self.answers:
                self.answers = False
                self.bot.send_move(self.x, self.y, self.z, 0.0, 0.0, on_ground=False)


def play(bodies, ticks, act):
    """Lets everybody act once per tick. One wait is for all of them: on Windows even the shortest takes 15 ms."""
    socks = {b.bot.sock: b for b in bodies}
    start = time.monotonic()
    for i in range(ticks):
        for b in bodies:
            b.read()
            act(b, i)
            b.highest = max(b.highest, b.y)
        left = 0.0
        while True:
            for sock in select.select(list(socks), [], [], left)[0]:
                socks[sock].hear()
            left = start + (i + 1) * 0.05 - time.monotonic()
            if left <= 0:
                break
    took = (time.monotonic() - start) / ticks
    assert took < 0.07, f"a tick took {took * 1000:.0f} ms instead of 50, so this says nothing about the plugin"
    end = time.monotonic() + 0.2 + max(b.delay for b in bodies)
    while (left := end - time.monotonic()) > 0:
        for sock in select.select(list(socks), [], [], min(left, 0.02))[0]:
            socks[sock].hear()
        for b in bodies:
            b.read()


class AnticheatTest(layout.ServerTest):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "--release", "--locked", "--target", TARGET, "-p", "anticheat"], cwd=PLUGINS, check=True)

    def begin(self, plugin=True, **config):
        """A flat server where Paper's own kick for hovering does not get in the way."""
        (self.root / "plugins").mkdir()
        shutil.copyfile(PLUGINS / "target" / TARGET / "release/anticheat.wasm", self.root / "plugins/anticheat.wasm")
        settings = "".join(f"{k} = {str(v).lower()}\n" for k, v in config.items())
        (self.root / "server.toml").write_text(
            f'bind = "{layout.HOST}:{layout.PORT}"\nmetrics_bind = "{layout.HOST}:{layout.METRICS}"\nonline_mode = false\n'
            f'plugins = {["anticheat"] if plugin else []}\n[gameplay]\n'
            f'level_type = "flat"\ndifficulty = "easy"\nspawn_monsters = false\nallow_flight = true\n'
            + (f"[plugin.anticheat.config]\n{settings}" if plugin else ""), encoding="utf-8")
        self.start()
        self.console(f"op {layout.ADMIN}", layout.ADMIN)
        admin = self.connect()
        self.command(admin, f"gamemode spectator {layout.ADMIN}", "gamemode")
        return admin

    def test_honest_players_do_not_notice(self):
        admin = self.begin()
        names = ["walk", "sprint_jump", "ice", "stairs", "fall", "hit", "blast", "fast", "lag", "wall", "ceiling", "slows"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        b = bodies["ice"]
        b.box(-61, -10, -60, 125, "blue_ice", 0.989)
        b = bodies["stairs"]
        for k in range(12):
            b.box(-60, 4 + 2 * k, -59.5 + k * 0.5, 6 + 2 * k, "stone_slab" if k == 0 else "stone")
        b.boxes.clear()
        for k in range(12):
            y, z = -60 + k // 2, 4 + 2 * k
            admin.send_command(f"fill {b.x0 - 3} -60 {z} {b.x0 + 3} -35 {z + 1} air")
            if k // 2:
                b.box(-60, z, y, z + 2, "stone")
            if k % 2 == 0:
                b.box(y, z, y + 0.5, z + 2, "stone_slab")
            else:
                b.box(y, z, y + 1, z + 2, "stone")
        b = bodies["fall"]
        b.run(f"tp {b.name} {b.x} 60 0.5 0 0", "teleport")
        b.bot.drain(0.3)
        b.ground = False
        b = bodies["fast"]
        b.run(f"effect give {b.name} speed 100 4 true", "effect")
        b.run(f"effect give {b.name} jump_boost 100 2 true", "effect")
        b.speed, b.jump = 0.1 * 2.0, 0.42 + 0.3
        bodies["wall"].box(-60, 8, -56, 9, "stone")
        bodies["ceiling"].box(-58, 0, -57, 125, "stone")
        for b in bodies.values():
            b.bot.drain(0.1)
            b.pulled, b.answers = 0, False
        start = {name: b.z for name, b in bodies.items()}

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            if name == "walk":
                b.tick(sprint=i > 40, ahead=0 if i % 50 > 40 else 1)
            elif name == "fall":
                b.tick(ahead=1 if i > 5 else 0)
            elif name in ("hit", "blast"):
                if i % 40 == 10:
                    if name == "hit":
                        admin.send_command(f"execute at {b.name} run summon wind_charge ~ ~1 ~-0.6 {{Motion:[0.0,-0.4,0.3]}}")
                    else:
                        admin.send_command(f"execute at {b.name} run summon tnt ~ ~ ~-1 {{fuse:1}}")
                b.tick(ahead=0.3)
            elif name == "lag":
                # The connection hangs for two seconds, then everything comes at once.
                if 30 <= i < 70:
                    return
                for _ in range(41 if i == 70 else 1):
                    b.tick(jump=True)
            elif name == "slows":
                b.tick(ahead=[1, 1, -1, 0][i // 7 % 4], sprint=i // 7 % 4 == 0, jump=i % 25 == 3)
            else:
                b.tick(jump=name != "stairs")

        play(list(bodies.values()), 160, act)
        admin.drain(0.1)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z - start[name], 1), round(b.y, 1)) for name, b in bodies.items()})
        self.assertEqual({name: b.pulled for name, b in bodies.items()}, dict.fromkeys(names, 0), [x for x in log.splitlines() if "anticheat" in x])
        self.assertGreater(bodies["ice"].z, 60)
        self.assertGreater(bodies["stairs"].highest, FLOOR + 5)

    def test_honest_riders_climbers_and_swimmers(self):
        admin = self.begin()
        names = ["horse", "boat", "boat_falls", "ladder", "water", "slime", "glide", "levitation", "slow_falling",
                 "dives", "vines", "web", "scaffolding", "bounces", "kelp"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, kind in (("horse", "horse"), ("boat", "oak_boat"), ("boat_falls", "oak_boat")):
            b = bodies[name]
            if name == "boat":
                b.box(-61, -5, -60, 120, "water", solid=False)
            if name == "boat_falls":
                b.run(f"tp {b.name} {b.x} 40 0.5 0 0", "teleport")
                b.bot.drain(0.3)
            nbt = '{Tame:1b,equipment:{saddle:{id:"saddle",count:1}},attributes:[{id:"movement_speed",base:0.3375},{id:"jump_strength",base:1.0}],Tags:["%s"]}' % b.name
            b.run(f"execute at {b.name} run summon {kind} ~ ~ ~ {nbt}", "summon")
            b.run(f"ride {b.name} mount @e[tag={b.name},limit=1]", "ride")
        b = bodies["ladder"]
        b.box(-60, 2, -40, 3, "stone")
        b.box(-60, 1, -40, 2, "ladder", state="[facing=north]", solid=False)
        b = bodies["water"]
        b.box(-60, -5, -45, 60, "water", solid=False)
        b = bodies["slime"]
        b.box(-61, -5, -60, 60, "slime_block", solid=False)
        # In and out of a pool, again and again
        bodies["dives"].box(-63, 3, -60, 120, "water", solid=False)
        b = bodies["dives"]
        b.floors = [(-1000.0, -1e6, FLOOR, 3.0, 0.6), (-1000.0, 3.0, -63.0, 1e6, 0.6)]
        for z in range(10, 120, 10):
            b.box(-63, z, -60, z + 3, "stone")
        b = bodies["vines"]
        b.box(-60, 1, -50, 2, "stone")
        admin.send_command(f"fill {b.x0 - 3} -60 0 {b.x0 + 3} -51 0 vine[south=true]")
        bodies["web"].box(-52, -3, -51, 4, "cobweb", solid=False)
        bodies["scaffolding"].box(-60, -3, -50, 4, "scaffolding", state="[distance=0]", solid=False)
        # Nothing but kelp around the player, and water around that
        bodies["kelp"].box(-60, -3, -36, 5, "water", solid=False)
        bodies["kelp"].box(-60, 0, -36, 1, "kelp_plant", solid=False)
        bodies["bounces"].box(-61, -5, -60, 60, "slime_block", solid=False)
        for name, height in (("web", -45), ("scaffolding", -50), ("bounces", -10), ("slime", -40), ("glide", 100), ("slow_falling", -30)):
            b = bodies[name]
            b.run(f"tp {b.name} {b.x} {height} 0.5 0 0", "teleport")
        b = bodies["glide"]
        b.run(f"item replace entity {b.name} armor.chest with elytra", "item")
        bodies["levitation"].run(f"effect give {bodies['levitation'].name} levitation 100 1 true", "effect")
        bodies["slow_falling"].run(f"effect give {bodies['slow_falling'].name} slow_falling 100 0 true", "effect")
        for name, b in bodies.items():
            b.bot.drain(0.2)
            b.pulled, b.answers, b.v, b.ground = 0, False, [0.0] * 3, b.y == FLOOR
        start = {name: b.z for name, b in bodies.items()}
        glides = bodies["glide"]

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            v = b.v
            if name in ("horse", "boat", "boat_falls"):
                if name == "horse":
                    # Sprints at the speed of the fastest horses, and leaps as high as they can.
                    if b.y <= FLOOR:
                        v[1] = 1.0 if i % 30 == 5 else 0.0
                    v[2] = 0.73
                elif name == "boat":
                    v[2] = min(v[2] * 0.9 + 0.04, 0.4)
                b.y, b.z = max(b.y + v[1], FLOOR), b.z + v[2]
                if b.y > FLOOR:
                    v[1] = (v[1] - 0.08) * 0.98 if name == "horse" else v[1] - 0.04
                b.bot.send_move_vehicle(b.x, b.y, b.z, on_ground=b.y <= FLOOR)
            elif name == "ladder":
                b.z = min(b.z + 0.1, 1.5)
                b.y = min(b.y + (0.1176 if i < 90 else -0.15), -41) if b.z == 1.5 else b.y
                b.y, b.ground = max(b.y, FLOOR), False
                b.send()
            elif name == "water":
                # Swims at its best, then up and out of the water.
                if not b.sprints:
                    b.sprints = True
                    b.bot.send_player_command(1)
                b.y = min(b.y + 0.1, -45.2) if i % 60 > 20 else b.y
                v[2] = v[2] * 0.9 + 0.0196
                b.z += v[2]
                b.send()
            elif name == "dives":
                # `travelInWater`, with the jump key held
                if b.y > -60.111 or b.z + 0.3 <= 3:
                    b.tick(sprint=False, jump=i % 7 == 0)
                    return
                v[1] += 0.04 if i % 40 > 12 else 0.0
                v[2] += 0.02
                dy, dz = b.collide(b.y, b.z, v[1], v[2])
                wall = abs(dz - v[2]) > 1e-9
                b.ground = False
                b.y, b.z = b.y + dy, b.z + dz
                b.v = [0.0, v[1] * 0.8 - 0.005, 0.0 if wall else v[2] * 0.8]
                if wall:
                    b.v[1] = 0.3
                b.send()
            elif name == "kelp":
                # Up with the jump key, and sinks a little now and then
                v[1] += 0.04 if i % 50 < 35 else 0.0
                b.y, b.ground = max(b.y + v[1], FLOOR), False
                v[1] = v[1] * 0.8 - 0.005
                b.send()
            elif name == "vines":
                # Up with the wall in front, down, and up again
                b.z, b.ground = 0.7, False
                b.y = max(b.y + (0.1176 if i % 70 < 50 else -0.15), FLOOR)
                b.send()
            elif name == "web":
                if any(-52 <= b.y + h < -51 for h in (0.0, 0.9, 1.8)):
                    b.y += (v[1] - 0.0) * 0.05
                    v[1] = -0.0784
                else:
                    b.y = max(b.y + v[1], FLOOR)
                    v[1] = (v[1] - 0.08) * 0.98
                b.ground = b.y == FLOOR
                b.send()
            elif name == "scaffolding":
                # Stands on top and jumps, then sneaks down through it and climbs back up
                if i >= 40:
                    if i in (40, 110):
                        b.bot.send_player_input(0x20 if i == 40 else 0x10)
                    b.y, b.ground = max(b.y - 0.15, FLOOR) if i < 110 else b.y + 0.1176, False
                    b.send()
                    return
                if b.y <= -50:
                    b.y, v[1] = -50.0, 0.42 if i % 20 == 5 else 0.0
                b.y = max(b.y + v[1], -50.0)
                v[1] = (v[1] - 0.08) * 0.98
                b.ground = b.y == -50
                b.send()
            elif name in ("slime", "bounces"):
                if b.y + v[1] <= FLOOR and v[1] < 0:
                    b.y, v[1] = FLOOR, -v[1]
                    b.ground = True
                else:
                    b.y += v[1]
                    b.ground = False
                v[1] = (v[1] - 0.08) * 0.98
                b.send()
            elif name == "glide":
                if i == 2:
                    b.bot.send_player_command(6)
                if i > 3:
                    v[1], v[2] = max(v[1] - 0.05, -0.5), min(v[2] + 0.05, 1.7)
                else:
                    v[1] = (v[1] - 0.08) * 0.98
                b.y, b.z = b.y + v[1], b.z + v[2]
                b.send()
            elif name == "levitation":
                v[1] = (v[1] + (0.05 * 2 - v[1]) * 0.2) * 0.98
                b.y, b.ground = b.y + v[1], False
                b.send()
            else:
                v[1] = (v[1] - 0.01) * 0.98
                b.y = max(b.y + v[1], FLOOR)
                b.send()

        play(list(bodies.values()), 140, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z - start[name], 1), round(b.y, 1)) for name, b in bodies.items()})
        self.assertEqual({name: b.pulled for name, b in bodies.items()}, dict.fromkeys(names, 0), [x for x in log.splitlines() if "anticheat" in x])

    def test_cheats_get_nowhere(self):
        admin = self.begin()
        names = ["flight", "flight_rests", "speed", "speed_a_little", "climbs", "timer", "leaps", "leaps_after_silence", "glides_down", "horse", "boat", "boat_flies",
                 "walks_on_water", "spider", "high_jump", "swims_fast", "hovers", "hangs"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, b in bodies.items():
            ride = {"horse": "horse", "boat": "oak_boat", "boat_flies": "oak_boat"}.get(name)
            if ride:
                nbt = '{Tame:1b,equipment:{saddle:{id:"saddle",count:1}},Tags:["%s"]}' % b.name
                b.run(f"execute at {b.name} run summon {ride} ~ ~ ~ {nbt}", "summon")
                b.run(f"ride {b.name} mount @e[tag={b.name},limit=1]", "ride")
        # As deep as a pool, with a shore to come from
        for name in ("walks_on_water", "swims_fast"):
            bodies[name].box(-62, 3, -60, 120, "water", solid=False)
        # A wall with vines behind whoever climbs it, which do not hold them
        b = bodies["spider"]
        b.box(-60, 1, -40, 2, "stone")
        b.box(-60, -1, -40, 0, "stone")
        b.box(-60, 0, -40, 1, "air", solid=False)
        b.boxes.clear()
        admin.send_command(f"fill {b.x0 - 3} -60 -1 {b.x0 + 3} -41 -1 vine[south=true]")
        bodies["high_jump"].jump = 0.7
        for name in ("hovers", "hangs"):
            b = bodies[name]
            b.run(f"tp {b.name} {b.x} -57 0.5 0 0", "teleport")
            b.bot.drain(0.2)
        for b in bodies.values():
            b.tick(ahead=0) if b.name not in [bodies[k].name for k in ("horse", "boat", "boat_flies", "hovers", "hangs")] else None
            b.bot.drain(0.05)
            b.pulled, b.answers = 0, False
        far = dict.fromkeys(names, 0.0)

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            b.ground = False
            if name == "flight":
                up = 0.4 if i < 20 else 0
                b.y += up
                b.z += 0.5
                b.y -= 0.0313 if i % 20 == 19 else 0
                b.send()
                b.y += 0.0313 if i % 20 == 19 else 0
            elif name == "flight_rests":
                if i < 3:
                    b.y += 0.4
                if i < 3 or i % 20 == 0:
                    b.send()
            elif name in ("speed", "speed_a_little"):
                b.ground = True
                b.z += 1.0 if name == "speed" else 0.45
                b.send()
            elif name == "climbs":
                b.y += 0.2
                b.send()
            elif name == "timer":
                for _ in range(2):
                    b.ground = True
                    b.tick(jump=False)
            elif name == "leaps":
                b.z += 8 if i % 10 == 0 else 0
                b.ground = True
                b.send()
            elif name == "leaps_after_silence":
                # Seldom enough for whoever forgets the movement before, and for the kick of those who hover.
                if i % 50 == 5:
                    b.y, b.z = b.y + 2, b.z + 6
                    b.send()
            elif name == "walks_on_water":
                # What Meteor's Jesus does: the water is as solid as a block, and every fifth movement is a bit higher.
                b.ground = True
                b.z += 0.28
                b.y += 0.05 if i % 5 == 4 else 0
                b.send()
                b.y -= 0.05 if i % 5 == 4 else 0
            elif name == "hovers":
                b.z += 0.2
                b.send()
            elif name == "hangs":
                if i % 20 == 0:
                    b.send()
            elif name == "spider":
                b.y += 0.1176
                b.z = 0.7
                b.send()
            elif name == "high_jump":
                b.ground = b.y <= FLOOR
                b.tick(jump=True)
            elif name == "swims_fast":
                b.y = max(b.y - 0.2, -61.5) if b.z > 3.3 else b.y
                b.z += 0.6 if b.z > 3.3 else 0.28
                b.send()
            elif name == "glides_down":
                b.y += 0.4 if i < 8 else -0.05
                b.y = max(b.y, FLOOR)
                b.z += 0.28
                b.send()
            else:
                b.z += {"horse": 9.0, "boat": 3.0}.get(name, 0.3)
                b.y += 0.3 if name == "boat_flies" and i < 10 else 0
                b.bot.send_move_vehicle(b.x, b.y, b.z, on_ground=False)
            far[name] = max(far[name], b.y - FLOOR)

        play(list(bodies.values()), 120, act)
        print({name: (b.pulled, round(b.z, 1), round(far[name], 1)) for name, b in bodies.items()})
        for name, b in bodies.items():
            with self.subTest(name):
                self.assertGreater(b.pulled, 0)
                # Six seconds of sprinting and jumping make 43 blocks.
                self.assertLess(b.z, 45)
                self.assertLess(far[name], 6)
        self.assertLess(bodies["leaps_after_silence"].z, 5)
        self.assertLess(bodies["walks_on_water"].z, 10)
        self.assertLess(bodies["swims_fast"].z, 15)
        self.assertLess(far["spider"], 2)
        self.assertLess(far["high_jump"], 2)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        failed = {name: sorted(set(re.findall(rf"{b.name} failed (\w+ \w) ", log))) for name, b in bodies.items()}
        print(failed)
        for name, check in {"hovers": "Fly B", "climbs": "Fly A", "flight": "Fly A", "hangs": "Fly C", "speed": "Speed A", "leaps": "Speed A", "timer": "Timer A",
                            "horse": "Vehicle A", "boat": "Vehicle A", "boat_flies": "Vehicle B", "walks_on_water": "Jesus A", "spider": "Spider A",
                            "high_jump": "Jump A", "swims_fast": "Speed C"}.items():
            with self.subTest(name):
                self.assertIn(check, failed[name])

    def test_slowed_players(self):
        """What slows players is respected, and whoever ignores it is held back."""
        admin = self.begin()
        honest = ["eats", "blocks", "sneaks", "soul_sand", "slime", "honey", "webs"]
        names = honest + [f"{name}_not" for name in honest]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, b in bodies.items():
            kind = name.removesuffix("_not")
            block = {"soul_sand": "soul_sand", "slime": "slime_block", "honey": "honey_block"}.get(kind)
            if block:
                admin.send_command(f"fill {b.x0 - 3} -61 1 {b.x0 + 3} -61 120 {block}")
            if kind == "webs":
                admin.send_command(f"fill {b.x0 - 3} -60 3 {b.x0 + 3} -59 120 cobweb")
            if kind == "eats":
                b.run(f"item replace entity {b.name} weapon.mainhand with golden_apple 64", "item")
            if kind == "blocks":
                b.run(f"item replace entity {b.name} weapon.offhand with shield", "item")
            # Soul sand and honey are a bit lower than a block.
            b.top = FLOOR - {"soul_sand": 0.125, "honey": 0.0625}.get(kind, 0.0)
        for b in bodies.values():
            b.bot.drain(0.1)
            b.pulled, b.answers = 0, False
        start = {}

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            kind, cheats = name.removesuffix("_not"), name.endswith("_not")
            keys, left, stuck = 0.98, 1.0, 1.0
            sprint = kind not in ("eats", "blocks", "sneaks")
            if i == 30:
                start[name] = b.z
                if kind in ("eats", "blocks"):
                    b.bot.send_use_item(hand=int(kind == "blocks"))
                elif kind == "sneaks":
                    b.bot.send_player_input(0x20)
            if i >= 30 and not cheats:
                keys *= {"eats": 0.2 if i < 62 else 1.0, "blocks": 0.2, "sneaks": 0.3}.get(kind, 1.0)
            if not cheats and b.z > 1:
                left = 0.4 if kind in ("soul_sand", "slime", "honey") else 1.0
            if not cheats and kind == "webs" and b.z + 0.3 > 3:
                stuck = 0.25
            if sprint != b.sprints:
                b.sprints = sprint
                b.bot.send_player_command(1)
            slip = 0.8 if kind == "slime" and b.z > 1 else 0.6
            b.v[2] += keys * (0.13 if sprint else 0.1) * 0.216 / slip ** 3
            b.z += b.v[2] * stuck
            b.v[2] = 0.0 if stuck < 1 else b.v[2] * slip * 0.91 * left
            b.y = b.top if b.z - 0.3 > 1 else FLOOR
            b.ground = True
            b.send()

        play(list(bodies.values()), 110, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z - start[name], 1), sorted(set(re.findall(rf"{b.name} failed (\w+ \w) ", log)))) for name, b in bodies.items()})
        for name, b in bodies.items():
            with self.subTest(name):
                if name in honest:
                    self.assertEqual(b.pulled, 0)
                else:
                    self.assertGreater(b.pulled, 0)
                    kind = name.removesuffix("_not")
                    self.assertIn(f"{b.name} failed NoSlow {({'eats': 'A', 'blocks': 'A', 'sneaks': 'B'}).get(kind, 'C')}", log)

    def test_hits(self):
        """Whoever is hit flies as far as the server tells them, on foot, on the run, in the air and from many sides."""
        admin = self.begin()
        kinds = ["stands", "runs", "jumps", "often", "knockback", "fights"]
        victims = {name: Body(self, admin, n + 1) for n, name in enumerate(kinds)}
        hitters = {}
        for n, (name, b) in enumerate(victims.items()):
            h = hitters[name] = Body(self, admin, n + 10)
            if name == "knockback":
                h.run(f"item replace entity {h.name} weapon.mainhand with diamond_sword[enchantments={{knockback:2}}]", "item")
            if name == "often":
                h.run(f"attribute {h.name} attack_speed base set 100", "attribute")
            h.run(f"tp {h.name} {b.x} {b.y} {b.z - 1.5} 0 0", "teleport")
        everybody = list(victims.values()) + list(hitters.values())
        for b in everybody:
            b.bot.drain(0.1)
            b.pulled, b.answers, b.hits = 0, False, 0

        def act(b, i):
            name = next((k for k, v in victims.items() if v is b), None)
            if name:
                b.tick(ahead={"runs": 1.0, "fights": 1.0, "jumps": 0.6}.get(name, 0.0), sprint=name in ("runs", "fights"), jump=name == "jumps")
                return
            name = next(k for k, v in hitters.items() if v is b)
            v = victims[name]
            if name == "fights":
                # The other one hits here and sprints on, which slows it for a moment, and the server hears nothing of that.
                if i % 20 == 12:
                    admin.send_command(f"tp {b.name} {v.x + 1.5} {v.y} {v.z + 1.5} 0 0")
                if i % 20 == 14:
                    v.bot.send_interact(b.bot.entity_id, action=1)
                    v.v[2] *= 0.6
                return
            if i % (11 if name == "often" else 20) == 8:
                # A sprinting player hits harder.
                admin.send_command(f"tp {b.name} {v.x} {v.y} {v.z - 1.8} 0 0")
            if i % (11 if name == "often" else 20) == 13:
                b.bot.send_player_command(1)
                b.bot.send_interact(v.bot.entity_id, action=1)

        play(everybody, 130, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z, 1), round(b.bot.health, 1), re.findall(rf"{b.name} failed .*?total", log)[:2]) for name, b in victims.items()})
        for name, b in victims.items():
            with self.subTest(name):
                self.assertEqual(b.pulled, 0)
        self.assertGreater(victims["stands"].z, 4)

    def test_fished(self):
        """Whoever is on the hook of a fishing rod flies towards who reels it in."""
        admin = self.begin()
        # How far away the other one stands, how far above, and where they look
        kinds = {"stands": (10, 0, -8), "far": (12, 0, -20), "above": (8, 8, 38), "runs": (4, 0, -5), "jumps": (5, 0, -5)}
        fished = {name: Body(self, admin, n + 1) for n, name in enumerate(kinds)}
        for n, (name, b) in enumerate(fished.items()):
            b.fisher = Body(self, admin, n + 10)
            b.fisher.run(f"item replace entity {b.fisher.name} weapon.mainhand with fishing_rod", "item")
            b.run(f"tp {b.name} {b.x} {b.y} 40.5 0 0", "teleport")
        everybody = list(fished.values()) + [b.fisher for b in fished.values()]
        for b in everybody:
            b.bot.drain(0.1)
            b.pulled, b.answers = 0, False

        def act(b, i):
            name = next((k for k, v in fished.items() if v is b), None)
            if name:
                b.tick(ahead={"runs": 1.0, "jumps": 0.5}.get(name, 0.0), sprint=name == "runs", jump=name == "jumps")
                return
            name, v = next((k, v) for k, v in fished.items() if v.fisher is b)
            away, up, pitch = kinds[name]
            if i % 50 == 5:
                if up:
                    admin.send_command(f"setblock {v.x0} {int(FLOOR) + up - 1} {math.floor(v.z - away)} barrier")
                admin.send_command(f"tp {b.name} {v.x} {FLOOR + up} {v.z - away} 0 {pitch}")
            # The hook flies about 21 ticks to whoever is far away. Reeled in any sooner, it has caught nobody.
            if i % 50 in (10, 38):
                b.bot.send_use_item(yaw=0.0, pitch=float(pitch))

        play(everybody, 150, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.reeled, b.pulled, round(b.y, 1), round(b.z, 1), re.findall(rf"{b.name} failed .*?total", log)[:2]) for name, b in fished.items()})
        for name, b in fished.items():
            with self.subTest(name):
                self.assertGreater(b.reeled, 0)
                self.assertEqual(b.pulled, 0)

    def test_swimmers(self):
        """Whatever makes swimmers faster is fine; what makes everybody slower in water has to."""
        admin = self.begin()
        honest = ["wades", "swims", "strides", "graceful", "both", "drifts", "eats", "sneaks", "lava", "far", "leaps"]
        cheats = ["drag_not", "eats_not", "sneaks_not", "lava_not"]
        names = honest + cheats
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, b in bodies.items():
            kind = name.removesuffix("_not")
            for z in range(-8, 112, 40):
                admin.send_command(f"fill {b.x0 - 1} -61 {z} {b.x0 + 1} -61 {z + 39} stone")
                if kind != "drifts":
                    admin.send_command(f"fill {b.x0 - 1} -60 {z} {b.x0 + 1} {-60 if kind == 'wades' else -58} {z + 39} {'lava' if kind == 'lava' else 'water'}")
            # So that the water stays where it is
            admin.send_command(f"fill {b.x0 - 1} -60 -9 {b.x0 + 1} -58 -9 barrier")
            if kind == "drifts":
                # A channel in which water flows to the south
                admin.send_command(f"fill {b.x0 - 1} -60 -1 {b.x0 + 1} -58 12 barrier")
                admin.send_command(f"fill {b.x0} -60 0 {b.x0} -58 12 air")
                admin.send_command(f"setblock {b.x0} -60 0 water")
            if kind in ("strides", "both"):
                b.run(f"item replace entity {b.name} armor.feet with diamond_boots[enchantments={{depth_strider:3}}]", "item")
            if kind in ("graceful", "both"):
                b.run(f"effect give {b.name} dolphins_grace 100 0 true", "effect")
            if kind == "eats":
                b.run(f"item replace entity {b.name} weapon.offhand with shield", "item")
            if kind == "lava":
                b.run(f"effect give {b.name} fire_resistance 100 0 true", "effect")
        admin.drain(2.0)
        for b in bodies.values():
            b.bot.drain(0.05)
            b.pulled, b.answers = 0, False

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            kind, cheat = name.removesuffix("_not"), name.endswith("_not")
            if i == 25:
                if kind == "eats":
                    b.bot.send_use_item(hand=1)
                if kind == "sneaks":
                    b.bot.send_player_input(0x20)
            sprint = kind in ("swims", "graceful", "both", "drag", "strides", "far", "leaps")
            if name == "drag_not":
                b.tick(sprint=sprint)
                return
            if sprint != b.sprints:
                b.sprints = sprint
                b.bot.send_player_command(1 if sprint else 2)
            if name == "drifts":
                # Down the channel and up again. The current pushes it all the time.
                b.ahead = 1 if i == 0 or b.z < 1.5 else -1 if b.z > 4 else b.ahead
                b.z += (to := b.v[2] + 0.014 + 0.0196 * b.ahead)
                b.v = [0.0, 0.0, to * 0.8]
                b.send()
                return
            if name == "leaps":
                # Swims up out of the water, falls back into it and dives
                _, y, z = b.v
                wet, b.ground = b.y + 0.001 < FLOOR + 3 - 1 / 9, False
                if wet:
                    y += ((0.8 if i % 50 < 30 else -0.8) - y) * 0.06
                z += 0.0196 if wet else 0.02548
                dy = max(y, FLOOR - b.y)
                b.y, b.z = b.y + dy, b.z + z
                y = y if dy == y else 0.0
                b.v = [0.0, y * 0.8, z * 0.9] if wet else [0.0, (y - 0.08) * 0.98, z * 0.91]
                b.send()
                return
            slows = 1.0
            if i >= 25 and not cheat:
                slows = {"eats": 0.2, "sneaks": 0.3}.get(kind, 1.0)
            if kind == "lava" and not cheat:
                keep, speed = 0.5, 0.02
            else:
                keep, speed = 0.9 if sprint else 0.8, 0.02
                if kind in ("strides", "both"):
                    keep, speed = 0.546, 0.13
                if kind in ("graceful", "both"):
                    keep = 0.96
            if name == "lava_not":
                keep, speed = 0.8, 0.05
            if b.z > 110:
                return
            b.v[2] += 0.98 * speed * slows
            b.z += b.v[2] + (3 if name == "far" and i == 100 else 0)
            b.v = [0.0, 0.0, b.v[2] * keep]
            b.y, b.ground = FLOOR, True
            b.send()

        play(list(bodies.values()), 110, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z, 1), re.findall(rf"{b.name} failed (.*?):.*?(Moved.*?total)", log)[:2]) for name, b in bodies.items()})
        self.assertGreater(bodies["leaps"].highest, FLOOR + 3)
        for name, b in bodies.items():
            with self.subTest(name):
                if name == "far":
                    # It goes back to where it swam in order, not to the shore.
                    self.assertEqual(b.pulled, 1)
                    self.assertGreater(b.z, 15)
                elif name in honest:
                    self.assertEqual(b.pulled, 0)
                else:
                    self.assertGreater(b.pulled, 0)
                    self.assertIn(f"{b.name} failed NoSlow {({'eats': 'A', 'sneaks': 'B'}).get(name.removesuffix('_not'), 'D')}", log)

    def test_ignores_water(self):
        """What Meteor's NoSlow does with "fluid drag": in water it moves as on land, jumps included."""
        admin = self.begin()
        # How deep the water is, whether it flows, and how they move
        cheats = {
            "walks": (1, False, {}), "sprints": (1, False, {"sprint": True}), "jumps": (1, False, {"jump": True}),
            "sprint_jumps": (1, False, {"sprint": True, "jump": True}), "jumps_deep": (3, False, {"jump": True}),
            "sprint_jumps_deep": (3, False, {"sprint": True, "jump": True}), "walks_flowing": (1, True, {}),
            "sprints_flowing": (1, True, {"sprint": True}), "sprint_jumps_flowing": (1, True, {"sprint": True, "jump": True}),
        }
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(cheats)}
        for name, b in bodies.items():
            deep, flows, _ = cheats[name]
            if flows:
                # From the side, where it is a source, to the other one
                for z in range(3, 75, 24):
                    admin.send_command(f"fill {b.x0 - 3} -60 {z} {b.x0 + 4} -60 {z + 23} air")
                    admin.send_command(f"fill {b.x0 - 3} -60 {z} {b.x0 - 3} -60 {z + 23} water")
            else:
                for z in range(3, 75, 24):
                    admin.send_command(f"fill {b.x0 - 3} -60 {z} {b.x0 + 3} {-61 + deep} {z + 23} water")
        admin.drain(2.5)
        for b in bodies.values():
            b.bot.drain(0.05)
            b.pulled, b.answers = 0, False
        play(list(bodies.values()), 120, lambda b, i: b.tick(**{"sprint": False, **next(cheats[k][2] for k, v in bodies.items() if v is b)}))
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z, 1), re.findall(rf"{b.name} failed (.*?):.*?(Moved.*?total)", log)[:2]) for name, b in bodies.items()})
        for name, b in bodies.items():
            with self.subTest(name):
                self.assertGreater(b.pulled, 0)
                self.assertIn(f"{b.name} failed NoSlow D", log)

    def test_cobwebs(self):
        """Falling through them, a single column of them, and one that somebody puts on a player."""
        admin = self.begin()
        names = ["falls", "column", "jumps", "surprised", "falls_not", "falls_slowly_not", "column_not", "jumps_not"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, b in bodies.items():
            if name.startswith("falls"):
                admin.send_command(f"fill {b.x0 - 1} -58 -1 {b.x0 + 1} -48 1 cobweb")
                # Just above, or from a height
                b.run(f"tp {b.name} {b.x} {-46.9 if 'slowly' in name else -42} 0.5 0 0", "teleport")
            elif name != "surprised":
                admin.send_command(f"fill {b.x0 - 1} -60 6 {b.x0 + 1} -57 6 cobweb")
            b.bot.drain(0.2)
            b.pulled, b.answers, b.v, b.ground, b.free = 0, False, [0.0] * 3, b.y == FLOOR, None

        def inside(b, name):
            low, high, near, far = (-58, -47, -1, 2) if name.startswith("falls") else (-60, -56, 6, 7)
            if name == "surprised":
                # It hears of the cobweb four ticks later than the server has it.
                return b.free is not None and b.y < -58 and b.z - 0.3 < b.free + 1 and b.z + 0.3 > b.free
            return b.y < high and b.y + 1.8 > low and b.z - 0.3 < far and b.z + 0.3 > near

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            if name == "surprised" and i == 20:
                b.cell = math.floor(b.z)
                admin.send_command(f"fill {b.x0} -60 {b.cell} {b.x0} -59 {b.cell} cobweb")
            if name == "surprised" and i == 23:
                b.free = b.cell
            ahead = 0.0 if name.startswith("falls") else 1.0
            if name.endswith("_not") or not inside(b, name):
                b.tick(ahead=ahead, jump=name.startswith("jumps"))
                return
            # `makeStuckInBlock`: a part of the movement, and no speed is left.
            v = b.v
            if b.ground and name == "jumps":
                v[1] = b.jump
                v[2] += 0.2
            v[2] += ahead * 0.98 * (0.13 * 0.21600002 / 0.216 if b.ground else 0.026)
            dy, dz = b.collide(b.y, b.z, v[1] * 0.05, v[2] * 0.25)
            b.ground = dy != v[1] * 0.05 and v[1] < 0
            b.y, b.z, b.v = b.y + dy, b.z + dz, [0.0, -0.0784, 0.0]
            b.send()

        play(list(bodies.values()), 90, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.y, 1), round(b.z, 1), sorted(set(re.findall(rf"{b.name} failed (\w+ \w) ", log)))) for name, b in bodies.items()})
        for name, b in bodies.items():
            with self.subTest(name):
                if name.endswith("_not"):
                    self.assertIn(f"{b.name} failed NoSlow C", log)
                    # Nobody gets to the other side.
                    self.assertTrue(b.y > -58 if name.startswith("falls") else b.z < 7.3, (b.y, b.z))
                else:
                    self.assertEqual(b.pulled, 0)

    def test_slime_on_pistons_throws(self):
        """Up and to the side. The client works out the throw by itself; whoever does so without a piston is held back."""
        admin = self.begin()
        names = ["up", "side", "up_not", "side_not"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, b in bodies.items():
            if name == "up":
                b.run(f"setblock {b.x0} -60 0 sticky_piston[facing=up]", "setblock")
                b.run(f"setblock {b.x0} -59 0 slime_block", "setblock")
                b.run(f"tp {b.name} {b.x} -58 0.5 0 0", "teleport")
                b.boxes.append((-60, 0, -58, 1, 0.8))
            elif name == "side":
                # Slime would stick to grass and stay where it is.
                b.run(f"setblock {b.x0} -61 -1 obsidian", "setblock")
                b.run(f"setblock {b.x0} -60 -2 sticky_piston[facing=south]", "setblock")
                b.run(f"setblock {b.x0} -60 -1 slime_block", "setblock")
            b.bot.drain(0.2)
            b.pulled, b.answers, b.thrown = 0, False, None
        bodies["side"].z = bodies["side_not"].z = 0.35

        def act(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            if i == 10 and name == "up":
                for power, at in (("up", "-60 -1"), ("side", "-60 -3")):
                    t = bodies[power]
                    admin.send_command(f"setblock {t.x0} {at} redstone_block")
            if i in (13, 14):
                # Two halves of a block, each with the speed of the throw
                if name.startswith("up"):
                    b.y, b.v[1], b.ground = b.y + 0.51, 1.0, False
                    b.boxes = [(-60, 0, -57, 1, 0.8)] if name == "up" else []
                else:
                    b.z, b.v[2] = b.z + 0.51, 1.0
            b.tick(ahead=0.0, sprint=False)

        play(list(bodies.values()), 45, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        print({name: (b.pulled, round(b.z, 1), round(b.highest, 1)) for name, b in bodies.items()}, re.findall(r"Mover\d failed .*", log)[:6])
        self.assertEqual([bodies[n].pulled for n in ("up", "side")], [0, 0])
        self.assertTrue(all(bodies[n].pulled for n in ("up_not", "side_not")))

    def test_falls_hurt(self):
        """Whoever says that they stand while they fall gets hurt like everybody else, and is not held."""
        admin = self.begin()
        names = ["honest", "claims", "exempt"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        self.console(f"rank grant {bodies['exempt'].name} admin", bodies["exempt"].name)
        for b in bodies.values():
            b.run(f"effect clear {b.name}", "effect")
            b.run(f"tp {b.name} {b.x} -45 0.5 0 0", "teleport")
            b.bot.drain(0.3)
            b.pulled, b.answers, b.ground, b.v, b.hurt = 0, False, False, [0.0] * 3, 20.0

        def act(b, i):
            b.hurt = min(b.hurt, b.bot.health)
            b.lies = b is not bodies["honest"]
            b.tick(ahead=0.2, sprint=False)

        play(list(bodies.values()), 50, act)
        print({name: (b.pulled, b.hurt) for name, b in bodies.items()})
        self.assertEqual([b.pulled for b in bodies.values()], [0, 0, 0])
        self.assertEqual(bodies["honest"].hurt, 8.0)
        self.assertEqual(bodies["claims"].hurt, 8.0)
        self.assertEqual(bodies["exempt"].hurt, 20.0)
        self.assertIn(f"{bodies['claims'].name} failed NoFall A", (self.root / "test-console.log").read_text(encoding="utf-8"))

    def test_it_lets_go(self):
        """Whoever went on for two seconds while they were put back can move as soon as they stop."""
        admin = self.begin()
        names = ["speed", "too_fast", "rises", "speed_and_rises", "timer", "far_away", "horse", "boat_rises"]
        bodies = {name: Body(self, admin, n + 1) for n, name in enumerate(names)}
        for name, kind in (("horse", "horse"), ("boat_rises", "oak_boat")):
            b = bodies[name]
            nbt = '{Tame:1b,equipment:{saddle:{id:"saddle",count:1}},Tags:["%s"]}' % b.name
            b.run(f"execute at {b.name} run summon {kind} ~ ~ ~ {nbt}", "summon")
            b.run(f"ride {b.name} mount @e[tag={b.name},limit=1]", "ride")
        for name, b in bodies.items():
            b.bot.drain(0.2)
            b.answers, b.pulled, b.ground = False, 0, True
            b.delay = 0.2 if name == "far_away" else 0.03

        def cheats(b, i):
            name = next(k for k, v in bodies.items() if v is b)
            b.ground = False
            if name == "timer":
                b.ground = True
                b.tick()
                b.tick()
                return
            b.z += {"speed": 1.5, "too_fast": 12.0, "speed_and_rises": 7.4, "far_away": 7.4, "horse": 6.0}.get(name, 0.0)
            b.y += 0.4 if name in ("rises", "speed_and_rises", "boat_rises") else 0.0
            b.bot.send_move_vehicle(b.x, b.y, b.z, on_ground=False) if name in ("horse", "boat_rises") else b.send()

        def plays(b, i):
            if b in (bodies["horse"], bodies["boat_rises"]):
                b.v[1] = b.v[1] - 0.04 if b.y > FLOOR else 0.0
                b.y, b.z = max(b.y + b.v[1], FLOOR), b.z + 0.2
                b.bot.send_move_vehicle(b.x, b.y, b.z, on_ground=b.y <= FLOOR)
            else:
                b.tick(jump=i % 20 == 10)

        caught, start = {}, {}

        def act(b, i):
            # All in one go, because a pause would help them out of it.
            if i == 40:
                caught[b.name] = b.pulled
            elif i == 55:
                # What was on its way has arrived.
                b.pulled, start[b.name] = 0, b.z
            (cheats if i < 40 else plays)(b, i)

        play(list(bodies.values()), 140, act)
        print({name: (caught[b.name], b.pulled, round(b.z - start[b.name], 1)) for name, b in bodies.items()})
        self.assertTrue(all(caught.values()), caught)
        self.assertEqual({name: b.pulled for name, b in bodies.items()}, dict.fromkeys(names, 0))
        for name, b in bodies.items():
            self.assertGreater(b.z - start[b.name], 12, name)

    def test_it_reports_and_kicks(self):
        admin = self.begin(pull_back=False, kick_after=3)
        b = Body(self, admin, 1)
        exempt = Body(self, admin, 2)
        self.console(f"rank grant {exempt.name} admin", exempt.name)
        admin.clear_capture()

        def act(b, i):
            if not b.gone:
                b.y += 0.2
                try:
                    b.send()
                except OSError:
                    b.gone = True

        b.gone = exempt.gone = False
        play([exempt], 60, act)
        self.assertEqual(exempt.pulled, 0)
        with self.assertRaises((ConnectionError, OSError)):
            play([b], 100, lambda b, i: (setattr(b, "y", b.y + 0.2), b.send()))
        self.assertEqual(b.pulled, 0)
        admin.drain(0.3)
        said = [x for x in admin.chat_log if " failed Fly A x" in x]
        self.assertTrue(any("and was kicked" in x for x in said), admin.chat_log)
        self.assertRegex((self.root / "test-console.log").read_text(encoding="utf-8"), r"failed Fly A x.*, Ping: \d+ ms, TPS: (20\.0|1\d\.\d)")
        self.assertFalse([x for x in said if exempt.name in x])

    def test_sneaking_in_the_air(self):
        """Only the ground holds back who sneaks. The server checks that itself, without the plugin."""
        admin = self.begin(plugin=False)
        bodies = [Body(self, admin, n + 1) for n in range(2)]
        for b in bodies:
            b.bot.drain(0.1)
            b.pulled, b.answers, b.sneaks, b.times = 0, False, False, 0

        def act(b, i):
            # The first sneaks from the top of its jumps, the other one as soon as it is in the air, until they land.
            sneaks = not b.ground and (b is bodies[1] or b.v[1] <= 0)
            if sneaks != b.sneaks:
                b.sneaks = sneaks
                b.times += sneaks
                b.bot.send_player_input(0x21 if sneaks else 0x01)
            b.tick(ahead=0.3 if sneaks else 1.0, jump=i > 10)

        play(bodies, 80, act)
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        for b in bodies:
            with self.subTest(b.name):
                self.assertGreater(b.times, 3)
                self.assertEqual((b.pulled, log.count(f"{b.name} moved wrongly!")), (0, 0))

    def test_nothing_happens_without_it(self):
        b = Body(self, self.begin(plugin=False), 1)
        play([b], 40, lambda b, i: (setattr(b, "y", b.y + 0.2), b.send()))
        self.assertEqual(b.pulled, 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)
