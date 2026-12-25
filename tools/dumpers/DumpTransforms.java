import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.BlockState;
import java.io.*;

/** Per state id (u16 LE): rotate(CLOCKWISE_90), mirror(LEFT_RIGHT), mirror(FRONT_BACK) as deltas, one table after the other. */
public class DumpTransforms {
    public static void main(String[] a) throws Exception {
        try {
            SharedConstants.tryDetectVersion();
            Bootstrap.bootStrap();
            configuration();
            int n = Block.BLOCK_STATE_REGISTRY.size();
            try (OutputStream o = new BufferedOutputStream(new FileOutputStream(a[0]))) {
                for (int k = 0; k < 3; k++) for (int i = 0; i < n; i++) {
                    BlockState s = Block.BLOCK_STATE_REGISTRY.byId(i);
                    BlockState t = k == 0 ? s.rotate(Rotation.CLOCKWISE_90) : s.mirror(k == 1 ? Mirror.LEFT_RIGHT : Mirror.FRONT_BACK);
                    int d = Block.BLOCK_STATE_REGISTRY.getId(t) - i;
                    o.write(d); o.write(d >> 8);
                }
            }
        } catch (Throwable t) { t.printStackTrace(new PrintStream(new FileOutputStream("err.txt"), true)); }
        System.exit(0);
    }

    /** Default Paper configuration without a server. */
    static void configuration() throws Exception {
        java.lang.reflect.Field gf = io.papermc.paper.configuration.GlobalConfiguration.class.getDeclaredField("instance"); gf.setAccessible(true); java.lang.reflect.Constructor<?> gc = io.papermc.paper.configuration.GlobalConfiguration.class.getDeclaredConstructor(); gc.setAccessible(true); Object cfg = gc.newInstance(); gf.set(null, cfg); for (java.lang.reflect.Field f : cfg.getClass().getFields()) { if (f.getType().getName().startsWith("io.papermc") && !java.lang.reflect.Modifier.isStatic(f.getModifiers())) { try { java.lang.reflect.Constructor<?> c = f.getType().getDeclaredConstructors()[0]; c.setAccessible(true); f.setAccessible(true); f.set(cfg, c.getParameterCount() == 0 ? c.newInstance() : c.newInstance(cfg)); } catch (Throwable t) {} } }
    }
}
