"""Generate crates/atomic-data/src/generated/block_entities.rs: block entity types in network id
order and the type of every block that has one (from `BlockEntityType` and the registry report)."""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "dev"))
from research_dir import RESEARCH  # noqa: E402

reg = json.load(open(os.path.join(str(RESEARCH), "paper-reports", "gen", "reports", "registries.json"), encoding="utf8"))
types = sorted((v["protocol_id"], k.split(":")[1]) for k, v in reg["minecraft:block_entity_type"]["entries"].items())
src = open(os.path.join(str(RESEARCH), "mojmap-src", "net", "minecraft", "world", "level", "block", "entity",
                        "BlockEntityType.java"), encoding="utf8").read()
ids = {name: i for i, name in types}
blocks = {}
for m in re.finditer(r'register\(\s*"(\w+)",\s*[\w.:]+,(.*?)\);', src, re.S):
    for b in re.findall(r"Blocks\.(\w+)", m.group(2)):
        blocks[b.lower()] = ids[m.group(1)]
known = {k.split(":")[1] for k in reg["minecraft:block"]["entries"]}
assert set(blocks) <= known, set(blocks) - known
out = ["//! Block entity types (`tools/gen_block_entities.py`).", "",
       "/// Types in network id order.", "pub const BLOCK_ENTITY_TYPES: [&str; %d] = [" % len(types)]
out += ['    "%s",' % n for _, n in types] + ["];", "", "/// Blocks with a block entity and its type id, sorted by name.",
                                             "pub const BLOCK_ENTITY_BLOCKS: [(&str, u8); %d] = [" % len(blocks)]
out += ['    ("%s", %d),' % e for e in sorted(blocks.items())] + ["];", ""]
p = os.path.join(HERE, "..", "crates", "atomic-data", "src", "generated", "block_entities.rs")
open(p, "w", encoding="utf8", newline="\n").write("\n".join(out))
print(len(types), "types,", len(blocks), "blocks")
