import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.level.block.Block;
import java.io.PrintWriter;
import java.lang.reflect.*;
import java.util.*;

public class DumpClasses {
    static final Set<String> SKIP = Set.of("codec","createBlockStateDefinition","equals","hashCode","toString","animateTick","getRenderShape","getShape","rotate","mirror","getOcclusionShape","getVisualShape","skipRendering","getShadeBrightness","propagatesSkylightDown","getSeed","getSoundType","getCloneItemStack","getDescriptionId","getName","useShapeForLightOcclusion","spawnDestroyParticles","isPathfindable","getInteractionShape","getBlockSupportShape","getCollisionShape","getEntityInsideCollisionShape","appendHoverText","getFluidState","getTicker","newBlockEntity","getMenuProvider","isRandomlyTicking");
    public static void main(String[] a) throws Exception {
        SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        Map<String,TreeSet<String>> cls=new TreeMap<>(); Map<String,List<String>> blocks=new TreeMap<>();
        for (Block b: BuiltInRegistries.BLOCK) {
            Class<?> c=b.getClass(); String n=c.getSimpleName(); if(n.isEmpty()) n=c.getName();
            blocks.computeIfAbsent(n,k->new ArrayList<>()).add(BuiltInRegistries.BLOCK.getKey(b).getPath());
            TreeSet<String> ms=new TreeSet<>();
            for(Class<?> k=c;k!=null&&!k.getSimpleName().equals("Block")&&!k.getSimpleName().equals("BlockBehaviour");k=k.getSuperclass())
                for(Method m:k.getDeclaredMethods()){ if(Modifier.isStatic(m.getModifiers())||m.isSynthetic()||Modifier.isPrivate(m.getModifiers())||SKIP.contains(m.getName())) continue;
                    boolean ov=false; for(Class<?> s: new Class<?>[]{Block.class, net.minecraft.world.level.block.state.BlockBehaviour.class}) for(Method q:s.getDeclaredMethods()) if(q.getName().equals(m.getName())) ov=true;
                    if(ov||m.getName().equals("performBonemeal")||m.getName().equals("isValidBonemealTarget")) ms.add(m.getName()+"@"+k.getSimpleName()); }
            cls.put(n,ms);
        }
        try(PrintWriter o=new PrintWriter(a[0],"UTF-8")){ for(String n:cls.keySet()){ List<String> l=blocks.get(n); o.println(n+" ["+l.size()+"] "+String.join(",",l.subList(0,Math.min(4,l.size())))+"\n    "+String.join(" ",cls.get(n))); } }
        System.exit(0);
    }
}
