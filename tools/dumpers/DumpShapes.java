import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;

import java.io.PrintWriter;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Dump every block state's collision shape (as AABB lists) indexed by global state id. */
public class DumpShapes {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        Map<String, Integer> shapeIds = new HashMap<>();
        List<String> shapes = new ArrayList<>();
        int n = Block.BLOCK_STATE_REGISTRY.size();
        int[] stateShape = new int[n];
        for (int id = 0; id < n; id++) {
            BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id);
            List<AABB> boxes = s.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO).toAabbs();
            StringBuilder sb = new StringBuilder("[");
            for (int i = 0; i < boxes.size(); i++) {
                AABB b = boxes.get(i);
                if (i > 0) sb.append(",");
                sb.append("[").append(b.minX).append(",").append(b.minY).append(",").append(b.minZ).append(",")
                  .append(b.maxX).append(",").append(b.maxY).append(",").append(b.maxZ).append("]");
            }
            sb.append("]");
            String key = sb.toString();
            Integer sid = shapeIds.get(key);
            if (sid == null) {
                sid = shapes.size();
                shapeIds.put(key, sid);
                shapes.add(key);
            }
            stateShape[id] = sid;
        }
        try (PrintWriter out = new PrintWriter(args[0], "UTF-8")) {
            out.print("{\"shapes\":[");
            for (int i = 0; i < shapes.size(); i++) {
                if (i > 0) out.print(",");
                out.print(shapes.get(i));
            }
            out.print("],\"state_shape\":[");
            for (int i = 0; i < n; i++) {
                if (i > 0) out.print(",");
                out.print(stateShape[i]);
            }
            out.println("]}");
        }
        System.exit(0);
    }
}
