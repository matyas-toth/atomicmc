import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.levelgen.placement.PlacedFeature;
import java.io.*;
import java.util.*;

/** Placed feature names per step in global index order: `<source> <step> name,name,..`. */
public class DumpFeatureOrder {
    public static void main(String[] a) throws Exception {
        try (PrintWriter o = new PrintWriter(a[0])) {
            SharedConstants.tryDetectVersion();
            Bootstrap.bootStrap();
            RegistryAccess access = DumpTerrain.registries();
            Registry<PlacedFeature> reg = access.lookupOrThrow(Registries.PLACED_FEATURE);
            for (String dim : new String[]{"overworld", "nether", "end"}) {
                BiomeSource s = dim.equals("end") ? TheEndBiomeSource.create(access.lookupOrThrow(Registries.BIOME))
                    : MultiNoiseBiomeSource.createFromPreset(access.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST)
                        .getOrThrow(dim.equals("overworld") ? MultiNoiseBiomeSourceParameterLists.OVERWORLD : MultiNoiseBiomeSourceParameterLists.NETHER));
                List<Holder<Biome>> biomes = List.copyOf(s.possibleBiomes());
                StringBuilder b = new StringBuilder();
                for (Holder<Biome> h : biomes) b.append(h.unwrapKey().get().location().getPath()).append(',');
                o.println(dim + " biomes " + b);
                List<FeatureSorter.StepFeatureData> l = FeatureSorter.buildFeaturesPerStep(biomes, h -> h.value().getGenerationSettings().features(), true);
                for (int i = 0; i < l.size(); i++) {
                    b = new StringBuilder();
                    for (PlacedFeature f : l.get(i).features()) b.append(reg.getKey(f).getPath()).append(',');
                    o.println(dim + " " + i + " " + b);
                }
            }
        } catch (Throwable t) { t.printStackTrace(new PrintStream(new FileOutputStream("err.txt"), true)); }
        System.exit(0);
    }
}
