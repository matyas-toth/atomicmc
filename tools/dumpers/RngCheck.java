import net.minecraft.world.level.levelgen.*;

/** Reference values for crates/atomic-world/src/worldgen/random.rs tests. */
public class RngCheck {
    public static void main(String[] a) {
        StringBuilder o = new StringBuilder();
        for (int k = 0; k < 2; k++) {
            WorldgenRandom r = new WorldgenRandom(k == 0 ? new LegacyRandomSource(5L) : new XoroshiroRandomSource(5L));
            long d = r.setDecorationSeed(-123456789L, -160, 32);
            o.append(d).append("|");
            r.setFeatureSeed(d, 7, 3);
            o.append(r.nextInt(17)).append(" ").append(r.nextInt(16)).append(" ").append(r.nextLong()).append(" ");
            o.append(r.nextDouble()).append(" ").append(r.nextFloat()).append(" ").append(r.nextGaussian()).append(" ").append(r.nextBoolean()).append("|");
        }
        XoroshiroRandomSource x = new XoroshiroRandomSource(99L);
        o.append(x.nextInt(1000)).append(" ").append(x.nextDouble()).append(" ").append(x.nextFloat()).append(" ").append(x.nextGaussian()).append(" ");
        o.append(x.forkPositional().at(900, -5, -7000).nextLong()).append(" ");
        o.append(x.forkPositional().fromHashOf("minecraft:offset").nextLong());
        System.out.println(o);
    }
}
