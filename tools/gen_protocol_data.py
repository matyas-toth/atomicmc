"""Record the version-bound packets of a vanilla join from the reference server: registry entry lists, tags,
enabled features, recipe property sets and the stonecutter list. All of it follows from the datapack, so one
recording serves every world.

Usage: python tools/gen_protocol_data.py   ->  crates/atomic-protocol/data/join.bin
Format: zlib of records `u8 kind (0 registry_data, 1 update_tags, 2 update_enabled_features, 3 update_recipes,
4 commands,
5 commands of players without permissions),
u32 length, payload`."""
import os
import struct
import sys
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "parity-tests"))

from harness import mc_protocol  # noqa: E402
from harness.mc_protocol import PacketReader, ProtocolClient, pack_str, pack_varint  # noqa: E402
from harness.servers import ManagedServer  # noqa: E402

CFG = {0x07: 0, 0x0D: 1, 0x0C: 2}
UPDATE_RECIPES, COMMANDS = 0x7E, 0x10
# Commands AtomicMC answers to; the tree sent to clients is cut down to these.
IMPLEMENTED = """about advancement attribute ban ban-ip banlist bossbar clear clone damage data datapack defaultgamemode deop dialog difficulty effect enchant execute
experience fill fillbiome forceload function gamemode gamerule give item kick kill list locate loot me msg op pardon pardon-ip particle place playsound
random recipe reload return ride rotate save-all save-off save-on say schedule scoreboard seed setblock setidletimeout setworldspawn spawnpoint spectate spreadplayers
stop stopsound summon tag team teammsg teleport tell tellraw tick time title tm tp transfer trigger ver version w waypoint weather whitelist worldborder xp
""".split()
OPEN = "list me msg random tell teammsg tm trigger w".split()
got = []
phase = ["login"]
pop = ProtocolClient._try_pop_packet


def popped(self):
    p = pop(self)
    if p is not None:
        pid, body = p[0], bytes(p[1])
        if phase[0] == "configuration":
            if pid in CFG:
                got.append((CFG[pid], body))
            if pid == mc_protocol.CFG_CB_FINISH:
                phase[0] = "play"
        elif phase[0] == "login" and pid == mc_protocol.LOGIN_CB_FINISHED:
            phase[0] = "configuration"
        elif phase[0] == "play" and pid == UPDATE_RECIPES:
            got.append((3, body))
        elif phase[0] == "play" and pid == COMMANDS and not any(k == 4 for k, _ in got):
            got.append((4, body))
    return p


def vanilla_only(body):
    """A registry packet without entries of other namespaces (Paper adds a chat type)."""
    r = PacketReader(body)
    name = r.read_str()
    keep = []
    for _ in range(r.read_varint()):
        entry = r.read_str()
        if r.read_bool():
            r.read_nbt()
        if entry.startswith("minecraft:"):
            keep.append(entry)
    print(f"  {name}: {len(keep)}")
    return pack_str(name) + pack_varint(len(keep)) + b"".join(pack_str(e) + b"\0" for e in keep)


def skip_properties(r, parser):
    """Read past the properties of an argument type (`ArgumentTypeInfos` id)."""
    if parser in (1, 2, 3, 4):  # float, double, integer, long
        size = {1: 4, 2: 8, 3: 4, 4: 8}[parser]
        flags = r.read_u8()
        r.read_bytes(size * bin(flags & 3).count("1"))
    elif parser == 5:
        r.read_varint()
    elif parser in (6, 31):  # entity, score_holder
        r.read_u8()
    elif parser == 43:  # time
        r.read_i32()
    elif parser in (44, 45, 46, 47, 48):  # resource arguments
        r.read_str()


def cut_commands(body, keep):
    """The command tree with the implemented commands only."""
    r = PacketReader(body)
    nodes = []
    for _ in range(r.read_varint()):
        flags = r.read_u8()
        kids = [r.read_varint() for _ in range(r.read_varint())]
        redirect = r.read_varint() if flags & 8 else None
        start, name = r.pos, None
        if flags & 3:
            name = r.read_str()
        if flags & 3 == 2:
            skip_properties(r, r.read_varint())
            if flags & 16:
                r.read_str()
        nodes.append([flags, kids, redirect, body[start : r.pos], name])
    root = r.read_varint()
    assert r.remaining() == 0
    nodes[root][1] = [k for k in nodes[root][1] if nodes[k][4] in keep]
    missing = set(keep) - {nodes[k][4] for k in nodes[root][1]}
    print("commands not in the tree:", missing)
    order, index, queue = [], {}, [root]
    while queue:
        n = queue.pop(0)
        if n in index:
            continue
        index[n] = len(order)
        order.append(n)
        queue += nodes[n][1] + ([nodes[n][2]] if nodes[n][2] is not None else [])
    out = pack_varint(len(order))
    for n in order:
        flags, kids, redirect, rest, _ = nodes[n]
        out += bytes([flags]) + pack_varint(len(kids)) + b"".join(pack_varint(index[k]) for k in kids)
        out += (pack_varint(index[redirect]) if redirect is not None else b"") + rest
    print("command nodes:", len(nodes), "->", len(order))
    return out + pack_varint(index[root])


ProtocolClient._try_pop_packet = popped
srv = ManagedServer(target="paper", port=36950, seed=42424242, level_type="flat", difficulty="normal")
try:
    srv.start(timeout=240.0)
    bot = ProtocolClient.connect("127.0.0.1", 36950, username="OracleA", virtual_host="x", view_distance=2)
    bot.drain(1.0)
    bot.close()
finally:
    srv.cleanup()
raw = bytearray()
got += [(5, b) for k, b in got if k == 4]
for kind, body in got:
    if kind == 0:
        body = vanilla_only(body)
    if kind >= 4:
        body = cut_commands(body, IMPLEMENTED if kind == 4 else OPEN)
    raw += struct.pack("<BI", kind, len(body)) + body
out = os.path.join(ROOT, "crates", "atomic-protocol", "data", "join.bin")
with open(out, "wb") as f:
    f.write(zlib.compress(bytes(raw), 9))
print([k for k, _ in got], len(raw), "bytes,", os.path.getsize(out), "packed")
