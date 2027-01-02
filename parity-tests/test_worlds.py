"""Worlds of an Instance, its spawn, and the looks of chat and tab. Does not read or write Paper goldens."""

import gzip
import itertools
import re
import shutil
import struct
import threading
import time
import tomllib
import unittest

import test_layout as layout
from harness import mc_protocol as mc

ADMIN = layout.ADMIN


class Client(layout.Client):
    tab = None
    difficulty = None

    def _handle_play_packet(self, packet, payload):
        if not self.configuring:
            if packet == 0x73:  # Set Tab List Header And Footer (Play CB)
                r = mc.PacketReader(payload)
                self.tab = tuple(mc.nbt_text_to_plain(r.read_nbt()) for _ in range(2))
            if packet == 0x0A:  # Change Difficulty (Play CB)
                self.difficulty = payload[0]
        before = self.dimension
        super()._handle_play_packet(packet, payload)
        if packet == mc.CB_RESPAWN and self.dimension != before:
            # Another level for the client: nothing of the old one is left.
            self.chunks.clear()
            self.blocks_seen.clear()
            self.entities.clear()


layout.Client = Client


def nbt(value, name=None):
    """Binary NBT of plain values: `(kind, value)` for numbers and arrays."""
    if isinstance(value, dict):
        body = b"".join(nbt(v, k) for k, v in value.items()) + b"\0"
        kind = 10
    elif isinstance(value, str):
        raw = value.encode()
        kind, body = 8, struct.pack(">H", len(raw)) + raw
    elif isinstance(value, list):
        parts = [nbt(v) for v in value]
        inner = parts[0][0] if parts else 0
        kind, body = 9, bytes([inner]) + struct.pack(">i", len(parts)) + b"".join(p[1] for p in parts)
    else:
        kind, raw = value
        forms = {"b": (1, ">b"), "s": (2, ">h"), "i": (3, ">i"), "l": (4, ">q"), "f": (5, ">f"), "d": (6, ">d")}
        if kind == "bytes":
            kind, body = 7, struct.pack(">i", len(raw)) + bytes(raw)
        elif kind == "ints":
            kind, body = 11, struct.pack(f">i{len(raw)}i", len(raw), *raw)
        else:
            kind, body = forms[kind][0], struct.pack(forms[kind][1], raw)
    if name is None:
        return kind, body
    raw = name.encode()
    return bytes([kind]) + struct.pack(">H", len(raw)) + raw + body


