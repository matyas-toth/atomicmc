"""AtomicMC-specific acceptance test. Does not read or write Paper goldens."""

import gzip
import itertools
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import struct
import subprocess
import tempfile
import threading
import time
import tomllib
import unittest
import urllib.request

from harness import mc_protocol as mc


ROOT = Path(__file__).resolve().parent.parent
BIN = Path(os.environ.get("PARITY_ATOMIC_BIN", ROOT / "target/fast/atomic-server.exe")).resolve()
HOST = "127.0.0.1"
ADMIN = "LayoutAdmin"
PORT = int(os.environ.get("ATOMIC_LAYOUT_TEST_PORT", "28980"))
METRICS = PORT + 1


class Client(mc.ProtocolClient):
    logins = 0
    configuring = False
    command_tree = b""

    def _handle_play_packet(self, packet, payload):
        if packet == 0x6F and not self.configuring:  # Start Configuration (Play CB)
            self.configuring = True
            self._send_packet(0x0F)  # Acknowledge Configuration (Play SB)
        elif self.configuring:
            if packet == mc.CFG_CB_KNOWN_PACKS:
                packs = mc.pack_varint(1) + b"".join(
                    map(mc.pack_str, ("minecraft", "core", mc.MC_VERSION))
                )
                self._send_packet(mc.CFG_SB_KNOWN_PACKS, packs)
            elif packet == mc.CFG_CB_FINISH:
                self._send_packet(mc.CFG_SB_FINISH)
                self.chunks.clear()
                self.blocks_seen.clear()
                self.entities.clear()
                self.player_inventory = [None] * 46
                self.configuring = False
        else:
            if packet == mc.CB_LOGIN:
                self.logins += 1
            if packet == 0x10:  # Commands (Play CB)
                self.command_tree = payload
            super()._handle_play_packet(packet, payload)

    def has_item(self, item):
        return any(slot and slot["item"] == f"minecraft:{item}" for slot in self.player_inventory)


