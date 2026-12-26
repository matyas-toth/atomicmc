import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;

import java.nio.file.Files;
import java.nio.file.Path;

/** `MapColor.id` of every block state, one byte each, indexed by global state id. */
public class DumpMapColors {
    public static void main(String[] args) throws Exception {
        try {
            SharedConstants.tryDetectVersion();
            Bootstrap.bootStrap();
            int n = Block.BLOCK_STATE_REGISTRY.size();
            byte[] out = new byte[n];
            for (int id = 0; id < n; id++) {
                out[id] = (byte) Block.BLOCK_STATE_REGISTRY.byId(id).getMapColor(EmptyBlockGetter.INSTANCE, BlockPos.ZERO).id;
            }
            Files.write(Path.of(args[0]), out);
        } catch (Throwable t) {
            t.printStackTrace(System.out);
        }
        System.exit(0);
    }
}