class WorldsTest(layout.ServerTest):
    def begin(self, extra="", gameplay=""):
        """A flat, peaceful server with an admin."""
        (self.root / "server.toml").write_text(
            f'online_mode = false\n{extra}\n[gameplay]\nlevel_type = "flat"\ndifficulty = "easy"\nspawn_monsters = false\n{gameplay}', encoding="utf-8")
        self.start()
        self.console(f"op {ADMIN}", ADMIN)
        return self.connect()

    def config(self, name):
        return tomllib.loads((self.root / f"worlds/{name}/world.toml").read_text(encoding="utf-8"))

    def make(self, line, name):
        return self.console(line, f"{name} is ready")

    def go(self, client, world, dimension=None):
        client.send_command(f"world tp {world}")
        dimension = dimension or ("minecraft:overworld" if world == "survival" else f"atomicmc:{world}")
        self.wait(client, lambda c: c.dimension == dimension and len(c.chunks) >= 9, f"In {world}")
        client.drain(0.3)

    def block(self, client, x, y, z, name):
        self.wait(client, lambda c: (c.get_block_from_chunks(x, y, z) or "").split("[")[0] == f"minecraft:{name}", f"{name} at {x} {y} {z}")

    def test_a_world_keeps_what_happens_in_it(self):
        admin = self.begin()
        self.make("world create farms flat 42", "farms")
        self.assertEqual(self.config("farms"), {"type": "flat", "seed": 42})
        self.console("world create farms", "There is a World farms already")
        self.console("world create Farms", "cannot be the name of a World")
        self.console("world create survival", "already")
        self.go(admin, "farms")
        self.block(admin, 0, -61, 0, "grass_block")
        admin.send_command("setblock 3 -60 3 diamond_block")
        self.block(admin, 3, -60, 3, "diamond_block")
        self.command(admin, 'setblock 4 -60 3 chest{Items:[{Slot:2b,id:"minecraft:apple",count:7}]}', "commands.setblock.success")
        self.command(admin, 'summon pig 5 -60 5 {Tags:["mine"],NoAI:1b}', "commands.summon.success")
        self.command(admin, "time set 6000", "commands.time.set")
        self.command(admin, "give @s emerald 3", "commands.give.success")
        # Only here
        self.command(admin, "execute in minecraft:overworld run setblock 3 -60 3 gold_block", "commands.setblock.success")
        self.command(admin, "execute in atomicmc:farms if block 3 -60 3 diamond_block", "commands.execute.conditional.pass")
        self.command(admin, "execute in atomicmc:nowhere run seed", "argument.dimension.invalid")
        self.command(admin, "seed", "42")
        self.go(admin, "survival")
        self.block(admin, 3, -60, 3, "gold_block")
        self.assertTrue(admin.has_item("emerald"))
        self.command(admin, "execute if entity @e[tag=mine,distance=..100]", "commands.execute.conditional.fail")
        self.command(admin, "world list", "farms: flat, nobody is there")
        # Its other dimensions are its own, too.
        self.command(admin, "execute in atomicmc:farms/the_nether run forceload add 0 0", "commands.forceload.added.single")
        self.command(admin, "execute in atomicmc:farms/the_nether run setblock 0 100 0 glowstone", "commands.setblock.success")
        self.go(admin, "farms")
        self.command(admin, "tp @s 8.5 -60 8.5", "commands.teleport.success")
        for _ in range(2):
            self.stop()
            self.start()
            admin = self.connect()
            # Where somebody was in it is remembered as well.
            self.wait(admin, lambda c: c.dimension == "atomicmc:farms", "Still in farms")
            self.assertAlmostEqual(admin.pos[0], 8.5, places=1)
            self.block(admin, 3, -60, 3, "diamond_block")
            self.command(admin, "data get block 4 -60 3 Items", "count: 7")
            self.command(admin, "execute if entity @e[tag=mine]", "commands.execute.conditional.pass")
            self.command(admin, "execute in atomicmc:farms/the_nether if block 0 100 0 glowstone", "commands.execute.conditional.pass")
            admin.clear_capture()
            admin.send_command("time query daytime")
            self.wait(admin, lambda c: any("commands.time.query" in m for m in c.chat_log), "Time")
            self.assertLess(int(admin.chat_log[-1].split("(")[1].split(")")[0]), 9000)

    def test_a_world_nobody_is_in_is_saved_as_well(self):
        admin = self.begin()
        self.make("world create farms flat 42", "farms")
        self.go(admin, "farms")
        self.command(admin, "forceload add 0 0", "commands.forceload.added.single")
        self.command(admin, 'setblock 4 -60 3 chest{Items:[{Slot:2b,id:"minecraft:apple",count:7}]}', "commands.setblock.success")
        self.command(admin, 'summon pig 5 -60 5 {Tags:["mine"],NoAI:1b}', "commands.summon.success")
        self.command(admin, 'summon item 7 -60 7 {Item:{id:"minecraft:apple"},NoGravity:1b,Age:-32768,Tags:["mine"]}', "commands.summon.success")
        self.go(admin, "survival")
        path = self.root / "worlds/farms/world.json"
        there = "execute in atomicmc:farms positioned 5 -60 5"

        def change(count, health):
            self.command(admin, f"execute in atomicmc:farms run data modify block 4 -60 3 Items[0].count set value {count}", "commands.data.block.modified")
            self.command(admin, f"{there} as @e[type=pig,distance=..9] run data merge entity @s {{Health:{health}f}}", "commands.data.entity.modified")
            self.command(admin, f"{there} run item replace block 4 -60 3 container.5 with stick {count}", "commands.item.block.set.success")
            self.command(admin, f"{there} run tag @e[type=pig,distance=..9] add t{count}", "commands.tag.add.success.single")

        def check(count, health):
            self.command(admin, "execute in atomicmc:farms run data get block 4 -60 3 Items", f"count: {count}")
            self.command(admin, f"{there} as @e[type=pig,distance=..9] run data get entity @s Health", f"{health}")
            self.command(admin, f"{there} if items block 4 -60 3 container.5 stick[count={count}]", "commands.execute.conditional.pass")
            self.command(admin, f"{there} if entity @e[type=pig,tag=t{count},distance=..9]", "commands.execute.conditional.pass")
            self.command(admin, f"{there} if entity @e[type=item,tag=mine,distance=..9]", "commands.execute.conditional.pass")

        # Until the World rests: the save after the one that comes next leaves it out.
        admin.drain(21)
        change(9, 3)
        deadline = time.monotonic() + 25
        # A save can fall between two of the changes, so this waits for the last one.
        while "t9" not in path.read_text(encoding="utf-8") and time.monotonic() < deadline:
            admin.drain(0.5)
        admin.drain(0.5)
        # Nothing is saved any more when the process is just gone.
        self.server.kill()
        self.server.communicate()
        self.server = None
        self.stop()
        self.start()
        admin = self.connect()
        check(9, 3)
        admin.drain(11)
        change(11, 5)
        self.stop()
        self.start()
        admin = self.connect()
        check(11, 5)

    def test_what_is_different_in_a_world(self):
        admin = self.begin()
        self.make("world create arena empty", "arena")
        other = self.connect("Other")
        self.command(admin, "world set arena difficulty hard", "difficulty is hard in arena now")
        self.command(admin, "world set arena pvp false", "pvp is false in arena now")
        self.command(admin, "world set arena view_distance 2", "view_distance is 2 in arena now")
        self.command(admin, "world set arena view_distance 99", "from 2 to 32")
        self.command(admin, "world gamerule arena keepInventory true", "keepInventory is true in arena now")
        self.command(admin, "world gamerule arena doDaylightCycle false", "is false in arena")
        self.command(admin, "world gamerule arena randomTickSpeed", "randomTickSpeed is 3 in arena, as in the whole Instance")
        self.command(admin, "world set survival pvp false", "Change it in")
        self.assertEqual(self.config("arena")["settings"], {"difficulty": "hard", "pvp": False, "view_distance": 2})
        self.assertEqual(self.config("arena")["gamerules"], {"keepInventory": True, "doDaylightCycle": False})
        self.assertEqual(admin.difficulty, 1)
        for client in (admin, other):
            self.go(client, "arena") if client is admin else self.command(admin, "world tp arena Other", "Other is in arena now")
        self.wait(other, lambda c: c.dimension == "atomicmc:arena", "Sent there")
        self.block(admin, 2, 63, -2, "stone")
        self.block(admin, 3, 63, 0, "air")
        self.assertEqual((admin.pos[0], admin.pos[1]), (0.5, 64.0))
        self.wait(admin, lambda c: c.difficulty == 3, "Hard")
        self.wait(admin, lambda c: len(c.chunks) == 25, "View distance 2")
        # Vanilla commands are about the World one is in.
        self.command(admin, "gamerule keepInventory", "keepInventory, true")
        self.command(admin, "gamerule fallDamage false", "commands.gamerule.set")
        self.command(admin, "difficulty normal", "commands.difficulty.success")
        self.assertEqual(self.config("arena")["gamerules"]["fallDamage"], False)
        self.assertEqual(self.config("arena")["settings"]["difficulty"], "normal")
        # Nobody hurts anybody here, and who dies keeps everything and comes back here.
        self.command(admin, "give Other diamond 4", "commands.give.success")
        other.drain(0.3)
        before = other.health
        admin.send_interact(other.entity_id, 1)
        other.drain(0.5)
        self.assertEqual(other.health, before)
        self.command(admin, "kill Other", "commands.kill.success")
        self.wait(other, lambda c: c.health <= 0, "Dead")
        other.send_client_command(0)
        self.wait(other, lambda c: c.health > 0 and c.dimension == "atomicmc:arena", "Back in the arena")
        self.assertTrue(other.has_item("diamond"))
        self.go(admin, "survival")
        self.command(admin, "gamerule keepInventory", "keepInventory, false")
        self.command(admin, "difficulty", "options.difficulty.easy")
        # What the Instance has counts wherever there is nothing else.
        self.command(admin, "gamerule doMobLoot false", "commands.gamerule.set")
        self.command(admin, "world gamerule arena doMobLoot", "is false in arena, as in the whole Instance")
        self.command(admin, "world unset arena keepInventory", "arena has the keepInventory of the Instance now")
        self.assertNotIn("keepInventory", self.config("arena")["gamerules"])
        self.command(admin, "world info arena", "fallDamage false")

        # By hand
        path = self.root / "worlds/arena/world.toml"
        path.write_text(path.read_text(encoding="utf-8").replace("pvp = false", "pvp = true # finally"), encoding="utf-8")
        shutil.copytree(self.root / "worlds/arena", self.root / "worlds/second")
        said = self.console("network reload --preview", "This was a preview")
        self.assertIn("World arena: pvp false → true", said)
        self.assertIn("New World second", said)
        self.console("network reload", "New World second")
        admin.send_interact(other.entity_id, 1)
        self.command(admin, "world info arena", "pvp true")
        self.go(admin, "second")
        self.block(admin, 0, 63, 0, "stone")
        shutil.move(self.root / "worlds/second", self.root / "second")
        self.console("network reload", "Removed World second")
        self.wait(admin, lambda c: c.dimension == "minecraft:overworld", "Sent out")
        self.assertFalse((self.root / "worlds/second").exists())
        path.write_text(path.read_text(encoding="utf-8") + "\nblue = 1\n", encoding="utf-8")
        said = self.console("network reload", "Nothing changed")
        self.assertIn("world.toml", said)

    def test_hunger_can_be_off(self):
        admin = self.begin()
        self.make("world create arena empty", "arena")
        self.command(admin, "world set arena hunger no", "hunger is true or false")
        self.command(admin, "world set arena hunger false", "hunger is false in arena now")
        self.assertEqual(self.config("arena")["settings"], {"hunger": False})
        self.command(admin, "world info arena", "hunger false")
        self.command(admin, "effect give @s hunger infinite 60", "commands.effect.give.success")
        hungry, full = (lambda c: c.food < 15), (lambda c: c.food == 20)
        self.wait(admin, hungry, "Hungry in the first World")
        self.go(admin, "arena")
        self.wait(admin, full, "Full in the arena")
        admin.drain(3)
        self.assertEqual(admin.food, 20)
        self.command(admin, "world unset arena hunger", "arena has the hunger of the Instance now")
        self.wait(admin, hungry, "Hungry as in the Instance")
        # The first World has it from the configuration of the Instance.
        path = self.root / "server.toml"
        path.write_text(path.read_text(encoding="utf-8") + "hunger = false\n", encoding="utf-8")
        self.console("network reload", "hunger on → off")
        self.wait(admin, full, "Full everywhere")
        self.go(admin, "survival")
        admin.drain(3)
        self.assertEqual(admin.food, 20)

    def test_things_come_back_and_all_go_with_kill(self):
        admin = self.begin()
        here = {
            "tnt": [f"summon tnt {x} -60 20 {{fuse:{5000 + 1000 * x},NoGravity:1b}}" for x in range(5)],
            "pig": ["summon oak_boat 8 -60 20 {Passengers:[{id:pig,NoAI:1b}]}"],
            "oak_boat": [],
            "item": ['summon item 10 -60 20 {Item:{id:"minecraft:apple",count:3}}'],
            "arrow": ["summon arrow 12 -60 20"],
            "falling_block": ["summon falling_block 14 -50 20 {NoGravity:1b,Time:1}"],
            "armor_stand": ["summon armor_stand 16 -60 20"],
        }
        self.command(admin, "gamemode creative", "gamemode.success")
        for line in itertools.chain(*here.values()):
            self.command(admin, line, "commands.summon.success")
        counts = {f"minecraft:{kind}": max(1, len(lines)) for kind, lines in here.items()}

        def shown(c):
            kinds = [e["type"] for e in c.entities.values()]
            return {k: kinds.count(k) for k in counts}

        self.wait(admin, lambda c: shown(c) == counts, "Everything is there")
        self.stop()
        self.start()
        admin = self.connect()
        self.wait(admin, lambda c: shown(c) == counts, "Everything is there again")
        for x in range(5):
            # Each has its own fuse and not that of another one.
            admin.clear_capture()
            admin.send_command(f"execute positioned {x + .5} -60 20.5 run data get entity @e[type=tnt,sort=nearest,limit=1] fuse")
            self.wait(admin, lambda c: any("commands.data.entity.query" in m for m in c.chat_log), "Fuse")
            fuse = int("".join(ch for ch in admin.chat_log[-1].rsplit(" ", 1)[-1] if ch.isdigit()))
            self.assertTrue(4000 + 1000 * x < fuse < 5000 + 1000 * x, admin.chat_log)
        self.command(admin, "execute as @e[type=pig] on vehicle if entity @s[type=oak_boat]", "commands.execute.conditional.pass")
        self.command(admin, "kill @e[type=!player]", "commands.kill.success.multiple")
        self.wait(admin, lambda c: not any(shown(c)[k] for k in counts if k != "minecraft:item"), "Everything is gone")
        self.command(admin, "execute if entity @e[type=!player,type=!item]", "commands.execute.conditional.fail")

    def test_selectors_only_find_what_is_loaded(self):
        admin = self.begin(gameplay='gamemode = "creative"\n')
        self.make("world create farms flat 42", "farms")
        found, none = "commands.execute.conditional.pass", "commands.execute.conditional.fail"
        far = "execute in atomicmc:farms run"
        # One in another World, one far away, and one here.
        self.command(admin, f"{far} forceload add 4000 4000", "commands.forceload.added.single")
        self.command(admin, "forceload add 4000 4000", "commands.forceload.added.single")
        self.command(admin, f"{far} summon pig 4000 -60 4000 {{Tags:[other],NoAI:1b}}", "commands.summon.success")
        self.command(admin, "summon pig 4000 -60 4000 {Tags:[far],NoAI:1b}", "commands.summon.success")
        self.command(admin, "summon pig 3 -60 3 {Tags:[near],NoAI:1b}", "commands.summon.success")
        for tag in ("other", "far", "near"):
            self.command(admin, f"execute if entity @e[tag={tag}]", found)
        self.command(admin, f"{far} forceload remove all", "commands.forceload.removed.all")
        self.command(admin, "forceload remove all", "commands.forceload.removed.all")
        # The next tick lets go of the land. A command can come before that.
        def gone(c):
            c.clear_capture()
            c.send_command("execute if entity @e[tag=other]")
            c.drain_until(lambda c: any("commands.execute.conditional" in m for m in c.chat_log), timeout=2)
            return any(none in m for m in c.chat_log)

        deadline = time.monotonic() + 5
        while not gone(admin):
            self.assertLess(time.monotonic(), deadline, admin.chat_log)
        for tag, answer in (("other", none), ("far", none), ("near", found)):
            self.command(admin, f"execute if entity @e[tag={tag}]", answer)
        self.command(admin, "kill @e[type=pig]", "commands.kill.success.single")
        # They are still there when somebody comes.
        self.command(admin, "tp @s 4000 -60 4000", "commands.teleport.success")
        self.command(admin, "execute if entity @e[tag=far]", found)
        self.command(admin, "execute if entity @e[tag=near]", none)
        self.command(admin, f"{far} forceload add 4000 4000", "commands.forceload.added.single")
        self.command(admin, "execute if entity @e[tag=other]", found)
        # Where something arrives is loaded for a while.
        self.command(admin, "execute in minecraft:the_nether positioned 8 100 8 run tp @e[tag=far] ~ ~ ~", "commands.teleport.success")
        self.command(admin, "execute if entity @e[tag=far]", found)

    def test_clients_see_what_is_there(self):
        admin = self.begin(gameplay='gamemode = "creative"\n')
        kinds = {"minecraft:tnt": 6, "minecraft:item": 2, "minecraft:falling_block": 1, "minecraft:oak_boat": 1, "minecraft:armor_stand": 1}
        things = [f"summon tnt {x} -60 20 {{fuse:30000,NoGravity:1b,Tags:[t{x}]}}" for x in range(4)]
        # These two have no NBT of their own.
        things += [f"summon tnt {x} -60 20 {{fuse:30000}}" for x in (4, 6)]
        things += ['summon item 8 -60 20 {Tags:[i],Item:{id:"minecraft:apple",count:3}}', 'summon item 12 -60 20 {Item:{id:"minecraft:stick",count:1}}']
        things += ["summon falling_block 14 -50 20 {NoGravity:1b,Time:1}", "summon oak_boat 16 -60 20", "summon armor_stand 18 -60 20"]
        for line in things:
            self.command(admin, line, "commands.summon.success")

        def seen(c):
            return {k: sum(e["type"] == k for e in c.entities.values()) for k in kinds}

        def all_there(c, what):
            self.wait(c, lambda c: seen(c) == kinds, what)

        def nothing_there(c, what):
            self.wait(c, lambda c: not any(seen(c).values()), what)

        def at(c, x, z):
            return [e for e in c.entities.values() if abs(e["x"] - x) < .1 and abs(e["z"] - z) < .1]

        all_there(admin, "Everything as it appears")
        other = self.connect("Other")
        all_there(other, "Everything for whoever joins")
        for _ in range(2):
            self.command(admin, "tp Other 400 -60 400", "commands.teleport.success")
            nothing_there(other, "Nothing far away")
            all_there(admin, "Still everything for the one who stayed")
            self.command(admin, "tp Other 0 -60 0", "commands.teleport.success")
            all_there(other, "Everything after coming back")
        for _ in range(2):
            self.command(admin, "execute in minecraft:the_nether run tp Other 0 100 0", "commands.teleport.success")
            nothing_there(other, "Nothing in the Nether")
            self.command(admin, "execute in minecraft:overworld run tp Other 0 -60 0", "commands.teleport.success")
            all_there(other, "Everything after the Nether")
        # What is changed from outside is told, whether it had NBT before or not.
        self.command(admin, "tp @e[tag=t0] 0 -55 30", "commands.teleport.success")
        self.command(admin, "execute positioned 4 -60 20 run tp @e[type=tnt,sort=nearest,limit=1] 4 -60 32", "commands.teleport.success")
        self.command(admin, 'data merge entity @e[tag=t1,limit=1] {CustomName:"One"}', "commands.data.entity.modified")
        self.command(admin, 'execute positioned 6 -60 20 run data merge entity @e[type=tnt,sort=nearest,limit=1] {Glowing:1b}', "commands.data.entity.modified")
        self.command(admin, "execute positioned 8 -60 20 run data modify entity @e[tag=i,limit=1] Item.count set value 9", "commands.data.entity.modified")
        for c in (admin, other):
            self.wait(c, lambda c: at(c, .5, 30.5) and at(c, 4.5, 32.5), "Moved")
            all_there(c, "Nothing got lost")
        third = self.connect("Third")
        all_there(third, "Everything for a third one")
        third.drain(1)
        for c in (admin, other):
            c.drain(1)
            # Whoever watched knows the same as who has just come, except for what burns down meanwhile.
            for id, e in third.entities.items():
                if e["type"] in kinds:
                    mine = c.entities[id]
                    self.assertTrue(all(abs(mine[k] - e[k]) < .01 for k in "xyz"), (mine, e))
                    data = [{k: v for k, v in x["metadata"].items() if e["type"] != "minecraft:tnt" or int(k) != 8} for x in (mine, e)]
                    self.assertEqual(data[0], data[1])
        third.close()
        self.clients.remove(third)
        self.command(admin, "kill @e[tag=t2]", "commands.kill.success.single")
        kinds["minecraft:tnt"] -= 1
        for c in (admin, other):
            all_there(c, "All but one")
        self.command(admin, "execute as Other at @s run tp @e[tag=t3] 300 -60 300", "commands.teleport.success")
        kinds["minecraft:tnt"] -= 1
        for c in (admin, other):
            all_there(c, "One went out of sight")
        self.command(admin, "kill @e[type=!player]", "commands.kill.success.multiple")
        for c in (admin, other):
            c.drain(.5)
            self.assertEqual({k: n for k, n in seen(c).items() if n and k != "minecraft:item"}, {})

    def test_worlds_rest_while_nobody_is_in_them(self):
        """Except for what is kept loaded. Whatever rested goes on once somebody comes."""
        admin = self.begin()
        furnace = 'setblock 4 -60 3 furnace{Items:[{Slot:0b,id:"minecraft:beef",count:64},{Slot:1b,id:"minecraft:coal",count:9}]}'
        for name in ("rests", "works"):
            self.make(f"world create {name} flat", name)
        self.go(admin, "works")
        self.command(admin, "forceload add 0 0", "commands.forceload.added.single")
        for name in ("works", "rests"):
            self.go(admin, name)
            self.command(admin, furnace, "commands.setblock.success")
            self.command(admin, "setblock 6 -60 3 chest", "commands.setblock.success")
            self.command(admin, 'setblock 6 -59 3 hopper{Items:[{Slot:0b,id:"minecraft:apple",count:64}]}', "commands.setblock.success")
        self.go(admin, "survival")
        self.stop()
        self.start()
        admin = self.connect()
        cooked = "if items block 4 -60 3 container.2 cooked_beef"
        moved = "if items block 6 -60 3 container.0 apple[count=64]"
        admin.drain(26)
        self.command(admin, f"execute in atomicmc:works {moved}", "commands.execute.conditional.pass")
        self.command(admin, f"execute in atomicmc:works {cooked}", "commands.execute.conditional.pass")
        self.go(admin, "rests")
        self.command(admin, f"execute {cooked}", "commands.execute.conditional.fail")
        self.command(admin, f"execute {moved}", "commands.execute.conditional.fail")
        admin.drain(26)
        self.command(admin, f"execute {cooked}", "commands.execute.conditional.pass")
        self.command(admin, f"execute {moved}", "commands.execute.conditional.pass")

    def test_damage_rules_are_those_of_the_world(self):
        admin = self.begin()
        self.make("world create farms flat", "farms")
        self.command(admin, "world gamerule farms fallDamage false", "fallDamage")

        def hurts():
            admin.clear_capture()
            admin.send_command(f"damage {ADMIN} 1 minecraft:fall")
            self.wait(admin, lambda c: any("commands.damage" in m for m in c.chat_log), "Damage")
            return any("commands.damage.success" in m for m in admin.chat_log)

        self.assertTrue(hurts())
        self.go(admin, "farms")
        self.assertFalse(hurts())

    def test_blocks_and_spectators_follow_the_rules_of_the_world(self):
        admin = self.begin()
        self.make("world create farms flat", "farms")
        for rule in ("tntExplodes", "spectatorsGenerateChunks"):
            self.command(admin, f"world gamerule farms {rule} false", f"{rule} is false in farms now")
        for world, lit in (("farms", False), ("survival", True)):
            there = f"execute in {'atomicmc:farms' if world == 'farms' else 'overworld'} run "
            self.command(admin, "gamemode creative", "gamemode")
            self.go(admin, world)
            self.command(admin, there + "setblock 3 -60 3 tnt", "commands.setblock.success")
            self.command(admin, there + "setblock 4 -60 3 redstone_block", "commands.setblock.success")
            admin.drain(0.3)
            self.block(admin, 3, -60, 3, "air" if lit else "tnt")
            self.command(admin, "gamemode spectator", "commands.gamemode.success")
            admin.send_command("tp @s 5000 0 5000")
            admin.drain(2.0)
            self.assertEqual((5000 // 16, 5000 // 16) in admin.chunks, lit, world)

    def test_clones_resets_and_goes_away(self):
        admin = self.begin()
        admin.send_command("setblock 2 -60 2 gold_block")
        self.block(admin, 2, -60, 2, "gold_block")
        self.make("world clone survival copy", "copy")
        self.go(admin, "copy")
        self.block(admin, 2, -60, 2, "gold_block")
        admin.send_command("setblock 2 -60 2 iron_block")
        self.block(admin, 2, -60, 2, "iron_block")
        self.make("world clone copy again", "again")
        self.go(admin, "again")
        self.block(admin, 2, -60, 2, "iron_block")
        self.command(admin, "world reset again", "again is as new")
        self.wait(admin, lambda c: c.dimension == "minecraft:overworld", "Sent out by the reset")
        self.block(admin, 2, -60, 2, "gold_block")
        self.go(admin, "again")
        self.block(admin, 2, -60, 2, "air")
        self.command(admin, "world unload again", "again is closed")
        self.wait(admin, lambda c: c.dimension == "minecraft:overworld", "Sent out")
        self.command(admin, "world tp again", "again is not loaded")
        self.assertFalse(self.config("again")["loaded"])
        self.command(admin, "world list", "again: not loaded")
        self.command(admin, "world load again", "again is open")
        self.go(admin, "again")
        # Somebody whose World goes away while they are not there starts at the spawn.
        self.leave(admin)
        self.console("world delete again", "again is gone")
        self.assertFalse((self.root / "worlds/again").exists())
        kept = list((self.root / "state/removed/worlds/standalone").iterdir())
        self.assertEqual([p.name.split("-")[0] for p in kept], ["again", "again"])
        admin = self.connect()
        self.assertEqual(admin.dimension, "minecraft:overworld")
        self.console("world delete survival", "survival is the first World")
        self.make("world create again flat", "again")
        self.go(admin, "again")
        self.block(admin, 2, -60, 2, "air")

    def redstone(self, client):
        """A clock of repeaters across the border of two chunks, and a command block that repeats."""
        for command in ("fill 15 -60 3 16 -60 3 redstone_wire", "fill 15 -60 6 16 -60 6 redstone_wire",
                        "fill 15 -60 4 15 -60 5 repeater[facing=north,delay=4]", "fill 16 -60 4 16 -60 5 repeater[facing=south,delay=4]",
                        "setblock 14 -60 3 redstone_block"):
            client.send_command(command)
        client.drain(0.25)
        client.send_command("setblock 14 -60 3 air")
        client.send_command('setblock 10 -60 3 repeating_command_block{auto:1b,Command:"execute if block ~ ~ ~ stone"}')
        # A comparator shows how full a chest is.
        client.send_command('setblock 6 -60 3 chest{Items:[{Slot:0b,id:"minecraft:stone",count:64},{Slot:1b,id:"minecraft:stone",count:64}]}')
        client.send_command("setblock 6 -60 4 comparator[facing=north]")
        client.send_command("setblock 6 -60 5 redstone_wire")
        self.goes_on(client)

    def goes_on(self, client):
        def answers(command, enough):
            seen = set()
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline and not enough(seen):
                client.clear_capture()
                client.send_command(command)
                self.wait(client, lambda c: c.chat_log, command)
                seen.add(client.chat_log[-1])
                client.drain(0.07)
            self.assertTrue(enough(seen), f"{command}: {seen}")

        answers("execute if block 15 -60 4 repeater[powered=true]", lambda seen: len(seen) > 1)
        answers("data get block 10 -60 3 LastExecution", lambda seen: len(seen) > 1)
        self.command(client, "data get block 6 -60 4 OutputSignal", " 2")

    def test_redstone_goes_on_after_a_break(self):
        admin = self.begin()
        self.make("world create farms flat", "farms")
        for world in ("survival", "farms"):
            self.go(admin, world)
            self.command(admin, "tp @s 12 -60 8", "commands.teleport.success")
            self.redstone(admin)
        self.make("world clone survival copy", "copy")
        self.console("save-all", "Saved the game")
        (self.root / "imports").mkdir(exist_ok=True)
        shutil.copytree(self.root / "worlds/survival/tenants/standalone/world", self.root / "imports/old")
        (self.root / "imports/old/level.dat").write_bytes(gzip.compress(nbt({"Data": {"WorldGenSettings": {"seed": ("l", 1)}}}, "")))
        self.make("world import museum old", "museum")
        for world in ("copy", "museum"):
            self.go(admin, world)
            self.command(admin, "tp @s 12 -60 8", "commands.teleport.success")
            self.goes_on(admin)
        for sleeps in (False, True):
            if sleeps:
                self.leave(admin)
                self.wait_until_asleep()
            else:
                self.stop()
                self.start("--hibernate-ticks", "20")
            admin = self.connect()
            for world in ("survival", "farms", "copy", "museum"):
                self.go(admin, world)
                self.goes_on(admin)

    def test_a_building_and_a_vanilla_world(self):
        # A platform with a chest and a sign, and a pillar in the middle nobody can stand in
        palette = {"minecraft:air": ("i", 0), "minecraft:oak_planks": ("i", 1), "minecraft:chest[facing=south,type=single,waterlogged=false]": ("i", 2),
                   "minecraft:lava[level=0]": ("i", 3), "future:block": ("i", 4)}
        width, height, length = 21, 4, 21
        data = [0] * (width * height * length)
        for z in range(length):
            for x in range(width):
                data[z * width + x] = 1
        at = lambda x, y, z: (y * length + z) * width + x
        data[at(10, 1, 10)] = 3
        data[at(3, 1, 4)] = 2
        data[at(5, 1, 5)] = 4
        schem = {"Schematic": {
            "Version": ("i", 3), "DataVersion": ("i", 4440), "Width": ("s", width), "Height": ("s", height), "Length": ("s", length),
            "Blocks": {"Palette": palette, "Data": ("bytes", data),
                       "BlockEntities": [{"Id": "minecraft:chest", "Pos": ("ints", [3, 1, 4]), "Data": {
                           "Items": [{"Slot": ("b", 0), "id": "minecraft:diamond", "count": ("i", 9)}]}}]},
            "Entities": [{"Id": "minecraft:cow", "Pos": [("d", 8.5), ("d", 1.0), ("d", 8.5)], "Data": {"Tags": ["mine"], "NoAI": ("b", 1)}}]}}
        (self.root / "schematics/lobbies").mkdir(parents=True)
        (self.root / "schematics/lobbies/small one.schem").write_bytes(gzip.compress(nbt(schem, "")))
        (self.root / "schematics/broken.schem").write_bytes(b"\x1f\x8bno")
        admin = self.begin()
        # What is good to know comes below that it is ready.
        said = self.console("world schematic lobby lobbies/small one.schem", "future:block (1)")
        self.assertIn("lobby is ready", said)
        self.assertIn("21 x 4 x 21 blocks, 1 entities", said)
        self.console("world schematic other broken.schem", "There is no World other, because this went wrong: broken.schem: it is")
        self.console("world schematic other ../server.toml", "is not in schematics/")
        self.console("world schematic other nothing.schem", "There is no nothing.schem")
        self.assertFalse((self.root / "worlds/other").exists())
        self.assertEqual(self.config("lobby")["made_from"], "lobbies/small one.schem")
        self.go(admin, "lobby")
        # Next to the lava in the middle, on the planks
        self.assertEqual(admin.pos[1], 65.0)
        self.assertLessEqual(max(abs(admin.pos[0] - 0.5), abs(admin.pos[2] - 0.5)), 1.0)
        self.assertNotEqual((admin.pos[0], admin.pos[2]), (0.5, 0.5))
        self.block(admin, 0, 65, 0, "lava")
        self.block(admin, -10, 64, -10, "oak_planks")
        self.block(admin, 11, 64, 0, "air")
        self.command(admin, "data get block -7 65 -6 Items", "count: 9")
        self.command(admin, "execute if entity @e[tag=mine]", "commands.execute.conditional.pass")
        admin.send_command("setblock 0 66 0 bedrock")
        self.block(admin, 0, 66, 0, "bedrock")
        self.command(admin, "data merge block -7 65 -6 {Items:[]}", "commands.data.block.modified")
        self.command(admin, "world setspawn", "comes in at")
        self.command(admin, "world reset lobby", "lobby is as new")
        self.wait(admin, lambda c: c.dimension == "minecraft:overworld", "Sent out")
        self.go(admin, "lobby")
        self.block(admin, 0, 66, 0, "air")
        self.command(admin, "data get block -7 65 -6 Items", "count: 9")
        self.command(admin, "execute if entity @e[tag=mine]", "commands.execute.conditional.pass")

        # What the server exports itself is a World of vanilla.
        self.go(admin, "survival")
        self.command(admin, 'setblock 1 -60 1 barrel{Items:[{Slot:1b,id:"minecraft:gold_ingot",count:3}]}', "commands.setblock.success")
        self.command(admin, 'summon sheep 2 -60 2 {Tags:["vanilla"],NoAI:1b,Color:14b}', "commands.summon.success")
        self.console("save-all", "Saved the game")
        exported = self.root / "worlds/survival/tenants/standalone/world"
        (self.root / "imports").mkdir(exist_ok=True)
        shutil.copytree(exported, self.root / "imports/old")
        level = {"Data": {"SpawnX": ("i", 4), "SpawnY": ("i", -60), "SpawnZ": ("i", 5), "DayTime": ("l", 18000),
                          "GameRules": {"doDaylightCycle": "false", "keepInventory": "false"},
                          "WorldGenSettings": {"seed": ("l", 1234567890123), "dimensions": {"minecraft:overworld": {"generator": {
                              "type": "minecraft:flat", "settings": {"layers": [
                                  {"block": "minecraft:bedrock", "height": ("i", 1)}, {"block": "minecraft:dirt", "height": ("i", 2)},
                                  {"block": "minecraft:grass_block", "height": ("i", 1)}]}}}}}}}
        (self.root / "imports/old/level.dat").write_bytes(gzip.compress(nbt(level, "")))
        said = self.console("world import museum old", "overworld: ")
        self.assertIn("museum is ready", said)
        config = self.config("museum")
        self.assertEqual((config["type"], config["seed"], config["gamerules"]), ("flat", 1234567890123, {"doDaylightCycle": False}))
        self.go(admin, "museum")
        self.assertEqual(admin.pos, (4.5, -60.0, 5.5))
        self.block(admin, 1, -60, 1, "barrel")
        self.block(admin, 40, -61, 40, "grass_block")
        self.command(admin, "data get block 1 -60 1 Items", "gold_ingot")
        self.command(admin, "data get entity @e[tag=vanilla,limit=1] Color", "14b")
        self.command(admin, "time query daytime", "18000")
        self.console("world import again nowhere", "There is no nowhere")

    def test_an_imported_dragon_belongs_to_its_fight(self):
        admin = self.begin()
        dragon = "@e[type=ender_dragon]"
        self.command(admin, "execute in the_end run tp @s 0.5 90 0.5", "commands.teleport.success")
        self.command(admin, "gamemode creative", "commands.gamemode.success")
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and not any("conditional.pass" in m for m in admin.chat_log):
            admin.clear_capture()
            admin.send_command(f"execute if entity {dragon}")
            admin.drain(0.5)
        admin.clear_capture()
        admin.send_command(f"data get entity {dragon[:-1]},limit=1] UUID")
        self.wait(admin, lambda c: any("[I;" in m for m in c.chat_log), "Its UUID")
        uuid = [int(n) for n in re.search(r"\[I; ?([-0-9, ]+)\]", "".join(admin.chat_log))[1].split(",")]
        # Only chunks with a change are exported.
        self.command(admin, "execute in overworld run setblock 1 -60 1 stone", "commands.setblock.success")
        self.command(admin, "tick freeze", "commands.tick.status.frozen")
        self.command(admin, f"execute at {dragon} run setblock ~ ~ ~ stone", "commands.setblock.success")
        self.console("save-all", "Saved the game")
        self.command(admin, "tick unfreeze", "commands.tick.status.running")
        exported = self.root / "worlds/survival/tenants/standalone"
        imports = self.root / "imports"
        imports.mkdir(exist_ok=True)
        shutil.copytree(exported / "world", imports / "old")
        shutil.copytree(exported / "world_the_end", imports / "old_the_end")
        # As Paper writes it while the dragon lives
        fight = {"NeedsStateScanning": ("b", 0), "DragonKilled": ("b", 0), "PreviouslyKilled": ("b", 0),
                 "Dragon": ("ints", uuid), "Gateways": ("ints", list(range(20)))}
        level = {"Data": {"WorldGenSettings": {"seed": ("l", 1)}}}
        (imports / "old/level.dat").write_bytes(gzip.compress(nbt(level, "")))
        (imports / "old_the_end/level.dat").write_bytes(gzip.compress(nbt({"Data": {"DragonFight": fight}}, "")))
        self.make("world import museum old", "museum")
        self.command(admin, "execute in atomicmc:museum/the_end run tp @s 0.5 90 0.5", "commands.teleport.success")
        self.wait(admin, lambda c: c.dimension == "atomicmc:museum/the_end" and len(c.chunks) >= 9, "In its End")
        near = f"{dragon[:-1]},distance=..500]"
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            admin.clear_capture()
            admin.send_command(f"kill {near}")
            admin.drain(0.5)
            if any("commands.kill.success" in m for m in admin.chat_log):
                break
        self.assertTrue(any("commands.kill.success.single" in m for m in admin.chat_log), admin.chat_log)
        # It takes ten seconds to die. Then the way out opens, and the egg is there.
        admin.drain(12)
        self.command(admin, "fill -3 40 -3 3 90 3 air replace dragon_egg", "commands.fill.success")
        self.command(admin, "fill -3 40 -3 3 90 3 air replace end_portal", "commands.fill.success")

    def test_a_map_does_not_bring_old_data_back(self):
        admin = self.begin()
        command = "repeating_command_block{auto:1b,TrackOutput:0b,Command:'%s'}"
        for at, block in ((1, command % "execute if block ~ ~ ~ stone"), (2, 'chest{Items:[{Slot:0b,id:"minecraft:apple",count:1}]}'), (3, "oak_sign{front_text:{messages:['old','','','']}}"),
                          (4, 'barrel{Items:[{Slot:0b,id:"minecraft:apple",count:1}]}'), (5, 'chest{Items:[{Slot:0b,id:"minecraft:apple",count:1}]}'),
                          (6, 'barrel{Items:[{Slot:0b,id:"minecraft:apple",count:5}]}')):
            self.command(admin, f"setblock {at} -60 1 {block}", "commands.setblock.success")
        self.console("save-all", "Saved the game")
        (self.root / "imports").mkdir(exist_ok=True)
        shutil.copytree(self.root / "worlds/survival/tenants/standalone/world", self.root / "imports/old")
        (self.root / "imports/old/level.dat").write_bytes(gzip.compress(nbt({"Data": {"WorldGenSettings": {"seed": ("l", 1)}}}, "")))
        self.make("world import museum old", "museum")
        self.command(admin, "gamemode spectator", "commands.gamemode.success")
        # Chunks can be changed before anybody but spectators has seen them.
        there = "execute in atomicmc:museum run "
        self.command(admin, there + "forceload add 0 0", "commands.forceload.added.single")
        for what in ("setblock 1 -60 1 " + command % "execute if block ~ ~ ~ dirt", 'setblock 2 -60 1 chest{Items:[{Slot:0b,id:"minecraft:emerald",count:1}]}',
                     "setblock 3 -60 1 oak_sign{front_text:{messages:['new','','','']}}", "setblock 5 -60 1 air"):
            self.command(admin, there + what, "commands.setblock.success")
        self.command(admin, there + "item replace block 4 -60 1 container.1 with emerald", "commands.item.block.set.success")
        self.command(admin, there + "setblock 6 -60 1 barrel[facing=up]", "commands.setblock.success")

        def shows():
            self.command(admin, there + "data get block 1 -60 1 Command", "~ dirt")
            self.command(admin, there + "data get block 2 -60 1 Items", "minecraft:emerald")
            self.command(admin, there + "data get block 3 -60 1 front_text", "new")
            self.command(admin, there + "data get block 4 -60 1 Items", "minecraft:apple")
            self.command(admin, there + "data get block 4 -60 1 Items", "minecraft:emerald")
            self.command(admin, there + "execute if block 5 -60 1 air", "commands.execute.conditional.pass")
            # Another state of the same block keeps its data.
            self.command(admin, there + "data get block 6 -60 1 Items", "count: 5")

        shows()
        self.stop()
        self.start()
        admin = self.connect()
        shows()
        self.command(admin, "gamemode survival", "commands.gamemode.success")
        self.go(admin, "museum")
        self.command(admin, "tp @s 3 -60 3", "commands.teleport.success")
        admin.drain(1)
        shows()

    def test_the_spawn_of_the_instance(self):
        admin = self.begin(gameplay='motd = "Hi" # there\n')
        self.make("world create lobby empty", "lobby")
        newcomer = self.connect("First")
        self.assertEqual(newcomer.dimension, "minecraft:overworld")
        self.go(admin, "lobby")
        admin.send_move(1.5, 64.0, -1.25, 90.0, 10.0)
        admin.drain(0.4)
        self.command(admin, "setspawn", "The spawn is at 1.5 64 -1.25 in lobby now")
        path = self.root / "server.toml"
        deadline = time.monotonic() + 5
        while "spawn = {" not in path.read_text(encoding="utf-8") and time.monotonic() < deadline:
            time.sleep(0.05)
        text = path.read_text(encoding="utf-8")
        self.assertIn('motd = "Hi" # there', text)
        self.assertEqual(tomllib.loads(text)["gameplay"]["spawn"], {"world": "lobby", "x": 1.5, "y": 64.0, "z": -1.25, "yaw": 90.0, "pitch": 10.0})
        second = self.connect("Second")
        self.assertEqual((second.dimension, second.pos, second.yaw), ("atomicmc:lobby", (1.5, 64.0, -1.25), 90.0))
        # Who was here before stays where they were.
        self.leave(newcomer)
        newcomer = self.connect("First")
        self.assertEqual(newcomer.dimension, "minecraft:overworld")
        # Without a bed, the dead come back there.
        self.command(admin, "kill First", "commands.kill.success")
        self.wait(newcomer, lambda c: c.health <= 0, "Dead")
        newcomer.send_client_command(0)
        self.wait(newcomer, lambda c: c.health > 0 and c.dimension == "atomicmc:lobby", "Back at the spawn")
        self.leave(newcomer)

        path.write_text(path.read_text(encoding="utf-8").replace("[gameplay]", "[gameplay]\nalways_spawn_on_join = true"), encoding="utf-8")
        self.console("network reload", "always_spawn_on_join off → on")
        self.console("world tp survival Second", "Second is in survival now")
        self.wait(second, lambda c: c.dimension == "minecraft:overworld", "In survival")
        self.leave(second)
        second = self.connect("Second")
        self.assertEqual((second.dimension, second.pos), ("atomicmc:lobby", (1.5, 64.0, -1.25)))
        self.stop()
        self.start()
        admin = self.connect()
        self.assertEqual(admin.dimension, "atomicmc:lobby")
        self.command(admin, "unsetspawn", "The Instance has no spawn any more")
        self.command(admin, "unsetspawn", "There is no spawn to take away")
        third = self.connect("Third")
        self.assertEqual(third.dimension, "minecraft:overworld")
        self.command(third, "setspawn", "command.unknown.command")
        self.command(third, "world tp lobby", "command.unknown.command")
        self.console("perm user allow Third atomicmc.worlds.tp.lobby", "Third")
        self.go(third, "lobby")
        self.command(third, "world tp survival", "There is no World survival")
        self.command(third, "world create mine", "Expected list|info|tp")
        self.leave(*self.clients)
        self.wait_until_asleep()
        self.assertNotIn("spawn", tomllib.loads(path.read_text(encoding="utf-8"))["gameplay"])
        path.write_text(path.read_text(encoding="utf-8").replace("[gameplay]", '[gameplay]\nspawn = { world = "lobby", x = 1, y = 2 }'), encoding="utf-8")
        self.console("network reload", "Nothing changed")

    def test_going_to_the_spawn_of_a_world(self):
        admin = self.begin(gameplay='gamemode = "creative"\n')
        self.console("world spawn", "Only somebody in the game can do this")

        def goes(client, world, x, y, z):
            self.command(client, "world spawn", f"You are at the spawn of {world} now")
            client.drain(0.3)
            for there, wanted in zip(client.pos, (x, y, z)):
                self.assertAlmostEqual(there, wanted, places=3)

        def spawn_at(x, y, z):
            self.command(admin, f"tp @s {x} {y} {z}", "commands.teleport.success")
            admin.drain(0.3)
            self.command(admin, "world setspawn", "comes in at")

        # In the first World, on the ground, in the air, inside blocks and above lava
        self.command(admin, "setworldspawn 5 -60 5", "commands.setworldspawn.success")
        goes(admin, "survival", 5.5, -60, 5.5)
        self.command(admin, "setworldspawn 5 20 5", "commands.setworldspawn.success")
        goes(admin, "survival", 5.5, -60, 5.5)
        self.command(admin, "fill 4 -60 4 6 -56 6 stone", "commands.fill.success")
        self.command(admin, "setworldspawn 5 -59 5", "commands.setworldspawn.success")
        goes(admin, "survival", 5.5, -55, 5.5)
        self.command(admin, "setblock 5 -56 5 lava", "commands.setblock.success")
        self.command(admin, "setworldspawn 5 0 5", "commands.setworldspawn.success")
        self.command(admin, "world spawn", "You are at the spawn of survival now")
        admin.drain(0.3)
        self.assertEqual(admin.pos[1], -55)
        self.assertNotEqual((admin.pos[0], admin.pos[2]), (5.5, 5.5))
        # From the Nether of a World to where players come into it
        self.make("world create sky empty", "sky")
        self.go(admin, "sky")
        spawn_at(1.5, 64, 1.5)
        self.command(admin, "execute in atomicmc:sky/the_nether run tp @s 100 100 100", "commands.teleport.success")
        self.wait(admin, lambda c: c.dimension == "atomicmc:sky/the_nether", "In the Nether of sky")
        self.command(admin, "world spawn", "You are at the spawn of sky now")
        self.wait(admin, lambda c: c.dimension == "atomicmc:sky", "Back in sky")
        goes(admin, "sky", 1.5, 64, 1.5)
        # Nothing below it, but ground nearby, and then none at all
        spawn_at(5.5, 80, 0.5)
        goes(admin, "sky", 2.5, 64, 0.5)
        spawn_at(100.5, 80, 0.5)
        goes(admin, "sky", 100.5, 80, 0.5)
        # It takes the permission for this World.
        guest = self.connect("Guest")
        self.command(guest, "world spawn", "command.unknown.command")
        self.console("perm user allow Guest atomicmc.worlds.tp.sky", "Guest")
        self.command(guest, "world spawn", "You need atomicmc.worlds.tp.survival")
        self.console("perm user allow Guest atomicmc.worlds.tp.survival", "Guest")
        self.command(guest, "world spawn", "You are at the spawn of survival now")

    def test_spawn_and_border_guard_their_own_world(self):
        admin = self.begin(gameplay='gamemode = "creative"\nspawn_protection = 4\n')
        self.make("world create farms flat", "farms")
        self.command(admin, "setworldspawn 0 -60 0", "commands.setworldspawn.success")
        self.command(admin, "worldborder center 0 0", "commands.worldborder.center.success")
        self.command(admin, "worldborder set 24", "commands.worldborder.set")
        self.console("perm user allow Guest atomicmc.worlds.tp.farms", "Guest")
        self.console("perm user allow Guest atomicmc.worlds.tp.survival", "Guest")
        guest = self.connect("Guest")

        def digs(world, x):
            place = "minecraft:overworld" if world == "survival" else f"atomicmc:{world}"
            self.command(admin, f"execute in {place} run tp Guest {x + 0.5} -60 1.5", "commands.teleport.success")
            self.wait(guest, lambda c: c.dimension == place and (x // 16, 0) in c.chunks, f"In {world}")
            guest.drain(0.3)
            guest.send_move(x + 0.5, -60.0, 1.5, 0.0, 0.0, True)
            guest.send_dig(x, -61, 0, 0)
            guest.drain(0.3)
            admin.clear_capture()
            admin.send_command(f"execute in {place} if block {x} -61 0 air")
            self.wait(admin, lambda c: any("execute.conditional" in m for m in c.chat_log), "Looked at the block")
            return any("conditional.pass" in m for m in admin.chat_log)

        # At the spawn, beside it, and behind the border
        self.assertEqual([digs("survival", x) for x in (2, 8, 13)], [False, True, False])
        self.assertEqual([digs("farms", x) for x in (2, 8, 13)], [True, True, True])

    def test_chat_and_tab(self):
        admin = self.begin()
        friend = self.connect("Friend")
        friend.send_chat("hello &cyou")
        self.wait(admin, lambda c: "Friend: hello &cyou" in c.chat_log, "The format there is without a setting")
        self.assertIsNone(admin.tab)
        self.console("rank create vip", "vip")
        self.console('rank prefix set vip "&6[VIP] "', "vip")
        self.console("rank grant Friend vip", "vip")
        path = self.root / "server.toml"
        text = path.read_text(encoding="utf-8")
        path.write_text(text + '''
chat_format = "&7{WORLD} &r{PREFIX}{NAME}{SUFFIX} &8> &f{MESSAGE}"
tab_format_top = """
&b&lMy Server
{ONLINE} of {MAX_PLAYERS} are here
"""
tab_format_bottom = "You are {NAME} ({RANK}) in {WORLD}"
''', encoding="utf-8")
        self.console("network reload", "chat_format")
        self.wait(friend, lambda c: c.tab == ("My Server\n2 of 20 are here", "You are Friend (vip) in survival"), "Tab")
        friend.send_chat("{NAME} &a")
        self.wait(admin, lambda c: "survival [VIP] Friend > {NAME} &a" in c.chat_log, "Chat")
        self.make("world create lobby empty", "lobby")
        self.console("world tp lobby Friend", "Friend is in lobby now")
        self.wait(friend, lambda c: c.tab and c.tab[1].endswith("in lobby"), "Tab follows")
        self.leave(admin)
        self.wait(friend, lambda c: c.tab[0].endswith("1 of 20 are here"), "Tab counts")

        path.write_text(path.read_text(encoding="utf-8").replace("{MESSAGE}", "{MESAGE}"), encoding="utf-8")
        said = self.console("network reload", "Nothing changed")
        self.assertIn("server.toml: chat_format needs {MESSAGE}", said)
        path.write_text(text + 'chat_format = "<{PREFIX}{NAME}{SUFFIX}> {MESSAGE}"\n', encoding="utf-8")
        self.console("network reload", "chat_format")
        self.wait(friend, lambda c: c.tab == ("", ""), "Tab is empty again")
        friend.send_chat("vanilla")
        self.wait(friend, lambda c: any(m.startswith("[") and "vanilla" in m for m in c.chat_log), "A real chat message")

    def test_portals_stay_in_their_world(self):
        admin = self.begin(gameplay='gamemode = "creative"\n')
        self.make("world create farms empty", "farms")
        self.go(admin, "farms")
        for line in ("fill 10 63 10 13 67 10 obsidian", "fill 11 64 10 12 66 10 nether_portal[axis=x]"):
            self.command(admin, line, "commands.fill.success")
        admin.send_command("tp @s 12 64 10.5")
        self.wait(admin, lambda c: c.dimension == "atomicmc:farms/the_nether", "Through the portal")
        self.wait(admin, lambda c: len(c.chunks) >= 9, "Terrain of its Nether")
        self.command(admin, "world list", "farms: empty, 1 player")
        self.go(admin, "farms")
        self.command(admin, "world set farms allow_nether false", "allow_nether is false in farms now")
        admin.send_command("tp @s 12 64 10.5")
        admin.drain(1.5)
        self.assertEqual(admin.dimension, "atomicmc:farms")
        self.command(admin, "tp @s 0.5 64 0.5", "commands.teleport.success")
        # As in vanilla, whoever just left a portal has to stay out of the next one for a moment.
        admin.drain(1)
        admin.send_command("setblock 0 64 0 end_portal")
        self.wait(admin, lambda c: c.dimension == "atomicmc:farms/the_end", "Into its End")
        self.command(admin, "execute in minecraft:the_end run forceload query", "(minecraft:the_end)")
        self.go(admin, "survival")

    def test_an_instance_without_terrain(self):
        (self.root / "server.toml").write_text('[gameplay]\nlevel_type = "empty"\n', encoding="utf-8")
        self.start()
        for name in ("One", "Two", "Three"):
            player = self.connect(name)
            player.drain(0.5)
            self.assertEqual(player.pos[1], 64.0)
            self.assertLessEqual(max(abs(player.pos[0] - 0.5), abs(player.pos[2] - 0.5)), 2.0)
        self.block(player, 0, 63, 0, "stone")
        self.block(player, 5, 63, 5, "air")

    def test_worlds_come_and_go_while_players_hop(self):
        """Nobody gets stuck, and nobody loses anything."""
        admin = self.begin()
        names = [f"Hopper{i}" for i in range(4)]
        hoppers = [self.connect(name) for name in names]
        self.console("perm rank allow default atomicmc.worlds.tp.*", "default")
        for i, name in enumerate(names):
            self.command(admin, f"give {name} diamond {i + 1}", "commands.give.success")
        self.make("world create stay flat", "stay")
        done, problems = threading.Event(), []

        def hop(client, places):
            try:
                while not done.is_set():
                    client.send_command(f"world tp {next(places)}")
                    client.drain(0.1)
            except Exception as error:  # Reported by the test itself.
                problems.append(f"{client.username}: {error!r}")

        places = ["survival", "stay", "comes", "copy"]
        threads = [threading.Thread(target=hop, args=(c, itertools.cycle(places[i:] + places[:i]))) for i, c in enumerate(hoppers)]
        for thread in threads:
            thread.start()
        try:
            for _ in range(8):
                self.make("world create comes empty", "comes")
                self.make("world clone stay copy", "copy")
                time.sleep(0.2)
                self.console("world reset comes", "comes is as new")
                self.console("world unload copy", "copy is closed")
                self.console("world load copy", "copy is open")
                self.console("network reload", "Nothing has changed in the files")
                self.console("world delete comes", "comes is gone")
                self.console("world delete copy", "copy is gone")
        finally:
            done.set()
            for thread in threads:
                thread.join(20)
        self.assertFalse(problems)
        self.assertFalse(any(thread.is_alive() for thread in threads))
        self.assertEqual(sorted(p.name for p in (self.root / "worlds").iterdir()), ["stay", "survival"])
        for i, client in enumerate(hoppers):
            client.drain(0.5)
            self.assertFalse(client._closed)
            self.assertIn(client.dimension, ("minecraft:overworld", "atomicmc:stay"))
            self.wait(client, lambda c: any(s and s["count"] == i + 1 for s in c.player_inventory), "Diamonds are still there")
        log = (self.root / "test-console.log").read_text(encoding="utf-8")
        self.assertNotIn("ERROR", log)
        self.assertNotIn("panicked", log)

    def test_every_instance_has_its_own(self):
        self.install_network(survival="", lobby="")
        self.start()
        self.console("world create farms flat", "Say which Instance")
        self.console("world create farms flat --instance nowhere/main", "There is no Instance nowhere/main")
        self.make("world create farms flat 1 --instance survival/main", "farms")
        self.make("world create farms empty 2 --instance lobby/main", "farms")
        self.assertTrue((self.root / "services/lobby/instances/main/worlds/farms/world.toml").is_file())
        self.console("world set farms pvp false --instance lobby/main", "pvp is false in farms now")
        self.wait_until_asleep()
        self.console(f"op {ADMIN}", ADMIN)
        admin = self.connect()
        self.go(admin, "farms")
        self.block(admin, 0, -61, 0, "grass_block")
        admin.send_command("setblock 1 -60 1 gold_block")
        self.block(admin, 1, -60, 1, "gold_block")
        self.switch(admin, "instance lobby", "lobby/main")
        self.assertEqual(admin.dimension, "minecraft:overworld")
        self.go(admin, "farms")
        self.block(admin, 0, 63, 0, "stone")
        # Everybody finds what they left, also when the Instance moves.
        self.move(self.root / "services/survival", self.root / "services/smp")
        network = self.root / "network.toml"
        network.write_text(network.read_text(encoding="utf-8").replace('"survival"', '"smp"'), encoding="utf-8")
        self.console("network reload", "survival/main is smp/main now")
        self.switch(admin, "instance smp", "smp/main")
        self.wait(admin, lambda c: c.dimension == "atomicmc:farms", "Still in farms")
        self.block(admin, 1, -60, 1, "gold_block")
        # Its folder is taken away while somebody builds in one of its Worlds.
        admin.send_command("setblock 2 -60 1 iron_block")
        self.block(admin, 2, -60, 1, "iron_block")
        self.move(self.root / "services/smp", self.root / "away")
        network.write_text(network.read_text(encoding="utf-8").replace('"smp"', '"lobby"'), encoding="utf-8")
        self.console("network reload", "Removed Instance smp/main")
        self.wait(admin, lambda c: any("Joined Instance lobby/main" in m for m in c.chat_log), "Sent to the lobby")
        self.assertFalse((self.root / "services/smp").exists())
        time.sleep(1)
        self.move(self.root / "away", self.root / "services/smp")
        self.console("network reload", "New Instance smp/main")
        self.switch(admin, "instance smp", "smp/main")
        self.wait(admin, lambda c: c.dimension == "atomicmc:farms", "Still in farms")
        self.block(admin, 1, -60, 1, "gold_block")
        self.block(admin, 2, -60, 1, "iron_block")


if __name__ == "__main__":
    unittest.main(verbosity=2)
