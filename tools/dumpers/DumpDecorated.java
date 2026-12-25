import it.unimi.dsi.fastutil.objects.ObjectArrayList;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.blending.Blender;
import net.minecraft.world.level.levelgen.placement.PlacedFeature;
import net.minecraft.world.level.levelgen.structure.*;
import net.minecraft.world.level.levelgen.structure.pools.*;

import java.io.*;
import java.lang.reflect.*;
import java.util.*;

/**
 * Decoration reference with a known order: carves (n+2)^2 chunks, decorates the inner n^2 chunks
 * x major on one thread, then dumps all of them (same format as tools/dev/paper_region.py).
 * Args: dim(overworld|nether|end) seed cx cz n out [structures]
 * With a seventh argument structures generate too (needs shadow_structures.py output).
 */
public class DumpDecorated implements InvocationHandler {
    static RegistryAccess access;
    static NoiseBasedChunkGenerator gen;
    static RandomState state;
    static long seed;
    static LevelHeightAccessor h;
    static final Map<Long, ProtoChunk> chunks = new HashMap<>();
    static BiomeManager biomes;
    static int cx, cz;
    static RandomSource random;
    static WorldGenLevel level;
    static Set<String> unknown = new TreeSet<>();

    public static void main(String[] args) throws Exception {
        try { run(args); } catch (Throwable t) { t.printStackTrace(new PrintStream(new FileOutputStream("err.txt"), true)); }
        System.exit(0);
    }

    static ProtoChunk chunk(int x, int z) { return chunks.get(ChunkPos.asLong(x, z)); }

    public Object invoke(Object proxy, Method m, Object[] a) throws Throwable {
        String n = m.getName();
        int argc = a == null ? 0 : a.length;
        switch (n) {
            case "getBlockState": { BlockPos p = (BlockPos) a[0]; return chunk(p.getX() >> 4, p.getZ() >> 4).getBlockState(p); }
            case "getFluidState": { BlockPos p = (BlockPos) a[0]; return chunk(p.getX() >> 4, p.getZ() >> 4).getBlockState(p).getFluidState(); }
            case "isStateAtPosition": { BlockPos p = (BlockPos) a[0]; return ((java.util.function.Predicate<BlockState>) a[1]).test(chunk(p.getX() >> 4, p.getZ() >> 4).getBlockState(p)); }
            case "isFluidAtPosition": { BlockPos p = (BlockPos) a[0]; return ((java.util.function.Predicate<net.minecraft.world.level.material.FluidState>) a[1]).test(chunk(p.getX() >> 4, p.getZ() >> 4).getBlockState(p).getFluidState()); }
            case "ensureCanWrite": { BlockPos p = (BlockPos) a[0]; return Math.abs((p.getX() >> 4) - cx) <= 1 && Math.abs((p.getZ() >> 4) - cz) <= 1; }
            case "setBlock": {
                BlockPos p = (BlockPos) a[0];
                if (Math.abs((p.getX() >> 4) - cx) > 1 || Math.abs((p.getZ() >> 4) - cz) > 1) return false;
                ProtoChunk c = chunk(p.getX() >> 4, p.getZ() >> 4);
                BlockState s = (BlockState) a[1];
                if (WATCH != null && WATCH.equals(p.getX() + "," + p.getY() + "," + p.getZ())) new Throwable("write " + s + " from chunk " + cx + "," + cz + " " + feature).printStackTrace(watchLog);
                if (TRACE != null && TRACE.equals(cx + "," + cz + " " + feature)) watchLog.println(p.getX() + "," + p.getY() + "," + p.getZ() + " " + s);
                BlockState old = c.setBlockState(p, s, (Integer) a[2]);
                if (s.hasBlockEntity()) {
                    BlockEntity be = ((net.minecraft.world.level.block.EntityBlock) s.getBlock()).newBlockEntity(p, s);
                    if (be != null) c.setBlockEntity(be);
                } else if (old != null && old.hasBlockEntity()) c.removeBlockEntity(p);
                return true;
            }
            case "removeBlock": case "destroyBlock": { BlockPos p = (BlockPos) a[0]; chunk(p.getX() >> 4, p.getZ() >> 4).setBlockState(p, Blocks.AIR.defaultBlockState(), 3); return true; }
            case "getBlockEntity": if (argc == 1) { BlockPos p = (BlockPos) a[0]; return chunk(p.getX() >> 4, p.getZ() >> 4).getBlockEntity(p); } break;
            case "getHeight": if (argc == 3) { int x = (Integer) a[1], z = (Integer) a[2]; return chunk(x >> 4, z >> 4).getHeight((Heightmap.Types) a[0], x & 15, z & 15) + 1; } return h.getHeight();
            case "getMinY": return h.getMinY();
            case "getSeaLevel": return gen.getSeaLevel();
            case "getSeed": return seed;
            case "getEntities": case "getEntitiesOfClass": case "players": return List.of();
            case "enabledFeatures": return net.minecraft.world.flag.FeatureFlags.REGISTRY.allFlags();
            case "dimensionType": return access.lookupOrThrow(Registries.DIMENSION_TYPE).getOrThrow(h.getHeight() == 384 ? net.minecraft.world.level.dimension.BuiltinDimensionTypes.OVERWORLD : gen.getSeaLevel() == 32 ? net.minecraft.world.level.dimension.BuiltinDimensionTypes.NETHER : net.minecraft.world.level.dimension.BuiltinDimensionTypes.END).value();
            case "getRandom": return random;
            case "registryAccess": return access;
            case "getBiomeManager": return biomes;
            case "getChunk": if (a[0] instanceof BlockPos p) return chunk(p.getX() >> 4, p.getZ() >> 4); return chunk((Integer) a[0], (Integer) a[1]);
            case "scheduleTick": case "addFreshEntity": case "levelEvent": case "playSound": case "gameEvent": case "setCurrentlyGenerating": case "neighborShapeChanged": case "updateNeighborsAt": return m.getReturnType() == boolean.class ? true : null;
            case "getBrightness": return a[0] == LightLayer.SKY && h.getHeight() == 384 ? 15 : 0;
            case "getRawBrightness": return h.getHeight() == 384 ? 15 : 0;
            case "getLevel": return noEntities;
            case "getMinecraftWorld": case "getServer": return null;
            case "isClientSide": return false;
            case "getUncachedNoiseBiome": case "getNoiseBiome": return chunk((Integer) a[0] >> 2, (Integer) a[2] >> 2).getNoiseBiome((Integer) a[0], (Integer) a[1], (Integer) a[2]);
            case "hashCode": return 1;
            case "equals": return proxy == a[0];
            case "toString": return "level";
        }
        if (m.isDefault()) return InvocationHandler.invokeDefault(proxy, m, a);
        unknown.add(m.toString());
        throw new UnsupportedOperationException(m.toString());
    }

