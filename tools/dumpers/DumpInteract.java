import java.io.PrintWriter;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;

/** Outline shapes per state, sound types per block, composter chances (tools/gen_interact_data.py). */
public class DumpInteract {
    static String snd(net.minecraft.sounds.SoundEvent s) { return "\"" + BuiltInRegistries.SOUND_EVENT.getKey(s).getPath() + "\""; }

    public static void main(String[] args) throws Exception {
        try { run(args); } catch (Throwable t) { t.printStackTrace(System.out); }
        System.exit(0);
    }

    static void run(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        Map<String, Integer> ids = new HashMap<>();
        List<String> shapes = new ArrayList<>();
        int n = Block.BLOCK_STATE_REGISTRY.size();
        int[] st = new int[n];
        for (int id = 0; id < n; id++) {
            BlockState s = Block.BLOCK_STATE_REGISTRY.byId(id);
            StringBuilder sb = new StringBuilder("[");
            boolean first = true;
            for (AABB b : s.getShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO).toAabbs()) {
                if (!first) sb.append(",");
                first = false;
                sb.append("[").append(b.minX).append(",").append(b.minY).append(",").append(b.minZ).append(",").append(b.maxX).append(",").append(b.maxY).append(",").append(b.maxZ).append("]");
            }
            String key = sb.append("]").toString();
            Integer sid = ids.get(key);
            if (sid == null) { sid = shapes.size(); ids.put(key, sid); shapes.add(key); }
            st[id] = sid;
        }
        try (PrintWriter o = new PrintWriter(args[0], "UTF-8")) {
            o.print("{\"shapes\":[" + String.join(",", shapes) + "],\"state_shape\":" + Arrays.toString(st));
            o.print(",\"sound_types\":[");
            boolean first = true;
            for (Block b : BuiltInRegistries.BLOCK) {
                SoundType t = b.defaultBlockState().getSoundType();
                if (!first) o.print(",");
                first = false;
                o.print("[" + snd(t.getBreakSound()) + "," + snd(t.getStepSound()) + "," + snd(t.getPlaceSound()) + "," + snd(t.getHitSound()) + "," + snd(t.getFallSound()) + "," + t.getVolume() + "," + t.getPitch() + "]");
            }
            o.print("],\"compost\":{");
            first = true;
            for (var e : ComposterBlock.COMPOSTABLES.object2FloatEntrySet()) {
                if (!first) o.print(",");
                first = false;
                o.print("\"" + BuiltInRegistries.ITEM.getKey(e.getKey().asItem()).getPath() + "\":" + e.getFloatValue());
            }
            o.println("}}");
        }
    }
}