class ServerTest(unittest.TestCase):
    """A server in an empty folder, and clients for it."""

    binary = BIN

    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="atomic-layout-")
        self.addCleanup(self.remove, work)
        self.root = Path(work.name)
        self.server = None
        self.clients = []
        self.addCleanup(self.stop)

    def cmd(self, *args):
        return [str(self.binary), "--root", str(self.root), *args]

    def run_cli(self, *args, success=True):
        result = subprocess.run(self.cmd(*args), capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result.stdout + result.stderr

    @staticmethod
    def remove(work):
        # Windows still looks at a new program file for a moment after it has ended, and does not delete it meanwhile.
        deadline = time.monotonic() + 10
        while True:
            try:
                return work.cleanup()
            except PermissionError:
                if time.monotonic() > deadline:
                    raise
                time.sleep(0.2)

    def start(self, *args, bind=HOST):
        log = self.root / "test-console.log"
        with log.open("w", encoding="utf-8") as output:
            # Nobody asks Mojang for the skins of test clients.
            env = {"ATOMICMC_PROFILES_URL": "http://127.0.0.1:1", **os.environ}
            self.server = subprocess.Popen(
                self.cmd("--bind", f"{bind}:{PORT}", "--metrics-bind", f"{HOST}:{METRICS}", "--no-mobs", *args),
                stdin=subprocess.PIPE, stdout=output, stderr=subprocess.STDOUT, text=True, env=env,
            )
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and self.server.poll() is None:
            if " ready in " in log.read_text(encoding="utf-8"):
                return
            time.sleep(0.05)
        self.fail(f"Server failed to start.\n{log.read_text(encoding='utf-8')}")

    def stop(self):
        for client in self.clients:
            client.close()
        self.clients.clear()
        if self.server is not None:
            proc, self.server = self.server, None
            try:
                if proc.poll() is None:
                    proc.communicate("stop\n", timeout=20)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.communicate()
                raise
            self.assertEqual(proc.returncode, 0)

    def console(self, line, expected):
        """Type a line into the console, and wait for what it says."""
        log = self.root / "test-console.log"
        before = len(log.read_text(encoding="utf-8"))
        self.server.stdin.write(line + "\n")
        self.server.stdin.flush()
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            said = log.read_text(encoding="utf-8")[before:]
            if expected in said:
                return said
            time.sleep(0.02)
        self.fail(f"{line}: {said!r} instead of {expected!r}")

    def status(self, host=HOST):
        """What the list of servers shows."""
        client = Client(socket.create_connection((host, PORT), timeout=3), "Nobody")
        client._send_packet(0, mc.pack_varint(mc.PROTOCOL_VERSION) + mc.pack_str(HOST)
                            + struct.pack(">H", PORT) + mc.pack_varint(1))
        client._send_packet(0)
        _, payload = client._recv_packet(timeout=3)
        client.sock.close()
        return json.loads(mc.PacketReader(payload).read_str())

    def connect(self, name=ADMIN, virtual_host="any-address.example", **options):
        client = Client.connect(HOST, PORT, name, virtual_host=virtual_host, timeout=20, **options)
        self.clients.append(client)
        return client

    def login(self, name, host=HOST):
        """Log in by hand and stop before the configuration is answered."""
        client = Client(socket.create_connection((host, PORT), timeout=3), name)
        self.clients.append(client)
        client._send_packet(0, mc.pack_varint(mc.PROTOCOL_VERSION) + mc.pack_str(HOST)
                            + struct.pack(">H", PORT) + mc.pack_varint(2))
        client._send_packet(mc.LOGIN_SB_HELLO, mc.pack_str(name) + client.uuid.bytes)
        packet, payload = client._recv_packet(timeout=3)
        if packet == mc.LOGIN_CB_COMPRESSION:
            client.compression = mc.PacketReader(payload).read_varint()
            packet, payload = client._recv_packet(timeout=3)
        self.assertEqual(packet, mc.LOGIN_CB_FINISHED)
        client._send_packet(mc.LOGIN_SB_ACK)
        return client

    def wait_for_place(self, name):
        """Log in by hand and stand in the queue, which begins once the server knows what data the client has."""
        client = self.login(name)
        self.assertEqual(client._recv_packet(timeout=3)[0], mc.CFG_CB_KNOWN_PACKS)
        client._send_packet(mc.CFG_SB_KNOWN_PACKS, mc.pack_varint(1) + b"".join(map(mc.pack_str, ("minecraft", "core", mc.MC_VERSION))))
        return client

    def last_packet(self, client, timeout=5):
        """The last packet before the server closes the connection."""
        last = None
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                last = client._recv_packet(timeout=0.2) or last
            except (ConnectionError, OSError):
                client.sock.close()
                return last
        self.fail("The server kept the connection open")

    def leave(self, *clients):
        for client in clients:
            client.close()
            self.clients.remove(client)

    def wait_until_asleep(self):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            with urllib.request.urlopen(f"http://{HOST}:{METRICS}/metrics", timeout=3) as response:
                if json.load(response)["active_tenants"] == 0:
                    return
            time.sleep(0.1)
        self.fail("The Instances stayed awake")

    def install_network(self, **services):
        (self.root / "network.toml").write_text(
            f'bind = "{HOST}:{PORT}"\nmetrics_bind = "{HOST}:{METRICS}"\n'
            f'entry_service = "survival"\noperators = ["{ADMIN}"]\n', encoding="utf-8")
        for name, settings in services.items():
            self.install_service(name, "fixed", {"main": f'operators = ["{ADMIN}"]\n' + settings})

    def instance_file(self, service):
        return self.root / "services" / service / "instances/main/instance.toml"

    def move(self, old, new):
        # Windows refuses while the server has one of the files open, which is over in a moment.
        deadline = time.monotonic() + 5
        while True:
            try:
                return old.rename(new)
            except PermissionError:
                if new.exists() or time.monotonic() > deadline:
                    raise
                time.sleep(0.01)

    def wait(self, client, predicate, description):
        self.assertTrue(client.drain_until(predicate, timeout=8), f"{description}: {client.chat_log[-8:]}")

    def command(self, client, command, expected):
        client.clear_capture()
        client.send_command(command)
        self.wait(client, lambda c: any(expected in msg for msg in c.chat_log), command)

    def switch(self, client, command, destination):
        count = client.logins
        sock = client.sock
        self.command(client, command, f"Joined Instance {destination}")
        self.assertEqual(client.logins, count + 1)
        self.assertIs(client.sock, sock)
        self.assertFalse(client._closed)

    def install_service(self, name, routing, instances):
        service = self.root / "services" / name
        for instance, settings in instances.items():
            path = service / "instances" / instance
            path.mkdir(parents=True)
            gameplay = '[gameplay]\nlevel_type = "flat"\ndifficulty = "peaceful"\n' + settings
            (path / "instance.toml").write_text(gameplay, encoding="utf-8")
        config = f'routing = "{routing}"\n'
        if routing == "fixed":
            config += f'instance = "{next(iter(instances))}"\n'
        (service / "service.toml").write_text(config, encoding="utf-8")


class LayoutTest(ServerTest):
    def test_terrain_outlives_an_update(self):
        """Another program file with the same generator goes on with the chunks on disk."""
        def spawns():
            # The spawn of a world is a file of its own, named after the generator.
            return {f.name for d in self.root.rglob("chunks") for f in d.rglob("*") if f.is_file() and f.stat().st_size == 12}

        self.start()
        self.wait(self.connect(), lambda c: len(c.chunks) >= 1, "A chunk")
        self.stop()
        before = spawns()
        self.assertTrue(before)

        self.binary = self.root / f"updated{BIN.suffix}"
        # What follows the program in its file is ignored, but its size and date change.
        self.binary.write_bytes(BIN.read_bytes() + bytes(16))
        self.binary.chmod(0o755)
        self.start()
        self.wait(self.connect(), lambda c: len(c.chunks) >= 1, "A chunk")
        self.stop()
        self.assertEqual(spawns(), before)

    def test_a_new_server_gets_a_random_seed(self):
        def seed():
            self.start("--level-type", "flat")
            client = self.connect()
            client.drain(0.3)
            out = self.console("world info survival", "Seed ")
            self.stop()
            return re.search(r"Seed (-?\d+)", out)[1]

        first = seed()
        self.assertEqual(seed(), first)
        for folder in ("state", "worlds"):
            shutil.rmtree(self.root / folder)
        self.assertNotEqual(seed(), first)

    def test_legacy_hostname_alias_resolves_once(self):
        data = self.root / "legacy"
        data.mkdir()
        (data / "aliases.json").write_text(json.dumps({
            "entries": [["join.example", "primary.example"], ["primary.example", "other.example"]]
        }), encoding="utf-8")
        self.start("--data-dir", str(data), "--level-type", "flat")
        player = self.connect(virtual_host="join.example")
        player.send_command("give @s diamond")
        self.wait(player, lambda c: c.has_item("diamond"), "Received inventory on legacy virtual host")
        self.stop()
        self.assertTrue((data / "tenants/primary.example/.atomic/survival.json").is_file())
        self.assertFalse((data / "tenants/other.example").exists())

    def test_renamed_service_keeps_its_saves(self):
        self.install_network(survival="", lobby="")
        path = self.instance_file("lobby")
        original = "\ufeff# My lobby\n" + path.read_text(encoding="utf-8")
        path.write_text(original, encoding="utf-8")
        self.start()
        self.assertEqual(tomllib.loads(path.read_text(encoding="utf-8"))["storage_id"], "lobby.main")
        # The operator is in the ranks now; everything else is as it was.
        kept = original.lstrip("\ufeff").replace(f'operators = ["{ADMIN}"]\n', "")
        self.assertTrue(path.read_text(encoding="utf-8").endswith(kept))
        admin = self.connect()
        self.switch(admin, "instance lobby", "lobby/main")
        admin.send_command("give @s diamond")
        self.wait(admin, lambda c: c.has_item("diamond"), "Received lobby inventory")
        x, y, z = (int(value) for value in admin.pos)
        x += 2
        self.command(admin, f"setblock {x} {y} {z} diamond_block", "commands.setblock.success")
        self.stop()
        recorded = path.read_text(encoding="utf-8")

        # The old name is free for a new Service, which must not share the saves.
        (self.root / "services/lobby").rename(self.root / "services/hub")
        self.install_service("lobby", "fixed", {"main": f'operators = ["{ADMIN}"]\n'})
        self.start()
        self.assertEqual(self.instance_file("hub").read_text(encoding="utf-8"), recorded)
        self.assertEqual(tomllib.loads(path.read_text(encoding="utf-8"))["storage_id"], "lobby.main.2")
        admin = self.connect()
        self.switch(admin, "instance hub", "hub/main")
        self.wait(admin, lambda c: c.has_item("diamond"), "Inventory after renaming the Service")
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:diamond_block", "Block after renaming the Service")
        self.switch(admin, "instance lobby", "lobby/main")
        self.assertFalse(admin.has_item("diamond"))
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:air", "New Service starts empty")

    def test_commands_and_configuration_agree(self):
        self.install_network(survival="")
        path = self.instance_file("survival")
        template = (
            "# Our server\r\n"
            "[gameplay]\r\n"
            "level_type = \"flat\" # like a pancake\r\n"
            "difficulty   =   'peaceful'   # for the kids\r\n"
            "\r\n"
            "# Who may do everything\r\n"
            "operators = [\r\n"
            f"    \"{ADMIN}\", # the owner\r\n"
            "]\r\n"
            "motd = \"Hi\"\r\n"
        )
        path.write_bytes(template.encode())

        def gameplay():
            return tomllib.loads(path.read_bytes().decode())["gameplay"]

        def leave_and_sleep():
            self.leave(*self.clients)
            self.wait_until_asleep()

        def expect(difficulty, whitelist, gamemode, newcomer):
            """What the game does and what the file says, awake and after a nap."""
            for _ in range(2):
                admin = self.connect()
                self.command(admin, "difficulty", f"options.difficulty.{difficulty}")
                self.command(admin, "whitelist " + ("on" if whitelist else "off"), "alreadyOn" if whitelist else "alreadyOff")
                leave_and_sleep()
            admin = self.connect()
            self.command(admin, f"whitelist add {newcomer}", "commands.whitelist.add.success")
            self.connect(newcomer)
            names = ["survival", "creative", "adventure"]
            self.command(admin, f"data get entity {newcomer} playerGameType", f", {names.index(gamemode)})")
            leave_and_sleep()
            config = gameplay()
            self.assertEqual((config["difficulty"], config.get("whitelist", False), config.get("gamemode", "survival")),
                             (difficulty, whitelist, gamemode))

        self.start()
        recorded = path.read_bytes().decode()
        self.assertNotIn("operators", recorded)
        admin = self.connect()
        self.command(admin, "defaultgamemode creative", "commands.defaultgamemode.success")
        self.command(admin, "whitelist on", "commands.whitelist.enabled")
        # Leaving in the same moment must not lose the last change either.
        self.command(admin, "difficulty hard", "commands.difficulty.success")
        leave_and_sleep()
        changed = path.read_bytes().decode()
        self.assertNotIn("\n", changed.replace("\r\n", ""))
        for line in ("# Our server", 'level_type = "flat" # like a pancake', 'difficulty   =   "hard"   # for the kids', 'motd = "Hi"'):
            self.assertIn(line, changed.split("\r\n"))
        self.assertEqual(changed.split("\r\n")[:3], recorded.split("\r\n")[:3])
        with self.assertRaises(ConnectionError):
            self.connect("Stranger")
        expect("hard", True, "creative", "NewA")
        self.stop()
        self.start()
        expect("hard", True, "creative", "NewB")

        # An edit made while the server runs survives a command, and applies after the restart.
        path.write_bytes(path.read_bytes().replace(b'motd = "Hi"', b'motd = "Hello"\r\ngamemode = "adventure"').replace(
            b'gamemode = "creative"\r\n', b""))
        admin = self.connect()
        self.command(admin, "whitelist off", "commands.whitelist.disabled")
        leave_and_sleep()
        self.assertEqual((gameplay()["motd"], gameplay()["gamemode"], gameplay()["whitelist"]), ("Hello", "adventure", False))
        self.stop()
        path.write_bytes(path.read_bytes().replace(b'"hard"', b'"easy"'))
        self.start()
        expect("easy", False, "adventure", "NewC")

        # A file that cannot be read keeps nobody from playing, and catches up with the next change.
        good = path.read_bytes()
        path.write_bytes(b"[gameplay\r\n" + good)
        admin = self.connect()
        self.command(admin, "difficulty normal", "commands.difficulty.success")
        leave_and_sleep()
        admin = self.connect()
        self.command(admin, "difficulty", "options.difficulty.normal")
        path.write_bytes(good)
        self.command(admin, "whitelist on", "commands.whitelist.enabled")
        leave_and_sleep()
        self.assertEqual((gameplay()["difficulty"], gameplay()["whitelist"]), ("normal", True))

    def test_operators_become_ranks_without_more_rights(self):
        self.install_network(survival="", lobby="")
        network = self.root / "network.toml"
        network.write_text(network.read_text(encoding="utf-8").replace(f'["{ADMIN}"]', '["Switcher"]  # may travel'), encoding="utf-8")
        survival, lobby = self.instance_file("survival"), self.instance_file("lobby")
        lobby.write_text('# Lobby\n[gameplay]\nlevel_type = "flat"\ndifficulty = "peaceful"\n', encoding="utf-8")
        # Somebody whose rights are only in the file from before the configuration.
        ops = lobby.parent / "worlds/survival/tenants/lobby.main/ops.json"
        ops.parent.mkdir(parents=True)
        ops.write_text(json.dumps([{"name": "OldHand", "level": 4}]), encoding="utf-8")
        before = {path: path.read_bytes() for path in (network, survival, lobby, ops)}

        preview = self.run_cli("migrate", "--preview")
        self.assertIn(f"{ADMIN}: the rank operator for Instance survival/main", preview)
        self.assertIn("OldHand: the rank operator for Instance lobby/main", preview)
        self.assertIn("Switcher: atomicmc.instance.use for the Network", preview)
        self.assertIn("Nobody becomes an admin", preview)
        after = {path: path.read_bytes() for path in before}
        # Only the ids of the saves may have been recorded.
        for path in (network, ops):
            self.assertEqual(after[path], before[path])
        self.assertIn(b"operators", after[survival])

        self.start()
        for path in (network, survival):
            self.assertNotIn("operators", path.read_text(encoding="utf-8"))
        self.assertEqual(json.loads(ops.read_text(encoding="utf-8")), [])
        kept = {path.name: path.read_bytes() for path in (self.root / "state/migrations").rglob("*") if path.is_file()}
        self.assertEqual(kept["network.toml"], before[network])
        self.assertEqual(kept["ops.json"], before[ops])
        self.assertIn(b"operators", kept["instance.toml"])

        admin = self.connect()
        self.command(admin, "difficulty hard", "commands.difficulty.success")
        self.command(admin, f"op {ADMIN}", "You need atomicmc.permissions.manage for the whole Network")
        self.command(admin, f"rank grant {ADMIN} admin", "command.unknown.command")
        self.switch(admin, "instance lobby", "lobby/main")
        self.command(admin, "difficulty easy", "command.unknown.command")
        old = self.connect("OldHand")
        self.command(old, "difficulty easy", "command.unknown.command")
        self.switch(old, "instance lobby", "lobby/main")
        self.command(old, "difficulty easy", "commands.difficulty.success")
        switcher = self.connect("Switcher")
        self.command(switcher, "difficulty easy", "command.unknown.command")
        self.console("perm why Switcher atomicmc.instance.use --network", "set on Switcher for the Network")
        self.stop()

        # Somebody with access to the machine can ask for more.
        self.assertIn(f"{ADMIN} has the rank admin for the Network now", self.run_cli("migrate", "--admin", ADMIN))
        self.start()
        admin = self.connect()
        self.command(admin, "op Friend", "commands.op.success(Friend)")
        self.switch(admin, "instance lobby", "lobby/main")
        self.command(admin, "difficulty hard", "commands.difficulty.success")
        self.stop()
        self.assertEqual(len(list((self.root / "state/migrations").iterdir())), 1)
        self.run_cli("op", "Boss")
        self.start()
        self.assertIn("rank admin for the Network", self.console("perm user info Boss", "rank default"))

    def test_the_spawn_is_protected_from_those_without_a_rank(self):
        (self.root / "server.toml").write_text(
            f'bind = "{HOST}:{PORT}"\nmetrics_bind = "{HOST}:{METRICS}"\n[gameplay]\nlevel_type = "flat"\n'
            'gamemode = "creative"\ndifficulty = "peaceful"\nspawn_protection = 16\n', encoding="utf-8")
        self.start()
        self.console(f"op {ADMIN}", ADMIN)
        admin, guest = self.connect(), self.connect("Guest")
        self.command(admin, "setworldspawn 0 -60 0", "commands.setworldspawn.success")

        def digs(player, x):
            admin.send_command(f"setblock {x} -61 0 air")
            self.command(admin, f"setblock {x} -61 0 stone", "commands.setblock.success")
            self.command(admin, f"tp {player.username} {x + 0.5} -60 1.5", "commands.teleport.success")
            player.drain(0.3)
            player.send_move(x + 0.5, -60.0, 1.5, 0.0, 0.0, True)
            player.send_dig(x, -61, 0, 0)
            player.drain(0.3)
            admin.clear_capture()
            admin.send_command(f"execute if block {x} -61 0 air")
            self.wait(admin, lambda c: any("execute.conditional" in m for m in c.chat_log), "Looked at the block")
            return any("conditional.pass" in m for m in admin.chat_log)

        self.assertEqual([digs(guest, x) for x in (4, 16, 17)], [False, False, True])
        self.assertTrue(digs(admin, 4))
        # Changes of ranks count at once.
        self.console("perm user allow Guest minecraft.gamemaster", "Guest")
        self.assertTrue(digs(guest, 4))
        self.console("perm user unset Guest minecraft.gamemaster", "Guest")
        self.assertFalse(digs(guest, 4))
        # So does a new radius.
        config = self.root / "server.toml"
        config.write_text(config.read_text(encoding="utf-8").replace("spawn_protection = 16", "spawn_protection = 3"), encoding="utf-8")
        self.console("network reload", "spawn_protection 16 → 3")
        self.assertEqual([digs(guest, x) for x in (3, 4)], [False, True])

    def test_who_hovers_is_kicked_unless_flight_is_allowed(self):
        config = self.root / "server.toml"
        config.write_text(
            f'bind = "{HOST}:{PORT}"\nmetrics_bind = "{HOST}:{METRICS}"\n[gameplay]\nlevel_type = "flat"\n', encoding="utf-8")
        self.start()

        def stays_up():
            player = self.connect("Flier")
            x, y, z = player.pos
            try:
                for up in [5, 10, 15, 20, 25] + [30] * 110:
                    player.send_move(x, y + up, z, on_ground=False)
                    player.drain(0.05)
            except OSError:
                return False
            finally:
                player.close()
            return True

        self.assertFalse(stays_up())
        config.write_text(config.read_text(encoding="utf-8") + "allow_flight = true\n", encoding="utf-8")
        self.console("network reload", "allow_flight")
        self.assertTrue(stays_up())

    def test_the_log_has_what_players_run_and_say(self):
        self.install_network(survival="", lobby="log_commands = false\nlog_chat = false\n")
        self.start()
        log = self.root / "logs/latest.log"

        def logged(line):
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                if any(l.endswith(line) for l in log.read_text(encoding="utf-8").splitlines()):
                    return
                time.sleep(0.02)
            self.fail(f"{line!r} is not in the log")

        player = self.connect("Player")
        player.send_chat("Hello there")
        logged("[survival/main] <Player> Hello there")
        # Whether it works or not, and never as more than one line.
        player.send_command("gamemode creative")
        logged("[survival/main] Player issued server command: /gamemode creative")
        player.send_command("msg Player one\ntwo")
        logged("[survival/main] Player issued server command: /msg Player one\\ntwo")

        self.switch(player, "instance lobby", "lobby/main")
        player.send_command("seed quiet")
        player.send_chat("Quiet words")
        self.wait(player, lambda c: any("Quiet words" in m for m in c.chat_log), "The chat in the lobby")
        config = self.root / "services/lobby/instances/main/instance.toml"
        config.write_text(config.read_text(encoding="utf-8").replace("log_commands = false", "log_commands = true"), encoding="utf-8")
        self.console("network reload", "log_commands off → on")
        player.send_chat("Quiet again")
        player.send_command("seed loud")
        logged("[lobby/main] Player issued server command: /seed loud")
        text = log.read_text(encoding="utf-8")
        for quiet in ("seed quiet", "Quiet words", "Quiet again"):
            self.assertNotIn(quiet, text)

    def test_offline_clients_are_not_warned_about_the_chat(self):
        """The client warns of messages without signatures as soon as it joins, unless the server says it takes care of them.
        Then it refuses messages of players, so everything has to come from the server."""
        vanilla = 'chat_format = "<{PREFIX}{NAME}{SUFFIX}> {MESSAGE}"\n'
        self.install_network(survival="", lobby=vanilla)
        self.start()

        def follow(player):
            seen, handle = {"kinds": []}, player._handle_play_packet

            def look(packet, payload):
                if not player.configuring:
                    if packet == mc.CB_LOGIN:
                        # `enforcesSecureChat` comes last.
                        seen["secure"] = payload[-1] == 1
                    elif packet in (0x1D, 0x3A, 0x72) and b"Hello" in payload:
                        seen["kinds"].append({0x1D: "disguised", 0x3A: "player", 0x72: "system"}[packet])
                handle(packet, payload)

            player._handle_play_packet = look
            return seen

        def says(player, seen, *kinds):
            seen["kinds"].clear()
            player.send_chat("Hello")
            self.wait(player, lambda c: len(seen["kinds"]) >= len(kinds), "The own words")
            self.assertEqual(seen["kinds"], list(kinds))

        player = self.connect("Player")
        seen = follow(player)
        self.switch(player, "instance lobby", "lobby/main")
        self.assertFalse(seen["secure"])
        says(player, seen, "player")
        self.switch(player, "instance survival", "survival/main")
        self.assertTrue(seen["secure"])
        says(player, seen, "system")
        # Another format while they are here. The client still refuses messages of players.
        config = self.root / "services/survival/instances/main/instance.toml"
        config.write_text(config.read_text(encoding="utf-8") + vanilla, encoding="utf-8")
        self.console("network reload", "chat_format")
        says(player, seen, "disguised")

    def test_the_log_is_split_and_complete(self):
        self.install_network(survival="", lobby="")
        logs = self.root / "logs"
        logs.mkdir()
        (logs / "atomic-server.log").write_text("From before\n", encoding="utf-8")

        def lines(path):
            return (logs / path).read_text(encoding="utf-8").splitlines()

        self.start()
        self.console("list", "Nobody is online")
        self.console("bogus", "Unknown console command: bogus")
        player = self.connect("Player")
        self.switch(player, "instance lobby", "lobby/main")
        self.leave(player)
        self.wait_until_asleep()
        self.stop()
        said = lines("latest.log")
        # What was typed and answered, and everything up to the end.
        for line in ("console: > list", "console: Nobody is online", "console: > bogus",
                     "console: Unknown console command: bogus. Try help", "console: > stop", "console: Saved the game",
                     "[survival/main] Player joined the game", "[survival/main] Player left the game",
                     "[lobby/main] Player joined the game", "[lobby/main] Player left the game"):
            self.assertEqual(sum(l.endswith(line) for l in said), 1, line)
        console = (self.root / "test-console.log").read_text(encoding="utf-8")
        self.assertIn("[survival/main] Player joined the game\n", console)
        self.assertIn("[lobby/main] Player left the game\n", console)
        for name in ("survival/main", "lobby/main"):
            self.assertEqual(lines(f"instances/{name}/latest.log"), [l for l in said if f": [{name}] " in l])
        if os.name != "nt":
            self.assertEqual((logs / "latest.log").stat().st_mode & 0o777, 0o600)

        # The next start begins new files.
        self.start()
        self.console("list", "Nobody is online")
        deadline = time.monotonic() + 5
        while len(old := sorted(logs.glob("*-*-*-*.log.gz"))) < 2 and time.monotonic() < deadline:
            time.sleep(0.05)
        old = [gzip.decompress(path.read_bytes()).decode().splitlines() for path in old]
        self.assertEqual(old, [["From before"], said])
        self.stop()

        # Whatever ends the server is in there as well.
        with socket.create_server((HOST, PORT)):
            self.run_cli("--bind", f"{HOST}:{PORT}", "--metrics-bind", f"{HOST}:{METRICS}", success=False)
        self.assertTrue(any("ERROR panic: " in l for l in lines("latest.log")))

    def test_the_network_has_a_message_of_its_own(self):
        self.install_network(survival='motd = "Entry"\n', lobby="")
        self.start()
        self.assertEqual(self.status()["description"]["text"], "Entry")
        self.stop()
        network = self.root / "network.toml"
        network.write_text(network.read_text(encoding="utf-8") + 'motd = "The whole Network"\n', encoding="utf-8")
        self.start()
        self.assertEqual(self.status()["description"]["text"], "The whole Network")

    def test_a_single_server_reloads_and_keeps_its_command_line(self):
        self.start("--gamemode", "2")
        config = self.root / "server.toml"
        first = config.read_text(encoding="utf-8")
        player = self.connect("Player", view_distance=12)
        self.wait(player, lambda c: len(c.chunks) >= 81, "Chunks of view distance 4")
        config.write_text(first.replace("view_distance = 4", "view_distance = 7").replace("max_players = 20", "max_players = 30")
                          .replace("127.0.0.1:25565", "127.0.0.1:25566").replace('gamemode = "survival"', 'gamemode = "creative"')
                          .replace('motd = "An AtomicMC Server"', 'motd = "Changed"').replace("online_mode = false", "online_mode = true"),
                          encoding="utf-8")
        self.console("network reload --preview", "This was a preview")
        self.assertEqual(self.status()["description"]["text"], "An AtomicMC Server")
        said = self.console("network reload", "Needs a restart of the server: online_mode false → true")
        # The command line has the last word about the listeners and the game mode.
        self.assertNotIn("bind", said)
        self.assertNotIn("gamemode", said)
        status = self.status()
        self.assertEqual((status["description"]["text"], status["players"]["max"]), ("Changed", 30))
        self.wait(player, lambda c: len(c.chunks) >= 225, "Chunks of view distance 7")
        self.console("op Newcomer", "Newcomer")
        self.command(self.connect("Newcomer"), "data get entity @s playerGameType", ", 2)")
        config.unlink()
        self.console("network reload", "Nothing changed. There is neither a server.toml nor a network.toml")
        self.assertFalse(config.exists())
        config.write_text(first, encoding="utf-8")

    def test_an_address_waits_between_logins(self):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as route:
            try:
                route.connect(("192.0.2.1", 9))  # Sends nothing.
            except OSError:
                self.skipTest("This machine has no address but its own")
            outside = route.getsockname()[0]
        config = self.root / "server.toml"
        config.write_text('[joins]\nseconds_per_ip = 2\n[gameplay]\nlevel_type = "flat"\n', encoding="utf-8")
        self.start(bind="0.0.0.0")

        def refused(name):
            client = Client(socket.create_connection((outside, PORT), timeout=3), name)
            client._send_packet(0, mc.pack_varint(mc.PROTOCOL_VERSION) + mc.pack_str(HOST)
                                + struct.pack(">H", PORT) + mc.pack_varint(2))
            client._send_packet(mc.LOGIN_SB_HELLO, mc.pack_str(name) + client.uuid.bytes)
            packet, payload = self.last_packet(client)
            self.assertEqual(packet, mc.LOGIN_CB_DISCONNECT)
            self.assertIn(b"Somebody joined from your connection a moment ago. Try again in ", payload)

        # Who looks at the list of servers first can still join at once.
        for _ in range(3):
            self.status(outside)
        self.login("First", outside)
        first = time.monotonic()
        refused("Second")
        # Another address, and the one of this machine itself always.
        self.login("Third")
        self.login("Fourth")
        # Having been refused does not make the wait longer.
        time.sleep(max(0, first + 1.2 - time.monotonic()))
        refused("Second")
        time.sleep(max(0, first + 2.1 - time.monotonic()))
        self.login("Second", outside)
        config.write_text(config.read_text(encoding="utf-8").replace("_ip = 2", "_ip = 0"), encoding="utf-8")
        self.console("network reload", "joins (seconds_per_ip 2, max_per_tick 5) → (seconds_per_ip 0, max_per_tick 5)")
        self.login("Fifth", outside)
        self.login("Sixth", outside)

    def test_a_rush_comes_in_one_after_the_other(self):
        config = self.root / "server.toml"
        config.write_text('[joins]\nmax_per_tick = 1\n[gameplay]\nlevel_type = "flat"\nmax_players = 200\n', encoding="utf-8")
        self.start()

        def rush(prefix, count):
            """How long it takes until everybody has a place."""
            begin = time.monotonic()
            clients = [self.wait_for_place(f"{prefix}{i}") for i in range(count)]
            for client in clients:
                client._recv_packet(timeout=20)
            took = time.monotonic() - begin
            self.leave(*clients)
            return took

        rush("Warm", 1)
        self.assertGreater(rush("Slow", 40), 1.8)  # 40 ticks are 2 seconds.
        # Those who hang up while they wait take no place.
        self.leave(*[self.wait_for_place(f"Gone{i}") for i in range(60)])
        begin = time.monotonic()
        self.connect("Player")
        self.assertLess(time.monotonic() - begin, 2)
        config.write_text(config.read_text(encoding="utf-8").replace("tick = 1", "tick = 0"), encoding="utf-8")
        self.console("network reload", "max_per_tick 1) → ")
        self.assertLess(rush("Fast", 40), 1.5)

    def test_stop_saves_and_save_all_exports(self):
        (self.root / "server.toml").write_text('[gameplay]\nlevel_type = "flat"\n', encoding="utf-8")
        self.start()
        self.console(f"rank grant {ADMIN} admin", "admin")
        self.command(self.connect(), "setblock 1 100 1 diamond_block", "commands.setblock.success")
        # Right after the change, and with somebody online.
        self.server.stdin.write("stop\n")
        self.server.stdin.flush()
        self.server.wait(timeout=20)
        self.stop()
        self.assertEqual(list(self.root.rglob("*.mca")), [])

        self.start()
        self.command(self.connect(), "execute if block 1 100 1 diamond_block", "commands.execute.conditional.pass")
        self.console("save-all", "region files)")
        self.assertIn("r.0.0.mca", [f.name for f in self.root.rglob("*.mca")])

    @unittest.skipIf(os.name == "nt", "Windows ends processes without a signal")
    def test_signals_to_stop_save_like_stop(self):
        (self.root / "server.toml").write_text('[gameplay]\nlevel_type = "flat"\n', encoding="utf-8")
        self.start()
        self.console(f"rank grant {ADMIN} admin", "admin")
        # `systemctl stop` and `docker stop`, a terminal that closes, and Ctrl+C.
        for x, sent in enumerate((signal.SIGTERM, signal.SIGHUP, signal.SIGINT)):
            if x:
                self.start()
            player = self.connect()
            if x:
                self.command(player, f"execute if block {x - 1} 100 1 diamond_block", "commands.execute.conditional.pass")
            self.command(player, f"setblock {x} 100 1 diamond_block", "commands.setblock.success")
            self.server.send_signal(sent)
            self.assertEqual(self.server.wait(timeout=20), 0, sent)
            self.assertIn("Shutdown complete", (self.root / "test-console.log").read_text(encoding="utf-8"))
            self.stop()
        self.start()
        self.command(self.connect(), "execute if block 2 100 1 diamond_block", "commands.execute.conditional.pass")

    def test_reloads_while_players_hop(self):
        """Instances come, go and get other names while players move between them. Nothing hangs, and nothing is lost."""
        self.install_network(survival="", lobby="", arena="")
        self.start()
        names = [f"Hopper{i}" for i in range(4)]
        hoppers = [self.connect(name) for name in names]
        for client in hoppers:
            client.drain_until(lambda c: c.pos is not None, timeout=5)
        for i, name in enumerate(names):
            self.console(f"perm user allow {name} minecraft.command.give", name)
            hoppers[i].send_command(f"give @s diamond {i + 1}")
            self.wait(hoppers[i], lambda c: c.has_item("diamond"), "Received diamonds")
        done = threading.Event()
        problems = []

        def hop(client, places):
            try:
                while not done.is_set():
                    client.send_command(f"instance {next(places)}")
                    client.drain(0.12)
            except Exception as error:  # Reported by the test itself.
                problems.append(f"{client.username}: {error!r}")

        places = ["lobby", "arena", "survival", "nowhere", "cave"]
        threads = [threading.Thread(target=hop, args=(c, itertools.cycle(places[i:] + places[:i]))) for i, c in enumerate(hoppers)]
        for thread in threads:
            thread.start()
        services = self.root / "services"
        away = self.root / "away"
        try:
            for count in range(12):
                self.move(services / "arena", away)
                self.console("network reload", "Removed Instance arena/main")
                time.sleep(0.15)
                self.move(away, services / "arena")
                self.console("network reload", "New Instance arena/main")
                old, new = ("lobby", "cave") if count % 2 == 0 else ("cave", "lobby")
                self.move(services / old, services / new)
                self.console("network reload", f"{old}/main is {new}/main now")
                time.sleep(0.15)
        finally:
            done.set()
            for thread in threads:
                thread.join(20)
        self.assertFalse(problems)
        self.assertFalse(any(thread.is_alive() for thread in threads))
        self.assertEqual(sorted(path.name for path in services.iterdir()), ["arena", "lobby", "survival"])
        for i, client in enumerate(hoppers):
            client.drain(0.5)
            self.assertFalse(client._closed)
            if not client.has_item("diamond"):
                self.switch(client, "instance survival", "survival/main")
            self.wait(client, lambda c: any(s and s["count"] == i + 1 for s in c.player_inventory), "Diamonds are still there")
        # What the arena saved while its folder was away waits there until somebody enters it again.
        self.switch(hoppers[0], "instance arena", "arena/main")
        self.leave(*hoppers)
        self.wait_until_asleep()
        self.assertFalse((self.root / "state/removed").exists())
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        # Who hops to an Instance after its folder has moved and before the reload is told so, and that is right.
        errors = [line for line in log.splitlines() if "ERROR" in line and "is gone, so its Instance stays asleep" not in line]
        self.assertEqual(errors, [])
        self.assertNotIn("panicked", log)

    def test_saves_are_complete_when_a_world_wakes(self):
        """Leaving, falling asleep and coming back at once never shows an older state."""
        self.install_network(survival="", lobby="")
        self.start()
        admin = self.connect()
        x, y, z = (int(value) for value in admin.pos)
        self.command(admin, f"fill {x + 3} {y} {z - 16} {x + 34} {y + 2} {z + 15} "
                            "chest{Items:[{Slot:0b,id:\"minecraft:stone\",count:5}]}", "commands.fill.success")
        for count in range(1, 9):
            if count > 1:
                self.command(admin, "clear @s", "commands.clear")
            admin.send_command(f"give @s diamond {count}")
            self.wait(admin, lambda c: any(i and i["count"] == count for i in c.player_inventory), "Received diamonds")
            self.command(admin, f"item replace block {x + 3} {y} {z} container.0 with emerald {count}", "commands.item")
            if count % 2:
                self.leave(admin)
                self.wait_until_asleep()
                admin = self.connect()
            else:
                self.switch(admin, "instance lobby", "lobby/main")
                self.switch(admin, "instance survival", "survival/main")
            self.assertEqual([i["count"] for i in admin.player_inventory if i], [count])
            self.command(admin, f"data get block {x + 3} {y} {z} Items[0].count", f", {count})")

    def test_newest_login_replaces_the_old_connection(self):
        self.install_network(survival="", lobby="")
        self.start()
        watcher = self.connect("Watcher")
        old = self.connect()
        old.send_command("give @s diamond 5")
        self.wait(old, lambda c: c.has_item("diamond"), "Received inventory")
        started = time.monotonic()
        new = self.connect()
        self.assertLess(time.monotonic() - started, 5)
        self.assertTrue(new.has_item("diamond"))
        packet, payload = self.last_packet(old)
        self.assertEqual(packet, 0x1C)  # Disconnect (Play CB)
        self.assertIn(b"multiplayer.disconnect.duplicate_login", payload)
        self.command(watcher, "list", "commands.list.players(2")

        # From another Instance, where the world itself would not notice.
        self.switch(new, "instance lobby", "lobby/main")
        new.send_command("give @s emerald")
        self.wait(new, lambda c: c.has_item("emerald"), "Received lobby inventory")
        third = self.connect()
        self.last_packet(new)
        self.assertTrue(third.has_item("diamond"))
        self.assertFalse(third.has_item("emerald"))
        self.switch(third, "instance lobby", "lobby/main")
        self.assertTrue(third.has_item("emerald"))
        self.command(third, "list", "commands.list.players(1")
        self.leave(third)

        # A client that froze while joining.
        frozen = self.wait_for_place("Frozen")
        started = time.monotonic()
        self.connect("Frozen")
        self.assertLess(time.monotonic() - started, 5)
        self.last_packet(frozen)

        # Nobody else is needed to get rid of a client that never answers.
        started = time.monotonic()
        silent = self.login("Silent")
        self.last_packet(silent, timeout=40)
        self.assertGreater(time.monotonic() - started, 29)

    def test_scaffold_upgrade_transfer_and_restart(self):
        self.start()
        config = self.root / "server.toml"
        self.assertTrue(config.is_file())
        self.assertFalse((self.root / "services").exists())
        for folder in ("plugins", "scripts", "worlds/survival", "state", "logs"):
            self.assertTrue((self.root / folder).is_dir())
        self.assertIn("ready", (self.root / "logs/latest.log").read_text(encoding="utf-8"))
        self.assertIn("Stop the server", self.run_cli("upgrade", success=False))
        self.stop()

        updated = (
            config.read_text(encoding="utf-8").replace('level_type = "normal"', 'level_type = "flat"')
            .replace('difficulty = "normal"', 'difficulty = "peaceful"')
            .replace("[gameplay]\n", f'[gameplay]\noperators = ["{ADMIN}"]\n')
            .replace("whitelist = false", "whitelist = true")
            .replace('motd = "An AtomicMC Server"', 'motd = "Phase One Survival"')
        )
        config.write_text(updated, encoding="utf-8")
        (self.root / "plugins/claims.wasm").write_bytes(b"fixture")
        (self.root / "scripts/welcome.sk").write_text("# fixture", encoding="utf-8")
        self.start()
        admin = self.connect()
        self.assertNotIn(b"\x08instance", admin.command_tree)
        self.assertEqual(admin.view_distance, 4)
        self.command(admin, "whitelist add LayoutGuest", "LayoutGuest")
        self.command(admin, "whitelist add LayoutStaff", "LayoutStaff")
        admin.send_command("give @s diamond 3")
        self.wait(admin, lambda c: c.has_item("diamond"), "Received standalone inventory")
        x, y, z = (int(value) for value in admin.pos)
        x += 2
        self.command(admin, f"setblock {x} {y} {z} diamond_block", "commands.setblock.success")
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:diamond_block", "Placed standalone block")
        self.command(admin, f"tp @s {x + 1.5} {y} {z + 0.5}", "commands.teleport.success")
        self.wait(admin, lambda c: c.pos == (x + 1.5, y, z + 0.5), "Teleported in standalone")
        survival_position = admin.pos
        self.stop()
        self.start()
        admin = self.connect()
        self.assertEqual(admin.pos, survival_position)
        self.assertTrue(admin.has_item("diamond"))
        # The operator has a rank now; nothing else changed.
        updated = updated.replace(f'operators = ["{ADMIN}"]\n', "")
        self.assertEqual(config.read_text(encoding="utf-8"), updated)
        self.stop()
        print("PASS first boot, operator/whitelist, edited settings, standalone restart", flush=True)

        self.assertIn("survival/main", self.run_cli("upgrade", "--preview"))
        self.assertTrue(config.exists())
        self.assertFalse((self.root / "network.toml").exists())
        self.run_cli("upgrade")
        self.assertFalse(config.exists())
        self.assertEqual((self.root / "state/standalone-server.toml").read_text(encoding="utf-8"), updated)
        main = self.root / "services/survival/instances/main"
        self.assertTrue((main / "plugins/claims.wasm").is_file())
        self.assertTrue((main / "scripts/welcome.sk").is_file())
        self.assertFalse((self.root / "plugins/claims.wasm").exists())
        network = tomllib.loads((self.root / "network.toml").read_text(encoding="utf-8"))
        self.assertEqual(network["entry_service"], "survival")
        self.assertNotIn("operators", network)
        self.install_service("lobby", "fewest_players", {"a": f'max_players = 1\noperators = ["{ADMIN}"]\n', "b": ""})
        self.install_service("locked", "fixed", {"main": "whitelist = true\n"})
        self.install_service("random", "random", {"main": ""})
        self.start()
        admin = self.connect()
        guest = self.connect("LayoutGuest", virtual_host="lobby")
        staff = self.connect("LayoutStaff")
        self.assertEqual(admin.pos, survival_position)
        self.assertTrue(admin.has_item("diamond"))
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:diamond_block", "Migrated standalone block")
        self.assertIn(b"\x08instance", admin.command_tree)
        self.assertIn(b"\x06server", admin.command_tree)
        # Everybody can travel, and only the operator can do more.
        self.assertIn(b"\x08instance", guest.command_tree)
        self.assertNotIn(b"\x04give", guest.command_tree)
        self.command(guest, "instance", "Current Instance: survival/main")
        self.command(admin, "instance locked/main", "not whitelisted")
        self.command(admin, "server unknown", "Unknown Instance")
        self.command(admin, "instance", "Current Instance: survival/main")
        admin._send_packet(mc.SB_COMMAND_SUGGESTION, mc.pack_varint(71) + mc.pack_str("/server lob"))
        self.wait(admin, lambda c: any(e.get("id") == 71 and ("lobby/b", None) in e.get("list", []) for e in c.events), "Wire suggestions")
        self.command(admin, "tp @s LayoutGuest", "commands.teleport.success")
        self.command(admin, f"tp @s {survival_position[0]} {survival_position[1]} {survival_position[2]}", "commands.teleport.success")
        self.wait(admin, lambda c: c.pos == survival_position, "Restored test position")
        print("PASS upgrade preserved worlds, settings, extensions, inventory, position and access lists", flush=True)

        self.switch(admin, "instance lobby", "lobby/a")
        self.command(staff, "instance lobby/a", "Server is full")
        self.assertEqual(staff.logins, 1)
        self.assertFalse(admin.has_item("diamond"))
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:air", "Lobby does not inherit survival blocks")
        self.command(admin, "instance lobby/a", "already in that Instance")
        self.switch(admin, "server lobby", "lobby/b")
        self.assertNotIn(b"\x04give", admin.command_tree)
        self.switch(admin, "instance random", "random/main")
        self.switch(admin, "instance survival/main", "survival/main")
        self.assertTrue(admin.has_item("diamond"))
        self.assertEqual(admin.pos, survival_position)
        # A player in another Instance must never be selectable through vanilla teleport.
        self.switch(admin, "instance lobby/a", "lobby/a")
        self.command(admin, "tp @s LayoutGuest", "argument.entity.notfound.entity")
        self.switch(admin, "server survival", "survival/main")
        print("PASS operator gate, same TCP, fixed/fewest/random, alias, suggestions and Instance-scoped /tp", flush=True)
        self.stop()
        self.start()
        admin = self.connect()
        self.assertEqual(admin.pos, survival_position)
        self.assertTrue(admin.has_item("diamond"))
        self.wait(admin, lambda c: c.get_block_from_chunks(x, y, z) == "minecraft:diamond_block", "Block after network restart")
        self.switch(admin, "instance lobby/b", "lobby/b")
        self.switch(admin, "server survival", "survival/main")
        self.assertTrue(admin.has_item("diamond"))
        admin.send_command("execute in minecraft:the_nether run tp @s 2.5 100 2.5")
        self.wait(admin, lambda c: c.dimension == "minecraft:the_nether"
                  and c.pos == (2.5, 100.0, 2.5), "Reached the Nether in survival")
        self.switch(admin, "server lobby/b", "lobby/b")
        self.assertEqual(admin.dimension, "minecraft:overworld")
        self.switch(admin, "instance survival", "survival/main")
        self.assertEqual(admin.dimension, "minecraft:the_nether")
        self.assertEqual(admin.pos, (2.5, 100.0, 2.5))
        self.assertTrue(admin.has_item("diamond"))
        self.stop()
        print("PASS Network restart, repeat transfer, and per-Instance dimension restoration", flush=True)

        marker = self.root / "state/upgrade-in-progress"
        marker.touch()
        self.assertIn("Layout upgrade is incomplete", self.run_cli(success=False))
        self.run_cli("upgrade")
        self.assertFalse(marker.exists())

        config.write_text(updated, encoding="utf-8")
        self.assertIn("Both server.toml and network.toml", self.run_cli(success=False))
        config.unlink()
        instance = self.root / "services/lobby/instances/a/instance.toml"
        recorded = instance.read_text(encoding="utf-8")
        self.assertIn('storage_id = "lobby.a"', recorded)
        instance.write_text(recorded.replace('storage_id = "lobby.a"', 'storage_id = "standalone"'), encoding="utf-8")
        self.assertIn("duplicate storage_id", self.run_cli(success=False))
        print("PASS ambiguous layout and duplicate storage ID rejected", flush=True)


if __name__ == "__main__":
    unittest.main(verbosity=2)
