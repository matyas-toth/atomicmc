import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.flag.FeatureFlagSet;

/** Level without feature flags: entity types are disabled, so structure code creates no mobs. */
public class NoEntities extends ServerLevel {
    public static long seed;
    public static MinecraftServer server;
    private NoEntities() { super(null, null, null, null, null, null, null, false, 0L, null, false, null, null, null, null); }
    public FeatureFlagSet enabledFeatures() { return FeatureFlagSet.of(); }
    public long getSeed() { return seed; }
    public MinecraftServer getServer() { return server; }
}