    static StructEnv env;
    static final Map<Long, Map<Structure, StructureStart>> starts = new HashMap<>();
    static net.minecraft.world.level.Level noEntities;

    /** `createReferences`, iterated like the stored LongOpenHashSets. */
    static Map<Structure, List<StructureStart>> references(int x, int z) {
        Map<Structure, it.unimi.dsi.fastutil.longs.LongOpenHashSet> refs = new LinkedHashMap<>();
        Map<Structure, List<StructureStart>> out = new HashMap<>();
        if (env == null) return out;
        for (int i = x - 8; i <= x + 8; i++) for (int k = z - 8; k <= z + 8; k++)
            for (var e : starts.computeIfAbsent(ChunkPos.asLong(i, k), l -> env.starts(new ChunkPos(l))).entrySet())
                if (e.getValue().getBoundingBox().intersects(x * 16, z * 16, x * 16 + 15, z * 16 + 15))
                    refs.computeIfAbsent(e.getKey(), s -> new it.unimi.dsi.fastutil.longs.LongOpenHashSet()).add(ChunkPos.asLong(i, k));
        for (var e : refs.entrySet()) {
            List<StructureStart> l = new ArrayList<>();
            for (long c : e.getValue()) l.add(starts.get(c).get(e.getKey()));
            out.put(e.getKey(), l);
        }
        return out;
    }

    static Beardifier beard(int x, int z) {
        ObjectArrayList<Beardifier.Rigid> rigid = new ObjectArrayList<>();
        ObjectArrayList<JigsawJunction> junctions = new ObjectArrayList<>();
        int bx = x * 16, bz = z * 16;
        if (env != null) for (Structure st : access.lookupOrThrow(Registries.STRUCTURE)) for (StructureStart s : references(x, z).getOrDefault(st, List.of())) {
            TerrainAdjustment a = st.terrainAdaptation();
            if (a == TerrainAdjustment.NONE) continue;
            for (StructurePiece p : s.getPieces()) {
                if (!p.isCloseToChunk(new ChunkPos(x, z), 12)) continue;
                if (p instanceof PoolElementStructurePiece q) {
                    if (q.getElement().getProjection() == StructureTemplatePool.Projection.RIGID) rigid.add(new Beardifier.Rigid(q.getBoundingBox(), a, q.getGroundLevelDelta()));
                    for (JigsawJunction j : q.getJunctions())
                        if (j.getSourceX() > bx - 12 && j.getSourceZ() > bz - 12 && j.getSourceX() < bx + 27 && j.getSourceZ() < bz + 27) junctions.add(j);
                } else rigid.add(new Beardifier.Rigid(p.getBoundingBox(), a, 0));
            }
        }
        return new Beardifier(rigid.iterator(), junctions.iterator());
    }

