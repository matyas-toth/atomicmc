import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.*;
import net.minecraft.world.level.pathfinder.PathComputationType;
import java.io.PrintWriter;
import java.lang.reflect.*;

/** Per-state behaviour bits and per-block implementation class / fire odds. See tools/gen_block_props.py. */
public class DumpStates2 {
    public static void main(String[] a) throws Exception { try { run(a); } catch (Throwable t) { t.printStackTrace(System.out); } System.exit(0); }
    static void run(String[] a) throws Exception {
        SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        EmptyBlockGetter g = EmptyBlockGetter.INSTANCE; BlockPos z = BlockPos.ZERO; Direction[] D = Direction.values();
        int n = Block.BLOCK_STATE_REGISTRY.size();
        try (PrintWriter o = new PrintWriter(a[0], "UTF-8")) {
            o.print("{\"bits\":[");
            for (int id = 0; id < n; id++) {
                BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id); long v = 0;
                if (s.isSolid()) v |= 1L; if (s.ignitedByLava()) v |= 2L; if (s.canBeReplaced()) v |= 4L; if (s.isRandomlyTicking()) v |= 8L;
                if (s.blocksMotion()) v |= 16L; if (s.isSolidRender()) v |= 32L;
                for (int d = 0; d < 6; d++) { if (s.isFaceSturdy(g, z, D[d], SupportType.CENTER)) v |= 1L << (6 + d); if (s.isFaceSturdy(g, z, D[d], SupportType.RIGID)) v |= 1L << (12 + d); }
                FluidState f = s.getFluidState(); if (!f.isEmpty()) { boolean lava = f.getType() == Fluids.LAVA || f.getType() == Fluids.FLOWING_LAVA; v |= (lava ? 2L : 1L) << 18; v |= ((long) f.getAmount()) << 20; if (f.isSource()) v |= 1L << 24; if (f.getValue(FlowingFluid.FALLING)) v |= 1L << 25; }
                try { if (s.isViewBlocking(g, z)) v |= 1L << 26; if (s.isSuffocating(g, z)) v |= 1L << 27; } catch (Throwable t) {}
                if (s.isPathfindable(PathComputationType.LAND)) v |= 1L << 29; if (s.isPathfindable(PathComputationType.WATER)) v |= 1L << 30; if (s.isPathfindable(PathComputationType.AIR)) v |= 1L << 31;
                if (id > 0) o.print(","); o.print(v);
            }
            o.print("],\"blocks\":[");
            Method ig = FireBlock.class.getDeclaredMethod("getIgniteOdds", BlockState.class), bu = FireBlock.class.getDeclaredMethod("getBurnOdds", BlockState.class); ig.setAccessible(true); bu.setAccessible(true);
            boolean first = true;
            for (Block b : BuiltInRegistries.BLOCK) {
                if (!first) o.print(","); first = false;
                java.util.List<String> chain = new java.util.ArrayList<>();
                for (Class<?> k = b.getClass(); k != Object.class; k = k.getSuperclass()) chain.add("\"" + (k.getSimpleName()) + "\"");
                o.print("[\"" + BuiltInRegistries.BLOCK.getKey(b).getPath() + "\",[" + String.join(",", chain) + "]," + ig.invoke(Blocks.FIRE, b.defaultBlockState()) + "," + bu.invoke(Blocks.FIRE, b.defaultBlockState()) + "," + b.getFriction() + "," + b.getSpeedFactor() + "," + b.getJumpFactor() + "," + b.getExplosionResistance() + "]");
            }
            o.println("]}");
        }
    }
}
