import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.SupportType;
import net.minecraft.world.level.block.state.BlockState;

import java.io.PrintWriter;

/**
 * Per-state block properties used by block updates and pistons, indexed by global state id:
 * bits 0-2 PushReaction ordinal (NORMAL, DESTROY, BLOCK, IGNORE, PUSH_ONLY),
 * bit 3 hasBlockEntity, bits 4-9 isFaceSturdy(FULL) for Direction.values() (D,U,N,S,W,E),
 * bit 10 isFaceSturdy(UP, CENTER), bit 11 isFaceSturdy(UP, RIGID),
 * bit 14 destroySpeed == -1 (unbreakable).
 */
public class DumpBlockProps {
    public static void main(String[] args) throws Exception {
        try { run(args); } catch (Throwable t) { t.printStackTrace(System.out); System.out.flush(); }
        System.exit(0);
    }

    static void run(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        int n = Block.BLOCK_STATE_REGISTRY.size();
        try (PrintWriter out = new PrintWriter(args[0], "UTF-8")) {
            out.print("{\"props\":[");
            for (int id = 0; id < n; id++) {
                BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id);
                int v = 0;
                // getPistonPushReaction with Paper's default unsupported-settings
                // (allowPermanentBlockBreakExploits=false): destroyable ? pushReaction : BLOCK
                java.lang.reflect.Field pr = net.minecraft.world.level.block.state.BlockBehaviour.BlockStateBase.class.getDeclaredField("pushReaction");
                pr.setAccessible(true);
                Block b = s.getBlock();
                net.minecraft.world.level.block.Block[] fixed = {
                    net.minecraft.world.level.block.Blocks.BARRIER, net.minecraft.world.level.block.Blocks.BEDROCK,
                    net.minecraft.world.level.block.Blocks.END_PORTAL_FRAME, net.minecraft.world.level.block.Blocks.END_PORTAL,
                    net.minecraft.world.level.block.Blocks.END_GATEWAY, net.minecraft.world.level.block.Blocks.COMMAND_BLOCK,
                    net.minecraft.world.level.block.Blocks.REPEATING_COMMAND_BLOCK, net.minecraft.world.level.block.Blocks.CHAIN_COMMAND_BLOCK,
                    net.minecraft.world.level.block.Blocks.STRUCTURE_BLOCK, net.minecraft.world.level.block.Blocks.JIGSAW };
                boolean destroyable = true;
                for (Block f : fixed) if (b == f) destroyable = false;
                v = destroyable ? (((net.minecraft.world.level.material.PushReaction) pr.get(s)).ordinal() & 7) : 2;
                if (s.hasBlockEntity()) v |= 1 << 3;
                Direction[] dirs = Direction.values();
                for (int d = 0; d < dirs.length; d++) {
                    if (s.isFaceSturdy(EmptyBlockGetter.INSTANCE, BlockPos.ZERO, dirs[d], SupportType.FULL)) v |= 1 << (4 + d);
                }
                if (s.isFaceSturdy(EmptyBlockGetter.INSTANCE, BlockPos.ZERO, Direction.UP, SupportType.CENTER)) v |= 1 << 10;
                if (s.isFaceSturdy(EmptyBlockGetter.INSTANCE, BlockPos.ZERO, Direction.UP, SupportType.RIGID)) v |= 1 << 11;
                if (s.isCollisionShapeFullBlock(EmptyBlockGetter.INSTANCE, BlockPos.ZERO)) v |= 1 << 12;
                try { if (s.getDestroySpeed(EmptyBlockGetter.INSTANCE, BlockPos.ZERO) == -1.0F) v |= 1 << 14; } catch (Throwable t) { if (id < 3) System.err.println("speed " + t); }
                if (id > 0) out.print(",");
                out.print(v);
            }
            out.print("],\"instrument\":[");
            for (int id = 0; id < n; id++) {
                BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id);
                if (id > 0) out.print(",");
                out.print(s.instrument().ordinal());
            }
            out.print("],\"instrument_names\":[");
            net.minecraft.world.level.block.state.properties.NoteBlockInstrument[] ins = net.minecraft.world.level.block.state.properties.NoteBlockInstrument.values();
            for (int i = 0; i < ins.length; i++) {
                if (i > 0) out.print(",");
                out.print("[\"" + ins[i].getSerializedName() + "\"," + (ins[i].worksAboveNoteBlock() ? 1 : 0) + "]");
            }
            out.println("]}");
        }
        System.exit(0);
    }
}
