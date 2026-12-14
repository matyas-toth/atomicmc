import net.minecraft.SharedConstants;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.ResourceLocation;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeSupplier;
import net.minecraft.world.entity.ai.attributes.DefaultAttributes;

import java.io.PrintWriter;

/** Dump vanilla entity type properties + default attribute suppliers as JSON lines. */
public class DumpEntities {
    @SuppressWarnings("unchecked")
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        try (PrintWriter out = new PrintWriter(args[0], "UTF-8")) {
            out.println("[");
            boolean first = true;
            for (EntityType<?> t : BuiltInRegistries.ENTITY_TYPE) {
                ResourceLocation id = BuiltInRegistries.ENTITY_TYPE.getKey(t);
                StringBuilder sb = new StringBuilder();
                sb.append("{\"id\":\"").append(id.getPath()).append("\"");
                sb.append(",\"protocol_id\":").append(BuiltInRegistries.ENTITY_TYPE.getId(t));
                sb.append(",\"width\":").append(t.getWidth());
                sb.append(",\"height\":").append(t.getHeight());
                sb.append(",\"eye_height\":").append(t.getDimensions().eyeHeight());
                sb.append(",\"tracking_range\":").append(t.clientTrackingRange());
                sb.append(",\"update_interval\":").append(t.updateInterval());
                sb.append(",\"summonable\":").append(t.canSummon());
                sb.append(",\"fire_immune\":").append(t.fireImmune());
                sb.append(",\"category\":\"").append(t.getCategory().getName()).append("\"");
                if (DefaultAttributes.hasSupplier(t)) {
                    AttributeSupplier s = DefaultAttributes.getSupplier((EntityType<? extends LivingEntity>) t);
                    sb.append(",\"attributes\":{");
                    boolean f2 = true;
                    for (Holder<Attribute> a : BuiltInRegistries.ATTRIBUTE.asHolderIdMap()) {
                        if (s.hasAttribute(a)) {
                            if (!f2) sb.append(",");
                            f2 = false;
                            sb.append("\"").append(a.unwrapKey().get().location().getPath()).append("\":").append(s.getBaseValue(a));
                        }
                    }
                    sb.append("}");
                }
                sb.append("}");
                if (!first) out.println(",");
                first = false;
                out.print(sb);
            }
            out.println("\n]");
        }
        System.exit(0);
    }
}
