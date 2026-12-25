import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.structure.*;

import java.io.*;
import java.util.*;

/**
 * Structure layout reference. Args: dim seed cx cz n out. For every chunk of the n x n square writes
 * one `S` line per start and one `P` line per piece.
 */
public class DumpStarts {
    public static void main(String[] args) throws Exception {
        try { run(args); } catch (Throwable t) { t.printStackTrace(new PrintStream(new FileOutputStream(args[5] + ".err"), true)); }
        System.exit(0);
    }

    static String box(BoundingBox b) { return b.minX() + " " + b.minY() + " " + b.minZ() + " " + b.maxX() + " " + b.maxY() + " " + b.maxZ(); }

    static void run(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        RegistryAccess access = DumpTerrain.registries();
        String dim = args[0];
        long seed = Long.parseLong(args[1]);
        int x0 = Integer.parseInt(args[2]), z0 = Integer.parseInt(args[3]), n = Integer.parseInt(args[4]);
        ResourceKey<NoiseGeneratorSettings> key = dim.equals("overworld") ? NoiseGeneratorSettings.OVERWORLD : dim.equals("nether") ? NoiseGeneratorSettings.NETHER : NoiseGeneratorSettings.END;
        Holder<NoiseGeneratorSettings> settings = access.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key);
        BiomeSource source = dim.equals("end") ? TheEndBiomeSource.create(access.lookupOrThrow(Registries.BIOME))
            : MultiNoiseBiomeSource.createFromPreset(access.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST)
                .getOrThrow(dim.equals("overworld") ? MultiNoiseBiomeSourceParameterLists.OVERWORLD : MultiNoiseBiomeSourceParameterLists.NETHER));
        NoiseBasedChunkGenerator gen = new NoiseBasedChunkGenerator(source, settings);
        RandomState state = RandomState.create(settings.value(), access.lookupOrThrow(Registries.NOISE), seed);
        LevelHeightAccessor h = dim.equals("overworld") ? LevelHeightAccessor.create(-64, 384) : LevelHeightAccessor.create(0, 256);
        StructEnv env = new StructEnv(access, gen, state, seed, h);
        Registry<Structure> reg = access.lookupOrThrow(Registries.STRUCTURE);
        try (PrintWriter out = new PrintWriter(args[5])) {
            for (int x = x0; x < x0 + n; x++) for (int z = z0; z < z0 + n; z++)
                for (var e : env.starts(new ChunkPos(x, z)).entrySet()) {
                    out.println("S " + x + " " + z + " " + reg.getKey(e.getKey()).getPath() + " " + box(e.getValue().getBoundingBox()));
                    for (StructurePiece p : e.getValue().getPieces()) out.println("P " + box(p.getBoundingBox()) + " " + p.getClass().getSimpleName());
                }
        }
    }
}
