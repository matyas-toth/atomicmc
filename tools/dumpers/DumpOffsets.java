import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;

import java.util.List;

/**
 * Print every block that is drawn at an offset that depends on its position, whether its collision and
 * outline shapes follow, and the offset and shapes at a few positions.
 */
public class DumpOffsets {
    static final BlockPos[] AT = {
        BlockPos.ZERO, new BlockPos(-1238, 132, 3328), new BlockPos(-1237, 132, 3328), new BlockPos(7, -60, -9), new BlockPos(1000003, 5, -2000001),
    };

    static List<AABB> boxes(BlockState s, BlockPos p, boolean collision) {
        VoxelShape v = collision ? s.getCollisionShape(EmptyBlockGetter.INSTANCE, p) : s.getShape(EmptyBlockGetter.INSTANCE, p);
        return v.toAabbs();
    }

    static boolean moves(Block b, boolean collision) {
        for (BlockState s : b.getStateDefinition().getPossibleStates()) {
            for (BlockPos p : AT) {
                if (!boxes(s, p, collision).equals(boxes(s, BlockPos.ZERO, collision))) return true;
            }
        }
        return false;
    }

    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (Block b : BuiltInRegistries.BLOCK) {
            boolean collision = moves(b, true), outline = moves(b, false);
            if (!b.defaultBlockState().hasOffsetFunction() && !collision && !outline) continue;
            System.out.println("BLOCK " + BuiltInRegistries.BLOCK.getKey(b).getPath() + " collision=" + collision + " outline=" + outline);
            for (BlockPos p : AT) {
                Vec3 o = b.defaultBlockState().getOffset(p);
                System.out.println("  " + p.toShortString() + " offset " + o.x + " " + o.y + " " + o.z
                    + " collision " + boxes(b.defaultBlockState(), p, true) + " outline " + boxes(b.defaultBlockState(), p, false));
            }
        }
        System.exit(0);
    }
}
