import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * `BlockState.getLightBlock` (high half) and `getLightEmission` (low half) of every block state, one byte each,
 * indexed by global state id. Writes `crates/atomic-data/src/generated/state_lum.bin`.
 */
public class DumpLight {
    public static void main(String[] args) throws Exception {
        try {
            SharedConstants.tryDetectVersion();
            Bootstrap.bootStrap();
            int n = Block.BLOCK_STATE_REGISTRY.size();
            byte[] out = new byte[n];
            for (int id = 0; id < n; id++) {
                BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id);
                out[id] = (byte) (s.getLightBlock() << 4 | s.getLightEmission());
            }
            Files.write(Path.of(args[0]), out);
        } catch (Throwable t) {
            t.printStackTrace(System.out);
        }
        System.exit(0);
    }
}
