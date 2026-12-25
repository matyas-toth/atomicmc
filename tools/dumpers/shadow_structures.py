"""Write server-free copies of a few structure classes into .research/dumper/shadow (run from
.research/dumper). Only the CraftBukkit wrappers and entity creation change; the random draws and
block writes stay those of the original source."""
import os
import re

SRC = "../mojmap-src/net/minecraft/world/level/levelgen/structure/"
OUT = "shadow/net/minecraft/world/level/levelgen/structure/"
os.makedirs(OUT + "structures", exist_ok=True)


def method(s, start, new):
    """Replace the method whose declaration starts with `start`."""
    i = s.index(start)
    j = s.index("{", s.index(")", i))
    d, k = 0, j
    while True:
        d += {"{": 1, "}": -1}.get(s[k], 0)
        k += 1
        if d == 0:
            break
    return s[:i] + new + s[k:]


s = open(SRC + "StructurePiece.java", encoding="utf8").read()
s = method(s, "protected boolean placeCraftBlockEntity(", "")
s = method(s, "protected void placeCraftSpawner(", """protected void placeCraftSpawner(ServerLevelAccessor level, BlockPos pos, EntityType entityType, int flags) {
      level.setBlock(pos, Blocks.SPAWNER.defaultBlockState(), flags);
   }""")
s = method(s, "protected void setCraftLootTable(", """protected void setCraftLootTable(ServerLevelAccessor level, BlockPos pos, RandomSource random, ResourceKey<LootTable> lootTable) {
      if (level.getBlockEntity(pos) instanceof RandomizableContainerBlockEntity c) c.setLootTable(lootTable, random.nextLong());
   }""")
s = re.sub(r"CraftChest chestState = .*?this\.placeCraftBlockEntity\(level, pos, chestState, 2\);",
           "level.setBlock(pos, state, 2);\n random.nextLong();", s, flags=re.S)
s = re.sub(r"CraftDispenser dispenserState = .*?this\.placeCraftBlockEntity\(level, worldPos, dispenserState, 2\);",
           "level.setBlock(worldPos, dispenserBlockState, 2);\n random.nextLong();", s, flags=re.S)
s = re.sub(r"if \(level instanceof TransformerGeneratorAccess transformerAccess && transformerAccess\.canTransformBlocks\(\)\) \{\s*return;\s*\}", "", s)
s = s.replace("ImmutableSet.builder()", "ImmutableSet.<Block>builder()")
open(OUT + "StructurePiece.java", "w", encoding="utf8").write(s)

s = open(SRC + "structures/OceanRuinPieces.java", encoding="utf8").read()
s = re.sub(r"CraftChest craftChest = .*?this\.placeCraftBlockEntity\(level, pos, craftChest, 2\);",
           "random.nextLong();\n level.setBlock(pos, Blocks.CHEST.defaultBlockState().setValue(ChestBlock.WATERLOGGED, level.getFluidState(pos).is(FluidTags.WATER)), 2);",
           s, flags=re.S)
s = re.sub(r"Drowned drowned = .*?if \(drowned != null\) \{.*?addFreshEntityWithPassengers\(drowned\);", "{", s, flags=re.S)
open(OUT + "structures/OceanRuinPieces.java", "w", encoding="utf8").write(s)

s = open(SRC + "structures/MineshaftPieces.java", encoding="utf8").read()
s = re.sub(r"MinecartChest minecartChest = .*?if \(minecartChest != null\) \{.*?\n\s*\}", "random.nextLong();", s, flags=re.S)
s = s.replace("tag.<List<? extends BoundingBox>>read(", "tag.<List<BoundingBox>>read(")
open(OUT + "structures/MineshaftPieces.java", "w", encoding="utf8").write(s)

s = open(SRC + "structures/EndCityPieces.java", encoding="utf8").read()
s = re.sub(r"ItemFrame itemFrame = .*?addFreshEntity\(itemFrame\);", "", s, flags=re.S)
open(OUT + "structures/EndCityPieces.java", "w", encoding="utf8").write(s)