    /** `cx,cz minecraft:feature`: log every write of one feature or structure. */
    static final String TRACE = System.getenv("TRACE");
    static final String WATCH = System.getenv("WATCH");
    static String feature;
    static PrintWriter watchLog;

    static void run(String[] args) throws Exception {
        watchLog = new PrintWriter(new FileWriter(args[5] + ".watch"), true);
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        DumpTransforms.configuration();
        access = DumpTerrain.registries();
        String dim = args[0];
        seed = Long.parseLong(args[1]);
        int x0 = Integer.parseInt(args[2]), z0 = Integer.parseInt(args[3]), n = Integer.parseInt(args[4]);
        ResourceKey<NoiseGeneratorSettings> key = dim.equals("overworld") ? NoiseGeneratorSettings.OVERWORLD : dim.equals("nether") ? NoiseGeneratorSettings.NETHER : NoiseGeneratorSettings.END;
        Holder<NoiseGeneratorSettings> settings = access.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(key);
        HolderGetter<Biome> reg = access.lookupOrThrow(Registries.BIOME);
        BiomeSource source = dim.equals("end") ? TheEndBiomeSource.create(reg)
            : MultiNoiseBiomeSource.createFromPreset(access.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST)
                .getOrThrow(dim.equals("overworld") ? MultiNoiseBiomeSourceParameterLists.OVERWORLD : MultiNoiseBiomeSourceParameterLists.NETHER));
        gen = new NoiseBasedChunkGenerator(source, settings);
        state = RandomState.create(settings.value(), access.lookupOrThrow(Registries.NOISE), seed);
        h = dim.equals("overworld") ? LevelHeightAccessor.create(-64, 384) : LevelHeightAccessor.create(0, 256);
        Registry<Biome> biomeRegistry = access.lookupOrThrow(Registries.BIOME);
        if (args.length > 6) {
            env = new StructEnv(access, gen, state, seed, h);
            noEntities = (net.minecraft.world.level.Level) StructEnv.unsafe().allocateInstance(Class.forName("NoEntities"));
            NoEntities.seed = seed;
            NoEntities.server = (net.minecraft.server.MinecraftServer) StructEnv.unsafe().allocateInstance(net.minecraft.server.dedicated.DedicatedServer.class);
            StructEnv.put(NoEntities.server, net.minecraft.server.MinecraftServer.class, "structureTemplateManager", env.templates);
        }
        Map<Integer, List<Structure>> perStep = access.lookupOrThrow(Registries.STRUCTURE).stream().collect(java.util.stream.Collectors.groupingBy(s -> s.step().ordinal()));
        int sea = settings.value().seaLevel();
        Aquifer.FluidStatus lava = new Aquifer.FluidStatus(-54, Blocks.LAVA.defaultBlockState());
        Aquifer.FluidStatus fluid = new Aquifer.FluidStatus(sea, settings.value().defaultFluid());
        Aquifer.FluidPicker picker = (x, y, z) -> y < Math.min(-54, sea) ? lava : fluid;
        // Stored biomes for the zoomed lookups, as in a real region.
        for (int x = x0 - 2; x <= x0 + n + 1; x++) for (int z = z0 - 2; z <= z0 + n + 1; z++) {
            ProtoChunk c = new ProtoChunk(new ChunkPos(x, z), UpgradeData.EMPTY, h, biomeRegistry, null);
            c.fillBiomesFromNoise(source, state.sampler());
            c.setPersistedStatus(net.minecraft.world.level.chunk.status.ChunkStatus.BIOMES);
            chunks.put(ChunkPos.asLong(x, z), c);
        }
        biomes = new BiomeManager((x, y, z) -> chunk(x >> 2, z >> 2).getNoiseBiome(x, y, z), BiomeManager.obfuscateSeed(seed));
        BiomeManager free = new BiomeManager((x, y, z) -> source.getNoiseBiome(x, y, z, state.sampler()), BiomeManager.obfuscateSeed(seed));
        for (int x = x0 - 1; x <= x0 + n; x++) for (int z = z0 - 1; z <= z0 + n; z++) {
            ProtoChunk c = chunk(x, z);
            NoiseChunk nc = c.getOrCreateNoiseChunk(q -> NoiseChunk.forChunk(q, state,
                beard(c.getPos().x, c.getPos().z),
                settings.value(), picker, Blender.empty()));
            c.setPersistedStatus(net.minecraft.world.level.chunk.status.ChunkStatus.BIOMES);
            gen.fillFromNoise(Blender.empty(), state, null, c).get();
            gen.buildSurface(c, new WorldGenerationContext(gen, h), state, null, biomes, biomeRegistry, Blender.empty());
            DumpTerrain.carve(gen, access, h, nc, state, settings.value(), source, free, c, seed);
            c.setPersistedStatus(net.minecraft.world.level.chunk.status.ChunkStatus.CARVERS);
            Heightmap.primeHeightmaps(c, EnumSet.of(Heightmap.Types.MOTION_BLOCKING, Heightmap.Types.MOTION_BLOCKING_NO_LEAVES, Heightmap.Types.OCEAN_FLOOR, Heightmap.Types.WORLD_SURFACE));
        }
        level = (WorldGenLevel) Proxy.newProxyInstance(DumpDecorated.class.getClassLoader(), new Class<?>[]{WorldGenLevel.class}, new DumpDecorated());
        List<FeatureSorter.StepFeatureData> order = FeatureSorter.buildFeaturesPerStep(List.copyOf(source.possibleBiomes()), b -> b.value().getGenerationSettings().features(), true);
        PrintWriter log = new PrintWriter(args[5] + ".log");
        Registry<PlacedFeature> pf = access.lookupOrThrow(Registries.PLACED_FEATURE);
        for (int x = x0; x < x0 + n; x++) for (int z = z0; z < z0 + n; z++) {
            cx = x; cz = z;
            random = state.getOrCreateRandomFactory(ResourceLocation.withDefaultNamespace("worldgen_region_random")).at(new ChunkPos(x, z).getWorldPosition());
            BlockPos origin = new BlockPos(x * 16, h.getMinY(), z * 16);
            WorldgenRandom r = new WorldgenRandom(new XoroshiroRandomSource(0L));
            long l = r.setDecorationSeed(seed, origin.getX(), origin.getZ());
            Set<Holder<Biome>> present = new HashSet<>();
            for (int i = -1; i <= 1; i++) for (int k = -1; k <= 1; k++)
                for (LevelChunkSection s : chunk(x + i, z + k).getSections()) s.getBiomes().getAll(present::add);
            Map<Structure, List<StructureStart>> refs = references(x, z);
            for (int step = 0; step < 11; step++) {
                int index = 0;
                for (Structure st : perStep.getOrDefault(step, List.of())) {
                    r.setFeatureSeed(l, index++, step);
                    feature = String.valueOf(access.lookupOrThrow(Registries.STRUCTURE).getKey(st));
                    for (StructureStart s : refs.getOrDefault(st, List.of())) {
                        net.minecraft.world.level.levelgen.structure.BoundingBox box = new net.minecraft.world.level.levelgen.structure.BoundingBox(x * 16, h.getMinY() + 1, z * 16, x * 16 + 15, h.getMaxY(), z * 16 + 15);
                        net.minecraft.world.level.levelgen.structure.BoundingBox first = s.getPieces().get(0).getBoundingBox();
                        BlockPos pivot = new BlockPos(first.getCenter().getX(), first.minY(), first.getCenter().getZ());
                        try {
                            for (StructurePiece p : s.getPieces().stream().filter(p -> p.getBoundingBox().intersects(box)).toList())
                                p.postProcess(level, null, gen, r, box, new ChunkPos(x, z), pivot);
                            st.afterPlace(level, null, gen, r, box, new ChunkPos(x, z), new net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer(s.getPieces()));
                        } catch (Throwable t) { log.println(x + "," + z + " " + feature + " " + t); t.printStackTrace(log); }
                    }
                }
                if (step >= order.size()) continue;
                TreeSet<Integer> ids = new TreeSet<>();
                for (Holder<Biome> b : present) {
                    List<HolderSet<PlacedFeature>> fs = b.value().getGenerationSettings().features();
                    if (step < fs.size()) for (Holder<PlacedFeature> f : fs.get(step)) ids.add(order.get(step).indexMapping().applyAsInt(f.value()));
                }
                for (int id : ids) {
                    PlacedFeature f = order.get(step).features().get(id);
                    r.setFeatureSeed(l, id, step);
                    feature = String.valueOf(pf.getKey(f));
                    try { f.placeWithBiomeCheck(level, gen, r, origin); }
                    catch (Throwable t) { log.println(x + "," + z + " " + pf.getKey(f) + " " + t); if (log.checkError()) {} t.printStackTrace(log); }
                }
            }
        }
        for (String u : unknown) log.println("unknown " + u);
        log.close();
        try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(args[5])))) {
            for (int x = x0; x < x0 + n; x++) for (int z = z0; z < z0 + n; z++) {
                ProtoChunk c = chunk(x, z);
                out.writeInt(x);
                out.writeInt(z);
                DumpTerrain.dump(out, c);
                for (int y = h.getMinY() >> 2; y <= h.getMaxY() >> 2; y++) for (int qz = 0; qz < 4; qz++) for (int qx = 0; qx < 4; qx++)
                    out.writeUTF(c.getNoiseBiome(x * 4 + qx, y, z * 4 + qz).unwrapKey().get().location().getPath());
            }
        }
    }
}
