import it.unimi.dsi.fastutil.objects.ObjectArrayList;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.RegistryLayer;
import net.minecraft.server.packs.*;
import net.minecraft.server.packs.repository.*;
import net.minecraft.server.packs.resources.*;
import net.minecraft.tags.TagLoader;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.blending.Blender;
import net.minecraft.world.level.levelgen.carver.*;

import java.io.*;
import java.util.*;

/**
 * Terrain reference: for a square of chunks writes, per chunk, cx, cz, then the block state ids
 * (u16 LE, [y][z][x]) after the noise, surface and carver stages, then the quart biome names.
 * Args: dim(overworld|nether|end) seed cx cz n out
 */
public class DumpTerrain {
    public static void main(String[] args) throws Exception {
        try { run(args); } catch (Throwable t) { t.printStackTrace(new PrintStream(new FileOutputStream("err.txt"), true)); }
        System.exit(0);
    }

    static RegistryAccess registries() throws Exception {
        PackRepository repo = ServerPacksSource.createVanillaTrustedRepository();
        repo.reload();
        List<PackResources> packs = new ArrayList<>();
        for (Pack p : repo.getAvailablePacks()) if (p.getId().equals("vanilla")) packs.add(p.open());
        MultiPackResourceManager rm = new MultiPackResourceManager(PackType.SERVER_DATA, packs);
        LayeredRegistryAccess<RegistryLayer> layers = RegistryLayer.createRegistryAccess();
        List<Registry.PendingTags<?>> pending = TagLoader.loadTagsForExistingRegistries(rm, layers.getLayer(RegistryLayer.STATIC));
        List<HolderLookup.RegistryLookup<?>> lookups = TagLoader.buildUpdatedLookups(layers.getAccessForLoading(RegistryLayer.WORLDGEN), pending);
        RegistryAccess.Frozen worldgen = RegistryDataLoader.load(rm, lookups, RegistryDataLoader.WORLDGEN_REGISTRIES);
        pending.forEach(Registry.PendingTags::apply);
        return layers.replaceFrom(RegistryLayer.WORLDGEN, worldgen).compositeAccess();
    }

    static void dump(DataOutputStream out, ProtoChunk c) throws IOException {
        byte[] b = new byte[c.getHeight() * 256 * 2];
        int i = 0;
        BlockPos.MutableBlockPos p = new BlockPos.MutableBlockPos();
        for (int y = c.getMinY(); y < c.getMinY() + c.getHeight(); y++)
            for (int z = 0; z < 16; z++)
                for (int x = 0; x < 16; x++) {
                    int id = Block.BLOCK_STATE_REGISTRY.getId(c.getBlockState(p.set(c.getPos().getMinBlockX() + x, y, c.getPos().getMinBlockZ() + z)));
                    b[i++] = (byte) id;
                    b[i++] = (byte) (id >> 8);
                }
        out.write(b);
    }

