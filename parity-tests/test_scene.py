"""NPCs and holograms. Does not read or write Paper goldens."""

import http.server
import json
import math
import os
import re
import struct
import threading
import time
import tomllib
import unittest
import zlib

import test_layout as layout
import test_worlds as worlds
from harness import mc_protocol as mc

ADMIN = layout.ADMIN


class Client(worlds.Client):
    """Reads every entity as strictly as Minecraft does, and remembers what it looks like."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.profiles, self.taken_back, self.teams, self.member_of = {}, [], {}, {}
        self.seen, self.packets, self.titles, self.bundles = {}, 0, [], 0
        self.looks, self.known, self.born, self.respawns = {}, set(), 0, 0
        self.level = "minecraft:overworld"

    def _handle_play_packet(self, packet, payload):
        if not self.configuring:
            self.read(packet, mc.PacketReader(payload))
        super()._handle_play_packet(packet, payload)

    def read(self, packet, r):
        if packet == 0x00:  # Bundle Delimiter
            self.bundles += 1
        elif packet == 0x3F:  # Player Info Update
            mask = r.read_u8()
            if mask == 1:
                for _ in range(r.read_varint()):
                    uuid, name = r.read_uuid(), r.read_str()
                    own = {}
                    for _ in range(r.read_varint()):
                        key, value = r.read_str(), r.read_str()
                        own[key] = (value, r.read_str() if r.read_bool() else None)
                    self.profiles[uuid] = (name, own)
                assert not r.remaining()
            elif mask == 0xFF:  # Real players
                for _ in range(r.read_varint()):
                    uuid, name = r.read_uuid(), r.read_str()
                    assert uuid not in self.known, "Minecraft keeps the profile it has"
                    self.known.add(uuid)
                    own = {}
                    for _ in range(r.read_varint()):
                        key, value = r.read_str(), r.read_str()
                        own[key] = (value, r.read_str() if r.read_bool() else None)
                    self.looks[name] = own.get("textures")
                    assert not r.read_bool()
                    r.read_varint(), r.read_bool(), r.read_varint()
                    if r.read_bool():
                        r.read_nbt()
                    r.read_varint(), r.read_bool()
                assert not r.remaining()
        elif packet == 0x3E:  # Player Info Remove
            gone = [r.read_uuid() for _ in range(r.read_varint())]
            self.taken_back += gone
            self.known.difference_update(gone)
        elif packet == 0x66:  # Set Player Team
            name, method = r.read_str(), r.read_u8()
            if name.startswith("atomicmc."):
                if method == 0:
                    assert name not in self.teams, "A team made twice"
                    r.read_nbt()
                    flags, nametag, collision, color = r.read_u8(), r.read_varint(), r.read_varint(), r.read_varint()
                    r.read_nbt(), r.read_nbt()
                    self.teams[name] = (nametag, collision, color)
                assert name in self.teams, "Nobody can join a team that is not there"
                for _ in range(r.read_varint()):
                    self.member_of[r.read_str()] = name
                assert not r.remaining()
        elif packet == mc.CB_ADD_ENTITY:
            eid, uuid, kind = r.read_varint(), r.read_uuid(), r.read_varint()
            kind = mc.get_catalog().entity_name(kind)
            assert kind != "player" or uuid in self.profiles or not self.is_ours(uuid), "Minecraft makes no player without a profile"
            self.born += kind == "player" and uuid not in self.profiles
            at = [r.read_f64() for _ in range(3)]
            pitch, yaw, head = r.read_i8(), r.read_i8(), r.read_i8()
            self.seen[eid] = {"kind": kind, "uuid": uuid, "at": at, "yaw": yaw, "pitch": pitch, "head": head, "data": {}, "riders": [], "gear": {}, "scale": 1.0}
        elif packet == mc.CB_REMOVE_ENTITIES:
            for _ in range(r.read_varint()):
                self.seen.pop(r.read_varint(), None)
        elif packet == mc.CB_SET_ENTITY_DATA:
            eid = r.read_varint()
            if eid in self.seen:
                self.packets += 1
                self.seen[eid]["data"].update(self.read_data(r))
        elif packet == 0x31:  # Move Entity Rot
            eid = r.read_varint()
            if eid in self.seen:
                self.seen[eid].update(yaw=r.read_i8(), pitch=r.read_i8())
        elif packet == 0x4C:  # Rotate Head
            eid = r.read_varint()
            if eid in self.seen:
                self.seen[eid]["head"] = r.read_i8()
        elif packet == mc.CB_SET_PASSENGERS:
            eid = r.read_varint()
            if eid in self.seen:
                self.seen[eid]["riders"] = [r.read_varint() for _ in range(r.read_varint())]
        elif packet in (0x6B, 0x69):  # Set Title Text, Set Subtitle Text
            self.titles.append(mc.nbt_text_to_plain(r.read_nbt()))
        elif packet == mc.CB_RESPAWN:
            self.respawns += 1
            r.read_varint()
            level, self.level = self.level, r.read_str()
            if level != self.level:  # Minecraft keeps the others in the same dimension.
                self.seen.clear()

    def is_ours(self, uuid):
        return uuid in self.profiles

    @staticmethod
    def read_data(r):
        out = {}
        readers = {
            0: r.read_i8, 1: r.read_varint, 3: r.read_f32, 4: r.read_str, 5: r.read_nbt, 6: lambda: r.read_nbt() if r.read_bool() else None,
            7: lambda: mc.read_slot(r), 8: r.read_bool, 9: lambda: [r.read_f32() for _ in range(3)], 14: r.read_varint, 15: r.read_varint,
            21: r.read_varint, 33: lambda: [r.read_f32() for _ in range(3)], 34: lambda: [r.read_f32() for _ in range(4)],
            18: lambda: [r.read_varint() for _ in range(3)],
        }
        while (index := r.read_u8()) != 0xFF:
            kind = r.read_varint()
            if kind not in readers:
                return out  # Of mobs; nothing here looks at it.
            out[index] = readers[kind]()
            if kind == 7 and out[index] and out[index]["item"] == "minecraft:player_head":
                return out  # `read_slot` does not know profiles.
        assert not r.remaining(), "Something is left"
        return out

    def all(self, kind):
        return [e for e in self.seen.values() if e["kind"] == kind]

    def texts(self):
        """Every text display, from top to bottom."""
        shown = [e for e in self.all("text_display") if 23 in e["data"]]
        shown.sort(key=lambda e: -(e["at"][1] + e["data"][11][1]))
        return [mc.nbt_text_to_plain(e["data"][23]) for e in shown]

    def id_of(self, kind):
        return next(eid for eid, e in self.seen.items() if e["kind"] == kind)


class SceneTest(worlds.WorldsTest):
    def begin(self, *args, **kwargs):
        layout.Client = Client
        self.addCleanup(setattr, layout, "Client", worlds.Client)
        return super().begin(*args, **kwargs)

    def see(self, client, predicate, what):
        self.assertTrue(client.drain_until(predicate, timeout=6), f"{what}: {client.texts()} {[e['kind'] for e in client.seen.values()]} {client.chat_log[-5:]}")

    def file(self, name, world="survival"):
        return tomllib.loads((self.root / f"worlds/{world}/{name}.toml").read_text(encoding="utf-8"))

    def walk(self, client, x, y, z):
        client.send_command(f"tp @s {x} {y} {z}")
        self.wait(client, lambda c: abs(c.x - x) < 0.01 and abs(c.z - z) < 0.01, "Teleported")

    def test_an_npc_stands_there(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, 'npc create "&6Old &lGuide"', "The NPC old_guide is there")
        self.see(admin, lambda c: c.all("player") and c.texts(), "The NPC")
        npc, name = admin.all("player")[0], admin.all("text_display")[0]
        profile, own = admin.profiles[npc["uuid"]]
        admin.drain(0.2)
        self.assertEqual(admin.bundles % 2, 0)
        self.assertEqual((npc["at"], own, npc["data"][17]), ([0.5, -60, 0.5], {}, 127))
        # No name of Minecraft, and nobody is pushed.
        self.assertEqual(admin.teams[admin.member_of[profile]][:2], (1, 1))
        # Its own name is centered above the head: a player is 1.8 high.
        self.assertEqual(admin.texts(), ["Old Guide"])
        self.assertEqual((name["at"][0], name["at"][2]), (0.5, 0.5))
        self.assertAlmostEqual(name["at"][1] + name["data"][11][1], -60 + 1.8 + 0.25)
        self.assertEqual((name["data"][15], name["data"][25], name["data"][27]), (3, 0, 1))
        # Lines go upwards, and are one entity as long as nothing in them changes.
        self.command(admin, 'npc line add "&7Click me"', "Line 2 is there")
        self.see(admin, lambda c: c.texts() == ["Old Guide\nClick me"], "Two lines")
        lower = admin.all("text_display")[0]
        self.assertAlmostEqual(lower["at"][1] + lower["data"][11][1], -60 + 1.8 + 0.25)
        self.assertEqual(len(admin.all("player")), 1)
        saved = self.file("npcs")["old_guide"]
        self.assertEqual((saved["name"], saved["at"]["y"], saved["type"]), (["&6Old &lGuide", "&7Click me"], -60.0, "player"))
        # The client forgets the profile once it has made the player.
        self.see(admin, lambda c: npc["uuid"] in c.taken_back, "The profile is taken back")
        # Farther away than 48 blocks there is nothing.
        self.walk(admin, 60.5, -60, 0.5)
        self.see(admin, lambda c: not c.seen, "Nothing is left")
        self.walk(admin, 10.5, -60, 0.5)
        self.see(admin, lambda c: c.all("player") and c.texts(), "It is back")
        # The game does not know it.
        self.command(admin, "execute if entity @e[type=!player]", "commands.execute.conditional.fail")
        self.stop()
        self.start()
        admin = self.connect()
        self.see(admin, lambda c: c.all("player") and c.texts() == ["Old Guide\nClick me"], "After a restart")
        self.console("npc remove old_guide", "The NPC old_guide is gone")
        self.see(admin, lambda c: not c.seen, "Gone")
        self.assertEqual(self.file("npcs"), {})

    def test_heads_follow_who_is_closest(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create guide", "is there")
        self.walk(admin, 5.5, -60, 0.5)
        looks = lambda c: (c.all("player") or [{"head": None}])[0]["head"]
        # Players towards +x are at -90 degrees.
        self.see(admin, lambda c: looks(c) == -64, "It looks at the admin")
        other = self.connect("Bob")
        self.wait(other, lambda c: len(c.chunks) > 8, "Bob is here")
        admin.send_command("tp Bob 0.5 -60 3.5")
        name = lambda c: [e for e in c.seen.values() if e["kind"] == "player" and e["uuid"] in c.profiles]
        self.see(admin, lambda c: name(c) and name(c)[0]["head"] in (0, -1), "It looks at Bob, who is closer")
        other.drain(0.3)
        self.assertIn(name(other)[0]["head"], (0, -1))
        # Behind it: the neck turns 60 degrees, the body the rest.
        admin.send_command("tp Bob 0.5 -60 -1.5")
        self.see(admin, lambda c: abs(name(c)[0]["head"]) >= 127, "It looks behind")
        turned = abs((name(admin)[0]["head"] - name(admin)[0]["yaw"] + 128) % 256 - 128) * 360 / 256
        self.assertAlmostEqual(turned, 60, delta=3)
        # Nobody is near any more.
        admin.send_command("tp Bob 30.5 -60 0.5")
        self.walk(admin, 20.5, -60, 0.5)
        begun = name(admin)[0]
        self.see(admin, lambda c: name(c)[0]["head"] == name(c)[0]["yaw"], "It looks where it did")
        self.command(admin, "npc look off", "look is off now")
        self.walk(admin, 5.5, -60, 0.5)
        admin.drain(0.5)
        self.assertNotEqual(name(admin)[0]["head"], -64)
        self.assertEqual(self.file("npcs")["guide"]["look"], False)
        # Everybody sees it look at them.
        self.command(admin, "npc look 20", "look is 20 now")
        self.command(admin, "npc set look_at each", "each now")
        admin.send_command("tp Bob 0.5 -60 5.5")
        self.see(admin, lambda c: name(c) and name(c)[0]["head"] == -64, "At the admin")
        self.see(other, lambda c: name(c) and name(c)[0]["head"] in (0, -1), "And at Bob")
        self.assertIsNotNone(begun)

    def test_clicks_do_things(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create shop villager", "is there")
        self.command(admin, "npc action add right message &aHi {NAME}, {ONLINE} here", "Action 1")
        self.command(admin, "npc action add right console give {NAME} emerald 2", "Action 2")
        self.command(admin, "npc action add left command time set 6000", "Action 3")
        self.command(admin, "npc action add shift_right title &6Hello|below", "Action 4")
        self.command(admin, "npc action add right message late", "Action 5")
        self.command(admin, "npc action delay 5 10", "after 10 ticks")
        self.command(admin, "npc action add right sound nope", "There is no sound nope")
        self.see(admin, lambda c: c.all("villager"), "The shop")
        admin.drain(0.4)
        eid = admin.id_of("villager")
        admin.clear_capture()
        # What Minecraft sends for one click with the right button
        for action, hand in [(2, 0), (0, 0), (2, 1), (0, 1)]:
            admin.send_interact(eid, action, hand)
        self.wait(admin, lambda c: f"Hi {ADMIN}, 1 here" in c.chat_log and "late" in c.chat_log and c.has_item("emerald"), "One click")
        self.assertEqual(admin.chat_log.count(f"Hi {ADMIN}, 1 here"), 1)
        self.assertEqual([s["count"] for s in admin.player_inventory if s and s["item"] == "minecraft:emerald"], [2])
        time.sleep(0.15)
        admin.send_interact(eid, 1)
        self.wait(admin, lambda c: any("commands.time.set" in m for m in c.chat_log), "The left button")
        time.sleep(0.15)
        admin.send_interact(eid, 0, sneaking=True)
        self.wait(admin, lambda c: "Hello" in c.titles and "below" in c.titles, "While sneaking")

        # Somebody without rights runs commands with their own.
        bob = self.connect("Bob")
        admin.send_command("tp Bob 2.5 -60 0.5")
        self.see(bob, lambda c: c.all("villager"), "Bob sees the shop")
        bob.drain(0.3)
        bob.clear_capture()
        bob.send_interact(eid, 1)
        bob.drain(0.4)
        self.assertFalse(any("commands.time.set" in m for m in bob.chat_log), bob.chat_log)
        self.command(admin, "npc action clear", "Nothing happens")
        self.command(admin, "npc action add any permission shop.use", "Action 1")
        self.command(admin, "npc action add any message welcome", "Action 2")
        self.command(admin, "npc set cooldown 60", "cooldown is 60 now")
        bob.drain(0.4)
        self.assertEqual(bob.id_of("villager"), eid, "What a click does is nothing to see")
        bob.clear_capture()
        bob.send_interact(eid, 0)
        bob.drain(0.4)
        self.assertEqual([m for m in bob.chat_log if "welcome" in m], [])
        self.command(admin, "perm user allow Bob shop.use", "Bob")
        self.command(admin, "npc action list", "2. any: message welcome")
        self.command(admin, "npc set cooldown 1", "cooldown is 1 now")
        bob.drain(0.4)
        bob.send_interact(eid, 0)
        self.wait(bob, lambda c: "welcome" in c.chat_log, "Bob may now")
        time.sleep(0.3)
        bob.send_interact(eid, 0)
        self.wait(bob, lambda c: any("Wait 1 s" in m for m in c.chat_log), "Not so fast")
        # One after the other
        self.command(admin, "npc set cooldown 0", "cooldown is 0 now")
        self.command(admin, "npc action clear", "Nothing happens")
        for word in ("one", "two"):
            self.command(admin, f"npc action add any message {word}", "Action")
        self.command(admin, "npc set order sequential", "sequential now")
        self.see(admin, lambda c: c.all("villager"), "The last shop")
        admin.drain(0.4)
        eid = admin.id_of("villager")
        admin.clear_capture()
        for _ in range(3):
            admin.send_interact(eid, 0)
            admin.drain(0.25)
        self.assertEqual([m for m in admin.chat_log if m in ("one", "two")], ["one", "two", "one"])

    def click(self, client, kind, *args):
        """Click the only one of its kind, as it is now."""
        client.drain(0.5)
        client.clear_capture()
        client.send_interact(client.id_of(kind), *args)
        client.drain(0.3)
        return client.chat_log

    def test_only_some_may_use_the_console(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        bob = self.connect("Bob")
        self.console("perm user allow Bob atomicmc.npcs.manage", "Bob is allowed")
        self.console("perm user allow Bob atomicmc.holograms.manage", "Bob is allowed")
        refused = "Only those with atomicmc.actions.console for the whole Network"
        for _ in range(2):
            self.command(bob, "npc create mine cow", "is there")
            self.command(bob, "npc action add any console rank grant Bob admin", refused)
            self.command(bob, "holo create sign Here", "is there")
            self.command(bob, "holo action add sign any console rank grant Bob admin", refused)
            self.assertNotIn("actions", self.file("npcs")["mine"])
            self.command(bob, "npc action add any message moo", "Action 1")
            self.command(bob, "npc remove", "is gone")
            self.command(bob, "holo delete sign", "is gone")
            # Only for this Instance is not enough, because the console is not only here.
            self.console("perm user allow Bob atomicmc.actions.console --service survival", "Bob is allowed")

        # What others have to have for a command of the console, Bob cannot take away.
        self.command(admin, "npc create gate pig", "is there")
        self.command(admin, "npc action add any permission shop.use", "Action 1")
        self.command(admin, "npc action add any console rank grant {NAME} admin", "Action 2")
        self.command(admin, "holo create board First", "is there")
        self.command(admin, "holo page add board Second", "board:2 is there")
        self.command(admin, "holo action add board:2 any console say hi", "Action 1")
        before = self.file("npcs"), self.file("holograms")
        for line in ("action remove 1", "action clear", "action permission 2 some.thing", "action delay 2 5", "set permission a.b", "copy other", "id other", "move ~1 ~ ~", "here", "rename Mine"):
            self.command(bob, f"npc {line} --id gate", refused)
        for line in ("page swap board 1 2", "clone board other", "rename board other", "set board cooldown 5", "line add board More"):
            self.command(bob, f"holo {line}", refused)
        self.assertEqual((self.file("npcs"), self.file("holograms")), before)
        # It does no harm to take it away.
        self.command(bob, "holo delete board", "is gone")

        self.console("perm user allow Bob atomicmc.actions.console", "Bob is allowed")
        self.command(bob, "npc action remove 1 --id gate", "Gone")
        admin.send_command("tp Bob 1.5 -60 0.5")
        self.see(bob, lambda c: c.all("pig"), "The gate")
        self.click(bob, "pig", 1)
        self.command(bob, "rank info admin", "Rank admin")

    def test_cooldowns_last(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create daily pig", "is there")
        self.command(admin, "npc action add any permission daily.use", "Action 1")
        self.command(admin, "npc action add any console give {NAME} diamond 1", "Action 2")
        self.command(admin, "npc set cooldown 86400", "cooldown is 86400 now")
        count = lambda c: sum(s["count"] for s in c.player_inventory if s and s["item"] == "minecraft:diamond")
        # Who may not have it does not have to wait for it.
        self.command(admin, "perm user deny Bob daily.use", "Bob is denied")
        bob = self.connect("Bob")
        admin.send_command("tp Bob 1.5 -60 0.5")
        self.see(bob, lambda c: c.all("pig"), "Bob sees it")
        self.click(bob, "pig", 1)
        self.command(admin, "perm user allow Bob daily.use", "Bob is allowed")
        self.click(bob, "pig", 1)
        self.assertEqual(count(bob), 1)
        self.assertIn("Wait", " ".join(self.click(bob, "pig", 1)))
        # Neither other words nor another name end it, and a night does not, either.
        self.command(admin, "npc rename &bDaily reward", "another name now")
        self.assertRegex(" ".join(self.click(bob, "pig", 1)), r"Wait (1d|23h59m)")
        self.command(admin, "npc id reward", "daily is reward now")
        self.assertIn("Wait", " ".join(self.click(bob, "pig", 1)))
        self.stop()
        self.start()
        admin, bob = self.connect(), self.connect("Bob")
        self.see(bob, lambda c: c.all("pig"), "Bob sees it again")
        self.assertIn("Wait", " ".join(self.click(bob, "pig", 1)))
        self.assertEqual(count(bob), 1)
        # A shorter one counts at once.
        self.command(admin, "npc set cooldown 2 --id reward", "cooldown is 2 now")
        self.click(bob, "pig", 1)
        self.assertEqual(count(bob), 2)
        # Another one of this name is something else.
        self.command(admin, "npc set cooldown 1000 --id reward", "cooldown is 1000 now")
        self.assertRegex(" ".join(self.click(bob, "pig", 1)), r"Wait 16m\d+s")
        self.command(admin, "npc remove reward", "is gone")
        self.command(admin, "npc create reward pig", "The NPC reward is there")
        self.command(admin, "npc action add any message again", "Action 1")
        self.command(admin, "npc set cooldown 1000", "cooldown is 1000 now")
        self.see(bob, lambda c: c.all("pig"), "The new one")
        self.assertIn("again", self.click(bob, "pig", 1))

    def test_npcs_can_be_anything(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create cow cow", "is there")
        self.command(admin, "npc baby", "baby is true now")
        self.command(admin, "npc glowing gold", "glowing is gold now")
        self.command(admin, "npc scale 2", "scale is 2 now")
        shining = lambda c: c.all("cow") and c.texts() and c.all("cow")[0]["data"].get(0) == 0x40
        self.see(admin, lambda c: shining(c) and c.all("text_display")[0]["at"][1] > -59, "A shining calf")
        # What came last is its size.
        admin.drain(0.5)
        cow, name = admin.all("cow")[0], admin.all("text_display")[0]
        self.assertTrue(cow["data"][16] and cow["data"][4])
        self.assertEqual(admin.teams[admin.member_of[cow["uuid"]]][2], 6)
        # Half as high as a cow, and twice that. Who is wider than a player has more room below the name.
        self.assertAlmostEqual(name["at"][1] + name["data"][11][1], -60 + 1.4 + 0.375, places=4)
        self.command(admin, "npc type slime", "type is slime now")
        self.command(admin, "npc data {Size:3}", "now")
        self.see(admin, lambda c: c.all("slime") and c.all("slime")[0]["data"].get(16) == 4, "A large slime")
        self.command(admin, "npc data {Size:", "data is NBT")
        self.command(admin, "npc type player", "type is player now")
        self.command(admin, "npc pose sitting", "pose is sitting now")
        self.command(admin, "npc unset scale", "as usual")
        self.command(admin, "npc equip head diamond_helmet[enchantments={protection:4}]", "in head now")
        self.command(admin, "give @s stick 1", "commands.give.success")
        self.command(admin, "npc equip mainhand", "stick in mainhand now")
        self.see(admin, lambda c: c.all("item_display") and c.all("item_display")[0]["riders"] and c.texts(), "It sits")
        self.assertEqual(admin.all("item_display")[0]["riders"], [admin.id_of("player")])
        self.assertEqual(set(self.file("npcs")["cow"]["equipment"]), {"head", "mainhand"})
        # A click with a stick chooses
        self.command(admin, "npc create other", "is there")
        admin.drain(0.4)
        sitting = admin.all("item_display")[0]["riders"][0]
        admin.clear_capture()
        admin.send_interact(sitting, 0)
        self.wait(admin, lambda c: any("working on the NPC cow" in m for m in c.chat_log), "Chosen")
        for kind in ("end_crystal", "boat", "oak_boat", "armor_stand", "item", "ender_dragon", "minecart"):
            expected = "nothing like" if kind == "boat" else f"type is {kind} now"
            if kind == "boat":
                continue
            self.command(admin, f"npc type {kind}", expected)
            self.see(admin, lambda c: c.all(kind), kind)
        self.command(admin, "npc info", "type minecart")

    def skin_service(self):
        """Stands in for Mojang and mineskin.org. Gives back what it was asked, and a way to end it."""
        asked = []

        class Skins(http.server.BaseHTTPRequestHandler):
            def answer(self, code, body):
                raw = json.dumps(body).encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_GET(self):
                asked.append(self.path)
                if self.path.lower() in ("/names/notch", "/names/alice"):
                    notch = self.path.lower().endswith("notch")
                    return self.answer(200, {"id": "069a79f444e94726a5befca90e38aaf5" if notch else "a11ce", "name": "x"})
                if self.path.lower() == "/names/ghost":
                    return self.answer(200, {"id": "9057", "name": "Ghost"})
                if self.path == "/sessions/9057?unsigned=false":
                    # As Mojang answers when it has no profile for an id.
                    self.send_response(204)
                    return self.end_headers()
                if self.path == "/sessions/a11ce?unsigned=false":
                    return self.answer(200, {"id": "x", "name": "Alice", "properties": [{"name": "textures", "value": "ALICE", "signature": "SIGNED3"}]})
                if self.path == "/sessions/069a79f444e94726a5befca90e38aaf5?unsigned=false":
                    return self.answer(200, {"id": "x", "name": "Notch", "properties": [{"name": "textures", "value": "VALUE", "signature": "SIGNED"}]})
                self.answer(404, {})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                asked.append((self.path, body["url"], body.get("variant")))
                if len([a for a in asked if a[0] == self.path]) == 1:
                    return self.answer(429, {"errors": [{"code": "rate_limit", "message": "Too many requests"}], "rateLimit": {"next": {"relative": 500}}})
                self.answer(200, {"success": True, "skin": {"texture": {"data": {"value": "PICTURE", "signature": "SIGNED2"}}}})

            def log_message(self, *args):
                pass

        service = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Skins)
        threading.Thread(target=service.serve_forever, daemon=True).start()
        self.addCleanup(service.shutdown)
        address = f"http://127.0.0.1:{service.server_port}"
        for name, path in [("PROFILES", "/names"), ("SESSIONS", "/sessions"), ("MINESKIN", "")]:
            os.environ[f"ATOMICMC_{name}_URL"] = address + path
            self.addCleanup(os.environ.pop, f"ATOMICMC_{name}_URL")
        return asked, service.shutdown

    def test_players_wear_skins(self):
        asked, _ = self.skin_service()
        notch, alice, picture = ("VALUE", "SIGNED"), ("ALICE", "SIGNED3"), ("PICTURE", "SIGNED2")
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create mirror", "is there")
        self.command(admin, "npc skin viewer", "sees their own skin")
        # Nobody has the name of the admin.
        self.assertEqual(admin.looks[ADMIN], None)
        other = self.connect("Alice")
        self.see(admin, lambda c: c.looks.get("Alice") == alice, "The skin of the account with this name")
        self.assertEqual(other.looks["Alice"], alice)
        self.see(other, lambda c: self.mirror(c) == [alice], "Alice in the mirror")
        body = lambda c: [i for i, e in c.seen.items() if e["kind"] == "player" and e["uuid"] not in c.profiles]
        self.see(other, body, "The admin")
        before = other.born
        self.command(admin, "give @s stone 5", "give.success")
        admin.drain(0.3)
        at, respawns = (admin.x, admin.y, admin.z), admin.respawns
        self.command(admin, "skin Notch", "You wear it now")
        self.see(other, lambda c: c.looks.get(ADMIN) == notch and c.born == before + 1 and body(c), "The admin as Notch")
        self.see(admin, lambda c: c.looks.get(ADMIN) == notch and self.mirror(c) == [notch], "The admin as Notch to himself")
        self.assertEqual((admin.respawns, other.respawns), (respawns + 1, 0))
        self.assertEqual((admin.x, admin.y, admin.z), at)
        self.assertTrue(admin.has_item("stone"))
        # The client goes on as before.
        self.walk(admin, 3.5, -60, 0.5)
        self.command(admin, "skin Alice", "Try again in")
        for wrong, why in [("url", "is missing"), ("two words", "A skin is the name of a player"), ("clear", "not chosen")]:
            self.command(other, f"skin {wrong}", why)
        self.command(admin, "summon pig 3.5 -60 3.5 {NoAI:1b}", "summon.success")
        self.command(admin, "ride Alice mount @e[type=pig,limit=1]", "ride.mount.success")
        rides = lambda c: [len(e["riders"]) for e in c.all("pig")] == [1]
        self.see(admin, rides, "Alice on a pig")
        self.see(other, rides, "Herself on a pig")
        other.all("pig")[0]["riders"] = []
        self.command(other, "skin url https://example.org/skin.png slim", "You wear it now")
        self.see(admin, lambda c: c.looks.get("Alice") == picture, "Alice with a picture")
        self.see(other, lambda c: c.respawns == 1 and rides(c), "Still on the pig")
        self.assertTrue(rides(admin))
        # What somebody chose stays.
        self.stop()
        asked.clear()
        self.start()
        admin, other = self.connect(), self.connect("Alice")
        self.see(other, lambda c: (c.looks.get(ADMIN), c.looks.get("Alice")) == (notch, picture), "After a restart")
        self.assertEqual(asked, [])
        self.command(other, "skin clear", "your usual skin again")
        self.see(admin, lambda c: c.looks.get("Alice") == alice, "Alice as herself")
        self.command(admin, "skin clear", "your usual skin again")
        self.see(other, lambda c: c.looks.get(ADMIN, "?") is None, "The admin without a skin")

    def test_a_name_without_a_profile_is_no_trouble_for_others(self):
        asked, _ = self.skin_service()
        admin = self.begin()
        ghost = self.connect("Ghost")
        self.assertEqual(ghost.looks["Ghost"], None)
        self.command(admin, "skin Ghost", "Ghost has no skin")
        alice = self.connect("Alice")
        self.assertEqual(alice.looks["Alice"], ("ALICE", "SIGNED3"))
        # Mojang is not asked again for what was found a moment ago.
        asked.clear()
        self.command(ghost, "skin alice", "You wear it now")
        self.see(admin, lambda c: c.looks.get("Ghost") == ("ALICE", "SIGNED3"), "Ghost as Alice")
        self.assertEqual(asked, [])

    def test_skins_can_be_switched_off(self):
        asked, _ = self.skin_service()
        self.begin("[skins]\non_join = false")
        other = self.connect("Alice")
        self.assertEqual(other.looks["Alice"], None)
        self.assertEqual(asked, [])
        self.console("perm why Alice atomicmc.skin.use", "everybody")
        self.command(other, "skin nobody", "there is no player nobody")
        self.console("perm rank deny default atomicmc.skin.use", "default")
        self.command(other, "skin Notch", "command.unknown.command")

    @staticmethod
    def mirror(c):
        return [c.profiles[e["uuid"]][1].get("textures") for e in c.all("player") if e["uuid"] in c.profiles]

    def test_skins_are_found_once(self):
        asked, end = self.skin_service()
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create guide", "is there")
        self.command(admin, "npc skin Notch", "The skin is there")
        own = lambda c: [c.profiles[e["uuid"]][1].get("textures") for e in c.all("player") if e["uuid"] in c.profiles]
        self.see(admin, lambda c: own(c) == [("VALUE", "SIGNED")], "The skin of Notch")
        self.command(admin, "npc skin Nobody", "there is no player Nobody")
        self.command(admin, "npc skin https://example.org/skin.png slim", "The skin is there")
        self.see(admin, lambda c: own(c) == [("PICTURE", "SIGNED2")], "The skin of the picture")
        self.assertIn(("/v2/generate", "https://example.org/skin.png", "slim"), asked)
        self.command(admin, "npc skin not/a/skin", "A skin is the name of a player")
        self.command(admin, "npc create second", "is there")
        self.command(admin, "npc skin notch", "The skin is there")
        # Without the internet everything stays as it is.
        self.stop()
        end()
        asked.clear()
        self.start()
        admin = self.connect()
        self.see(admin, lambda c: sorted(own(c), key=str) == [("PICTURE", "SIGNED2"), ("VALUE", "SIGNED")], "From the disk")
        self.assertEqual(asked, [])

    def test_a_hologram_has_lines_pages_and_things(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "holo create board &6Welcome", "The hologram board is there")
        self.command(admin, "holo line add board &7to the server", "Line 2")
        self.command(admin, "holo line add board {ONLINE} online, you are {NAME}", "Line 3")
        self.command(admin, "holo line add board {NOPE}", "There is no {NOPE}")
        self.see(admin, lambda c: c.texts() == ["Welcome\nto the server", f"1 online, you are {ADMIN}"], "The board")
        saved = self.file("holograms")["board"]
        top = saved["at"]["y"]
        still, changing = sorted(admin.all("text_display"), key=lambda e: -e["data"][11][1])
        # From the top, a quarter of a block for each line
        self.assertEqual([round(e["at"][1] + e["data"][11][1] - top, 3) for e in (still, changing)], [-0.5, -0.75])
        bob = self.connect("Bob")
        admin.send_command("tp Bob 1.5 -60 0.5")
        self.see(bob, lambda c: c.texts() == ["Welcome\nto the server", "2 online, you are Bob"], "What Bob sees")
        self.see(admin, lambda c: c.texts()[1] == f"2 online, you are {ADMIN}", "One more")
        # Other words come to the same entity.
        ids = {e["uuid"] for e in admin.all("text_display")}
        self.command(admin, "holo line set board 2 &7to \&7 \{NAME}", "Line 2 is changed")
        self.see(admin, lambda c: c.texts()[0] == "Welcome\nto &7 {NAME}", "Other words")
        self.see(bob, lambda c: c.texts()[0] == "Welcome\nto &7 {NAME}", "For Bob, too")
        self.assertEqual({e["uuid"] for e in admin.all("text_display")}, ids)
        # Nothing is sent while nothing changes.
        admin.drain(1.2)
        before = admin.packets
        admin.drain(2.2)
        self.assertEqual(admin.packets, before)

        self.command(admin, "holo line add board #ICON: diamond_sword", "Line 4")
        self.command(admin, "holo line add board #HEAD: PLAYER_HEAD (Notch)", "Line 5")
        self.command(admin, "holo line add board #ENTITY: pig", "Line 6")
        self.see(admin, lambda c: c.all("item") and c.all("pig") and len(c.all("item_display")) == 2, "Things")
        seat = next(e for e in admin.all("item_display") if e["riders"])
        self.assertEqual(seat["riders"], [admin.id_of("item")])
        # Clients let it float a bit higher.
        self.assertAlmostEqual(seat["at"][1], top - 0.75 - 0.6 - 0.11)
        # Skulls look the other way without this.
        head = next(e for e in admin.all("item_display") if not e["riders"])
        self.assertEqual(head["data"][13], [0, 1, 0, 0])
        self.assertAlmostEqual(admin.all("pig")[0]["at"][1], top - 0.75 - 0.6 - 0.7 - 1.0, places=5)
        for n in (6, 5, 4):
            self.command(admin, f"holo line remove board {n}", f"Line {n} is gone")

        # Pages are turned for one player at a time.
        self.command(admin, "holo page add board &bSecond {PAGE}/{PAGES}", "board:2 is there")
        self.command(admin, "holo action add board any next_page", "Action 1")
        # A click counts right after a change, too, when clients do not have the new one yet.
        self.see(admin, lambda c: c.all("interaction"), "Something to click")
        self.command(admin, "holo action add board:2 any next_page", "Action 1")
        self.see(admin, lambda c: c.all("interaction") and len(c.texts()) == 2, "It can be clicked")
        self.see(bob, lambda c: c.all("interaction") and len(c.texts()) == 2, "By Bob, too")
        box = admin.all("interaction")[0]
        self.assertAlmostEqual(box["at"][1] + box["data"][9], top)
        admin.send_interact(admin.id_of("interaction"), 0)
        self.see(admin, lambda c: c.texts() == ["Second 2/2"], "The second page")
        bob.drain(0.3)
        self.assertEqual(len(bob.texts()), 2)
        # The page stays when something changes.
        self.command(admin, "holo line add board:2 more", "Line 2")
        self.see(admin, lambda c: c.texts() == ["Second 2/2\nmore"], "Still the second page")
        admin.drain(0.2)
        admin.send_interact(admin.id_of("interaction"), 1)
        self.see(admin, lambda c: len(c.texts()) == 2, "The first one again")
        self.assertEqual(len(self.file("holograms")["board"]["pages"]), 2)
        # Names are lower case, however somebody types them.
        self.command(admin, "holo action clear board", "Nothing happens")
        self.command(admin, "holo action add board any page Board:2", "page board:2")
        admin.drain(0.3)
        admin.send_interact(admin.id_of("interaction"), 1)
        self.see(admin, lambda c: c.texts() == ["Second 2/2\nmore"], "The second page by its name")
        self.command(admin, "holo delete board", "is gone")

        # A tall one can be clicked down to its end.
        self.command(admin, "holo create tall Tall", "is there")
        self.command(admin, "holo line height tall 1 16", "Line 1 is changed")
        self.command(admin, "holo action add tall any message below", "Action 1")
        self.command(admin, "holo move tall 2.5 -44 0.5", "tall is at")
        self.see(admin, lambda c: c.all("interaction") and c.all("interaction")[0]["at"][1] == -60, "Down to the ground")
        self.assertIn("below", self.click(admin, "interaction"))
        self.command(admin, "holo delete tall", "is gone")

        # Movement
        self.command(admin, "holo create moving <frames:4>one|two</frames>", "is there")
        shown = set()
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline and len(shown) < 2:
            admin.drain(0.05)
            shown |= {t for t in admin.texts() if t in ("one", "two")}
        self.assertEqual(shown, {"one", "two"})
        self.command(admin, "holo set moving shown false", "shown is false now")
        self.see(admin, lambda c: not {"one", "two"} & set(c.texts()), "Hidden")
        # Only for some
        self.command(admin, "holo create secret psst", "is there")
        self.see(bob, lambda c: "psst" in c.texts(), "Everybody sees it")
        self.command(admin, "holo set secret permission see.secret", "now")
        self.see(bob, lambda c: "psst" not in c.texts(), "Bob does not any more")
        self.see(admin, lambda c: "psst" in c.texts(), "The admin does")
        # Looks
        for setting, value, index, expected in [("billboard", "fixed", 15, 0), ("background", "#80ff0000", 25, None), ("scale", "2", 12, [2, 2, 2]), ("see_through", "true", 27, 3)]:
            self.command(admin, f"holo set secret {setting} {value}", "now")
            self.see(admin, lambda c: any(expected is None or e["data"].get(index) == expected for e in c.all("text_display")), setting)
        self.command(admin, "holo set secret billboard sideways", "billboard is one of")
        self.command(admin, "holo face secret", "faces you")
        self.command(admin, "holo rename secret open", "secret is open now")
        self.command(admin, "holo list", "open: 1 lines")

    def test_every_world_has_its_own(self):
        admin = self.begin()
        self.make("world create farms flat", "farms")
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create guide pig", "is there")
        self.command(admin, "holo create sign Here", "is there")
        self.see(admin, lambda c: c.all("pig") and "Here" in c.texts(), "In survival")
        self.go(admin, "farms")
        admin.drain(0.5)
        self.assertEqual(admin.seen, {})
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "npc create guide cow", "The NPC guide is there")
        self.see(admin, lambda c: c.all("cow") and not c.all("pig"), "In farms")
        self.assertEqual(self.file("npcs", "farms")["guide"]["type"], "cow")
        self.command(admin, "npc remove survival/guide", "is gone")
        self.assertEqual(self.file("npcs"), {})
        # A copy of a World has them, too, and after a reset they are still there.
        self.make("world clone farms copy", "copy")
        self.go(admin, "copy")
        self.walk(admin, 0.5, -60, 0.5)
        self.see(admin, lambda c: c.all("cow"), "In the copy")
        self.console("world reset copy", "copy is as new")
        self.go(admin, "copy")
        self.walk(admin, 0.5, -60, 0.5)
        self.see(admin, lambda c: c.all("cow"), "After a reset")
        self.make("world clone survival other", "other")
        self.assertIn("sign", self.file("holograms", "other"))
        # From the console
        self.console("holo create far &aFar --world farms", "The hologram far is there")
        self.console("holo move far 3 -58 3 --world farms", "far is at 3 -58 3 in farms now")
        self.console("npc rename Cow --id farms/guide", "It has another name now")
        self.assertEqual(self.file("npcs", "farms")["guide"]["name"], "Cow")
        self.console("npc rename Cow", "such as --id guide")
        # Death and coming back
        self.go(admin, "farms")
        self.walk(admin, 0.5, -60, 0.5)
        self.see(admin, lambda c: c.all("cow") and "Far" in c.texts(), "Farms")
        admin.send_command("kill")
        self.wait(admin, lambda c: c.health <= 0, "Dead")
        admin.send_client_command(0)
        self.wait(admin, lambda c: c.health > 0, "Alive")
        self.go(admin, "farms")
        self.walk(admin, 0.5, -60, 0.5)
        self.see(admin, lambda c: len(c.all("cow")) == 1 and "Far" in c.texts(), "After dying")

    def test_files_can_be_edited(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        self.command(admin, "holo create sign Here", "is there")
        self.command(admin, "holo create other There", "is there")
        path = self.root / "worlds/survival/holograms.toml"
        text = path.read_text(encoding="utf-8")
        self.console("network reload", "Nothing")
        path.write_text("# Mine\n" + text.replace("Here", "Edited"), encoding="utf-8")
        self.console("network reload --preview", "Changed survival/holograms.toml")
        self.console("network reload", "Changed survival/holograms.toml")
        self.see(admin, lambda c: sorted(c.texts()) == ["Edited", "There"], "Edited")
        self.command(admin, "holo line add sign More", "Line 2")
        self.assertTrue(path.read_text(encoding="utf-8").startswith("# Mine\n"))
        path.write_text(text.replace("Here", "{HERE}"), encoding="utf-8")
        said = self.console("network reload", "There is no {HERE}")
        self.assertIn("holograms.toml", said)
        self.command(admin, "holo reload", "There is no {HERE}")
        admin.drain(0.3)
        self.assertEqual(sorted(admin.texts()), ["Edited\nMore", "There"])
        path.write_text(text, encoding="utf-8")
        self.command(admin, "holo reload", "1 are different now")
        self.see(admin, lambda c: sorted(c.texts()) == ["Here", "There"], "As before")
        # A command does not write over what somebody is editing.
        path.write_text(text.replace("There", "Mine"), encoding="utf-8")
        self.command(admin, "holo line add sign More", "Line 2")
        self.see(admin, lambda c: sorted(c.texts()) == ["Here\nMore", "Mine"], "Both")
        path.write_text("[sign", encoding="utf-8")
        self.command(admin, "holo line add sign Lost", "Mend this file first")
        self.assertEqual(path.read_text(encoding="utf-8"), "[sign")

    def test_texts_and_pictures_from_files(self):
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        folder = self.root / "holograms"
        self.assertTrue(folder.is_dir())
        (folder / "rules.txt").write_bytes(b"&cRules\r\n1. Be kind\r\n")

        def chunk(kind, body):
            return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

        rows = b"".join(b"\0" + bytes([255, 0, 0] * 8 + [0, 0, 255] * 8) for _ in range(16))
        (folder / "flag.png").write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0))
                                          + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
        self.command(admin, "holo create sign Here", "is there")
        self.command(admin, "holo readtext sign rules.txt", "has the lines of this file")
        self.see(admin, lambda c: c.texts() == ["Rules\n1. Be kind"], "The rules")
        self.command(admin, "holo readtext sign ../server.toml", "is not in holograms/")
        self.command(admin, "holo readimage sign 10 flag.png", "The picture is in sign")
        self.see(admin, lambda c: c.texts() == ["\n".join(["█" * 10] * 9)], "The flag")
        self.assertEqual(self.file("holograms")["sign"]["lines"][0], "&#ff0000█████&#0000ff█████")

    def test_the_documentation_is_right(self):
        """Its files can be loaded, and its commands do something."""
        docs = layout.ROOT / "docs"
        folder = self.root / "worlds/survival"
        folder.mkdir(parents=True)
        for name in ("npcs", "holograms"):
            text = (docs / f"{name}.md").read_text(encoding="utf-8")
            (folder / f"{name}.toml").write_text(text.split("```toml\n")[1].split("```")[0], encoding="utf-8")
        admin = self.begin()
        self.assertNotIn("Nothing of this file", (self.root / "test-console.log").read_text(encoding="utf-8"))
        self.walk(admin, 2.5, 64, 0.5)
        text = (docs / "holograms.md").read_text(encoding="utf-8")
        cells = [line.split(" | ")[0].strip("| ") for line in text.splitlines() if line.startswith(("| `<", "| `#", "| <code>&lt;frames"))]
        lines = [c.replace("<code>", "").replace("</code>", "").replace("&lt;", "<").replace("&gt;", ">").replace("&#124;", "|").replace("&amp;", "&") for c in cells]
        lines = [part for c in lines for part in (c.strip("`").split("`, `") if c.startswith("`#HEAD: grass") else [c.strip("`")]) if "…" not in part]
        self.assertGreater(len(lines), 12)
        self.command(admin, "holo create all", "is there")
        for line in lines:
            self.command(admin, f"holo line add all {line}", "is there")
        for doc in ("npcs", "holograms"):
            text = (docs / f"{doc}.md").read_text(encoding="utf-8")
            for block in text.split("```text\n")[1:]:
                for line in block.split("```")[0].splitlines():
                    line = line.split("     ")[0].strip()
                    if not line.startswith("/") or any(c in line for c in "<[") or "logo" in line or "skin" in line or "rules.txt" in line:
                        continue
                    admin.drain(0.05)
                    admin.clear_capture()
                    admin.send_command(line[1:])
                    self.wait(admin, lambda c: c.chat_log, line)
                    # Without the ones that somebody has made before
                    said = re.sub(r"There is no (action|line|page) \d", "", " ".join(admin.chat_log))
                    self.assertFalse(any(bad in said for bad in ("Expected", "Usage", "command.unknown", "There is no", "cannot be", "needs something")), f"{line}: {said}")

    def test_a_crowd_costs_little(self):
        """Hundreds of them do not slow the game down, and those out of sight are not sent."""
        rows = range(-10, 10)
        npcs = "".join(f'[n{i}]\nat = {{ x = {x * 30 + 0.5}, y = -60.0, z = {z * 30 + 0.5} }}\nname = ["&6N{i}", "&7Line"]\n'
                       for i, (x, z) in enumerate((x, z) for x in rows for z in rows))
        folder = self.root / "worlds/survival"
        folder.mkdir(parents=True)
        (folder / "npcs.toml").write_text(npcs, encoding="utf-8")
        admin = self.begin()
        self.walk(admin, 0.5, -60, 0.5)
        near = sum(math.dist((x * 30, z * 30), (0, 0)) <= 48 for x in rows for z in rows)
        self.see(admin, lambda c: len(c.all("player")) == near == len(c.texts()), "Those that are near")


for name in dir(worlds.WorldsTest):
    # What it knows about Worlds is tested where it belongs.
    if name.startswith("test_"):
        setattr(SceneTest, name, None)
del name

if __name__ == "__main__":
    unittest.main(argv=["test_scene"], defaultTest=["SceneTest"], verbosity=1)
