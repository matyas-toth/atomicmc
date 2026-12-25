import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.nbt.*;
import net.minecraft.resources.*;
import net.minecraft.util.datafix.DataFixers;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.structure.*;
import net.minecraft.world.level.levelgen.structure.placement.*;
import net.minecraft.world.level.levelgen.structure.templatesystem.*;
import org.spigotmc.SpigotWorldConfig;

import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;

/** Vanilla structure state, templates and starts without a server. */
public class StructEnv {
    final RegistryAccess access;
    final NoiseBasedChunkGenerator gen;
    final RandomState random;
    final long seed;
    final LevelHeightAccessor h;
    final StructureTemplateManager templates;
    final ChunkGeneratorStructureState sets;

    static sun.misc.Unsafe unsafe() throws Exception {
        Field f = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
        f.setAccessible(true);
        return (sun.misc.Unsafe) f.get(null);
    }

    static void put(Object o, Class<?> c, String name, Object v) throws Exception {
        unsafe().putObject(o, unsafe().objectFieldOffset(c.getDeclaredField(name)), v);
    }

    static StructureTemplateManager templates(RegistryAccess access) throws Exception {
        StructureTemplateManager m = (StructureTemplateManager) unsafe().allocateInstance(StructureTemplateManager.class);
        Map<ResourceLocation, Optional<StructureTemplate>> repo = new java.util.concurrent.ConcurrentHashMap<>();
        put(m, StructureTemplateManager.class, "structureRepository", repo);
        put(m, StructureTemplateManager.class, "fixerUpper", DataFixers.getDataFixer());
        put(m, StructureTemplateManager.class, "blockLookup", access.lookupOrThrow(Registries.BLOCK));
        put(m, StructureTemplateManager.class, "sources", List.of());
        Path root = Path.of("../mojmap-classes/data/minecraft/structure");
        Method read = null;
        for (Method x : StructureTemplateManager.class.getDeclaredMethods())
            if (x.getName().equals("readStructure") && x.getParameterCount() == 1 && x.getParameterTypes()[0] == CompoundTag.class) read = x;
        read.setAccessible(true);
        try (var s = Files.walk(root)) {
            for (Path p : (Iterable<Path>) s.filter(q -> q.toString().endsWith(".nbt"))::iterator) {
                String id = root.relativize(p).toString().replace('\\', '/');
                CompoundTag t = NbtIo.readCompressed(p, NbtAccounter.unlimitedHeap());
                repo.put(ResourceLocation.withDefaultNamespace(id.substring(0, id.length() - 4)), Optional.of((StructureTemplate) read.invoke(m, t)));
            }
        }
        return m;
    }

    static SpigotWorldConfig config() throws Exception {
        SpigotWorldConfig c = (SpigotWorldConfig) unsafe().allocateInstance(SpigotWorldConfig.class);
        Object[] v = {"villageSeed", 10387312, "desertSeed", 14357617, "iglooSeed", 14357618, "jungleSeed", 14357619, "swampSeed", 14357620,
            "monumentSeed", 10387313, "shipwreckSeed", 165745295, "oceanSeed", 14357621, "outpostSeed", 165745296, "endCitySeed", 10387313,
            "netherSeed", 30084232, "mansionSeed", 10387319, "fossilSeed", 14357921, "portalSeed", 34222645, "ancientCitySeed", 20083232,
            "trailRuinsSeed", 83469867, "buriedTreasureSeed", 10387320, "trialChambersSeed", 94251327};
        for (int i = 0; i < v.length; i += 2)
            unsafe().putInt(c, unsafe().objectFieldOffset(SpigotWorldConfig.class.getDeclaredField((String) v[i])), (Integer) v[i + 1]);
        return c;
    }

    StructEnv(RegistryAccess access, NoiseBasedChunkGenerator gen, RandomState random, long seed, LevelHeightAccessor h) throws Exception {
        this.access = access; this.gen = gen; this.random = random; this.seed = seed; this.h = h;
        templates = templates(access);
        sets = ChunkGeneratorStructureState.createForNormal(random, seed, gen.getBiomeSource(), access.lookupOrThrow(Registries.STRUCTURE_SET), config());
    }

    /** The loop of `ChunkGenerator.createStructures` without the plugin events. */
    Map<Structure, StructureStart> starts(ChunkPos pos) {
        Map<Structure, StructureStart> out = new LinkedHashMap<>();
        for (Holder<StructureSet> set : sets.possibleStructureSets()) {
            StructurePlacement pl = set.value().placement();
            List<StructureSet.StructureSelectionEntry> list = new ArrayList<>(set.value().structures());
            if (!pl.isStructureChunk(sets, pos.x, pos.z, pl instanceof ChunkGeneratorStructureState.KeyedRandomSpreadStructurePlacement k ? k.key : null)) continue;
            if (list.size() == 1) { gen(list.get(0), pos, out); continue; }
            WorldgenRandom r = new WorldgenRandom(new LegacyRandomSource(0L));
            r.setLargeFeatureSeed(seed, pos.x, pos.z);
            int total = 0;
            for (var e : list) total += e.weight();
            while (!list.isEmpty()) {
                int n = r.nextInt(total), i = 0;
                for (var e : list) { n -= e.weight(); if (n < 0) break; i++; }
                var e = list.get(i);
                if (gen(e, pos, out)) break;
                list.remove(i);
                total -= e.weight();
            }
        }
        return out;
    }

    private boolean gen(StructureSet.StructureSelectionEntry e, ChunkPos pos, Map<Structure, StructureStart> out) {
        Structure s = e.structure().value();
        StructureStart st = s.generate(e.structure(), Level.OVERWORLD, access, gen, gen.getBiomeSource(), random, templates, seed, pos, 0, h, s.biomes()::contains);
        if (!st.isValid()) return false;
        out.put(s, st);
        return true;
    }
}