    static void run(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        RegistryAccess access = registries();
        String dim = args[0];
        long seed = Long.parseLong(args[1]);
        int cx0 = Integer.parseInt(args[2]), cz0 = Integer.parseInt(args[3]), n = Integer.parseInt(args[4]);
        ResourceKey<NoiseGeneratorSettings> key = dim.equals("overworld") ? NoiseGeneratorSettings.OVERWORLD : dim.equals("nether") ? NoiseGeneratorSettings.NETHER : NoiseGeneratorSettings.END;
        Holder<NoiseGeneratorSettings> settings = access.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key);
        HolderGetter<Biome> biomes = access.lookupOrThrow(Registries.BIOME);
        BiomeSource source = dim.equals("end") ? TheEndBiomeSource.create(biomes)
            : MultiNoiseBiomeSource.createFromPreset(access.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST)
                .getOrThrow(dim.equals("overworld") ? MultiNoiseBiomeSourceParameterLists.OVERWORLD : MultiNoiseBiomeSourceParameterLists.NETHER));
        NoiseBasedChunkGenerator gen = new NoiseBasedChunkGenerator(source, settings);
        RandomState state = RandomState.create(settings.value(), access.lookupOrThrow(Registries.NOISE), seed);
        LevelHeightAccessor h = dim.equals("overworld") ? LevelHeightAccessor.create(-64, 384) : LevelHeightAccessor.create(0, 256);
        Registry<Biome> biomeRegistry = access.lookupOrThrow(Registries.BIOME);
        int sea = settings.value().seaLevel();
        Aquifer.FluidStatus lava = new Aquifer.FluidStatus(-54, Blocks.LAVA.defaultBlockState());
        Aquifer.FluidStatus fluid = new Aquifer.FluidStatus(sea, settings.value().defaultFluid());
        Aquifer.FluidPicker picker = (x, y, z) -> y < Math.min(-54, sea) ? lava : fluid;
        int q0 = h.getMinY() >> 2, q1 = (h.getMaxY()) >> 2;
        BiomeManager clamped = new BiomeManager((x, y, z) -> source.getNoiseBiome(x, Math.max(q0, Math.min(q1, y)), z, state.sampler()), BiomeManager.obfuscateSeed(seed));
        BiomeManager free = new BiomeManager((x, y, z) -> source.getNoiseBiome(x, y, z, state.sampler()), BiomeManager.obfuscateSeed(seed));
        try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(args[5])))) {
            for (int cx = cx0; cx < cx0 + n; cx++) for (int cz = cz0; cz < cz0 + n; cz++) {
                ChunkPos pos = new ChunkPos(cx, cz);
                ProtoChunk chunk = new ProtoChunk(pos, UpgradeData.EMPTY, h, biomeRegistry, null);
                NoiseChunk nc = chunk.getOrCreateNoiseChunk(c -> NoiseChunk.forChunk(c, state,
                    new Beardifier(new ObjectArrayList<Beardifier.Rigid>().iterator(), new ObjectArrayList<net.minecraft.world.level.levelgen.structure.pools.JigsawJunction>().iterator()),
                    settings.value(), picker, Blender.empty()));
                chunk.fillBiomesFromNoise(source, state.sampler());
                chunk.setPersistedStatus(net.minecraft.world.level.chunk.status.ChunkStatus.BIOMES);
                gen.fillFromNoise(Blender.empty(), state, null, chunk).get();
                out.writeInt(cx);
                out.writeInt(cz);
                dump(out, chunk);
                WorldGenerationContext ctx = new WorldGenerationContext(gen, h);
                gen.buildSurface(chunk, ctx, state, null, clamped, biomeRegistry, Blender.empty());
                dump(out, chunk);
                carve(gen, access, h, nc, state, settings.value(), source, free, chunk, seed);
                dump(out, chunk);
                for (int y = q0; y <= q1; y++) for (int z = 0; z < 4; z++) for (int x = 0; x < 4; x++)
                    out.writeUTF(chunk.getNoiseBiome(cx * 4 + x, y, cz * 4 + z).unwrapKey().get().location().getPath());
            }
        }
        System.out.println("done");
    }

    static void carve(NoiseBasedChunkGenerator gen, RegistryAccess access, LevelHeightAccessor h, NoiseChunk nc, RandomState state,
                      NoiseGeneratorSettings settings, BiomeSource source, BiomeManager biomes, ProtoChunk chunk, long seed) {
        CarvingContext ctx = new CarvingContext(gen, access, h, nc, state, settings.surfaceRule(), null);
        WorldgenRandom r = new WorldgenRandom(new LegacyRandomSource(0L));
        CarvingMask mask = chunk.getOrCreateCarvingMask();
        ChunkPos pos = chunk.getPos();
        for (int i = -8; i <= 8; i++) for (int k = -8; k <= 8; k++) {
            ChunkPos p = new ChunkPos(pos.x + i, pos.z + k);
            Holder<Biome> b = source.getNoiseBiome(QuartPos.fromBlock(p.getMinBlockX()), 0, QuartPos.fromBlock(p.getMinBlockZ()), state.sampler());
            int n = 0;
            for (Holder<ConfiguredWorldCarver<?>> c : b.value().getGenerationSettings().getCarvers()) {
                r.setLargeFeatureSeed(seed + n, p.x, p.z);
                if (c.value().isStartChunk(r)) c.value().carve(ctx, chunk, biomes::getBiome, r, nc.aquifer(), p, mask);
                n++;
            }
        }
    }
}
