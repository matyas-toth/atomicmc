"""`/item modify` with functions written out in the command: what each leaves on the item."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext

from .beasts import ME, yard

# name: item, modifier
CASES: dict[str, tuple[str, str]] = {
    "custom_data": ("stone[custom_data={a:5b}]", "{function:set_custom_data,tag:{a:7s,e:'minecraft:x',l:[1.5f]}}"),
    "custom_data_text": ("stone", "{function:set_custom_data,tag:'{a:1b}'}"),
    "custom_data_empty": ("stone", "{function:set_custom_data,tag:{}}"),
    "components": ("stone", "{function:set_components,components:{custom_data:{a:5b},max_stack_size:16,damage_resistant:{types:'#is_fire'}}}"),
    "components_gone": ("diamond_sword", "{function:set_components,components:{'!attribute_modifiers':{},'!lore':{}}}"),
    "attributes": ("stone", "{function:set_attributes,modifiers:[{id:a,attribute:armor,operation:add_value,amount:0.1,slot:mainhand},"
                            "{id:'x:b',attribute:max_health,operation:add_multiplied_base,amount:2,slot:[any]}]}"),
    "attributes_kept": ("diamond_sword", "{function:set_attributes,replace:false,modifiers:[{id:base_attack_damage,attribute:attack_damage,operation:add_value,amount:3,slot:head}]}"),
    "banner": ("white_banner", "{function:set_banner_pattern,append:false,patterns:[{pattern:cross,color:red}]}"),
    "banner_more": ("white_banner[banner_patterns=[{pattern:stripe_top,color:blue}]]",
                    "{function:set_banner_pattern,append:true,patterns:[{pattern:cross,color:red}]}"),
    "cover": ("written_book", "{function:set_book_cover,title:hi,author:me}"),
    "cover_again": ("written_book[written_book_content={title:a,author:b,generation:1,pages:[x]}]", "{function:set_book_cover,title:{raw:hi,filtered:ho},generation:2}"),
    "pages": ("written_book", "{function:set_written_book_pages,mode:replace_all,pages:[x,{text:y,color:red}]}"),
    "pages_more": ("written_book[written_book_content={title:a,author:b,pages:[x],resolved:true}]", "{function:set_written_book_pages,mode:insert,offset:0,pages:[y]}"),
    "writable": ("writable_book[writable_book_content={pages:[a,b,c]}]", "{function:set_writable_book_pages,mode:replace_section,offset:1,size:1,pages:[x,{raw:y}]}"),
    "writable_new": ("writable_book", "{function:set_writable_book_pages,mode:append,pages:[x]}"),
    "model": ("stone", "{function:set_custom_model_data,floats:{values:[1,{type:constant,value:2.5}],mode:replace_all},flags:{values:[true,false],mode:append},"
                       "strings:{values:[a],mode:replace_all},colors:{values:[255,[1.0,0.5,0.0]],mode:replace_all}}"),
    "model_more": ("stone[custom_model_data={floats:[1f,2f,3f]}]", "{function:set_custom_model_data,floats:{values:[9],mode:replace_section,offset:1}}"),
    "explosion": ("firework_star", "{function:set_firework_explosion,colors:[255,1],trail:true}"),
    "explosion_again": ("firework_star[firework_explosion={shape:star,colors:[I;1],has_trail:true}]", "{function:set_firework_explosion,shape:burst,fade_colors:[7],trail:false,twinkle:true}"),
    "fireworks": ("firework_rocket", "{function:set_fireworks,flight_duration:2}"),
    "fireworks_more": ("firework_rocket[fireworks={flight_duration:3,explosions:[{shape:star}]}]",
                       "{function:set_fireworks,explosions:{values:[{shape:creeper,colors:[1]}],mode:append}}"),
    "table": ("chest", "{function:set_loot_table,name:'chests/igloo_chest',type:chest}"),
    "table_seed": ("chest", "{function:set_loot_table,name:'chests/igloo_chest',type:chest,seed:5}"),
    "tooltips": ("stone", "{function:toggle_tooltips,toggles:{enchantments:false,lore:true,damage:false}}"),
    "tooltips_back": ("stone[tooltip_display={hidden_components:[lore,damage]}]", "{function:toggle_tooltips,toggles:{lore:true}}"),
    "tooltips_all": ("stone[tooltip_display={hidden_components:[lore]}]", "{function:toggle_tooltips,toggles:{lore:true}}"),
    "filtered": ("stone", "{function:filtered,item_filter:{items:stone},modifier:{function:set_count,count:5}}"),
    "filtered_not": ("stone", "{function:filtered,item_filter:{items:dirt},modifier:{function:set_count,count:5}}"),
    "filtered_data": ("stone[custom_data={a:1,b:2}]", "{function:filtered,item_filter:{predicates:{custom_data:{a:1}}},modifier:[{function:set_count,count:5},{function:set_custom_data,tag:{c:3}}]}"),
    "filtered_exact": ("stone[custom_data={a:1,b:2}]", "{function:filtered,item_filter:{components:{custom_data:{a:1}}},modifier:{function:set_count,count:5}}"),
    "contents": ("shulker_box", "{function:set_contents,component:container,entries:[{type:item,name:dirt,functions:[{function:set_count,count:70}]},"
                                "{type:empty},{type:group,children:[{type:item,name:stone},{type:item,name:egg}]},"
                                "{type:alternatives,children:[{type:item,name:apple},{type:item,name:bread}]}]}"),
    "contents_bundle": ("bundle", "{function:set_contents,component:bundle_contents,entries:[{type:item,name:dirt,functions:[{function:set_count,count:10}]},"
                                  "{type:item,name:egg,functions:[{function:set_count,count:3}]},{type:item,name:dirt},{type:item,name:diamond_sword}]}"),
    "contents_bow": ("crossbow", "{function:set_contents,component:charged_projectiles,entries:[{type:item,name:arrow}]}"),
    "inside": ("shulker_box[container=[{slot:3,item:{id:dirt,count:4}},{slot:5,item:{id:egg}}]]", "{function:modify_contents,component:container,modifier:{function:set_count,count:2,add:true}}"),
    "inside_bundle": ("bundle[bundle_contents=[{id:dirt,count:4},{id:egg}]]", "{function:modify_contents,component:bundle_contents,modifier:[{function:set_count,count:2}]}"),
    "inside_none": ("stone", "{function:modify_contents,component:container,modifier:{function:set_count,count:2}}"),
    "copied": ("stone[custom_data={l:[1]}]", "{function:copy_custom_data,source:{type:storage,source:'parity:mods'},ops:[{source:a,target:n,op:replace},"
                                             "{source:'m[]',target:l,op:append},{source:c,target:c,op:merge},{source:nothing,target:z,op:replace}]}"),
    "copied_this": ("stone", "{function:copy_custom_data,source:this,ops:[{source:Health,target:h,op:replace}]}"),
    "named": ("stone", "{function:copy_name,source:this}"),
    "condition": ("stone", "{function:set_count,count:5,conditions:[{condition:weather_check,raining:false}]}"),
    "condition_not": ("stone", "{function:set_count,count:5,conditions:[{condition:weather_check,raining:true}]}"),
}


def _modified(part: int) -> object:
    def run(ctx: ScenarioContext) -> None:
        y = yard(ctx, "stone")
        ctx.ask("weather clear")
        ctx.ask("data merge storage parity:mods {a:5b,m:[2,3],c:{x:1s}}")
        for name, (item, how) in list(CASES.items())[part::3]:
            ctx.ask(f"item replace entity {ME} weapon.offhand with {item}")
            said = y.ask(f"item modify entity {ME} weapon.offhand {how}")[-1:]
            y.check(name, [said, y.get("equipment.offhand", ME)])
    return run


def _head(ctx: ScenarioContext) -> None:
    y = yard(ctx, "stone")
    # Tags in tags; in which order they are shown is not the point here.
    ctx.ask(f"item replace entity {ME} weapon.offhand with stone[custom_data={{b:{{c:1}}}}]")
    y.ask(f"item modify entity {ME} weapon.offhand {{function:set_custom_data,tag:{{b:{{d:2L}}}}}}")
    y.check("merged", y.ask(f"execute if items entity {ME} weapon.offhand stone[custom_data={{b:{{c:1,d:2L}}}}]"))
    ctx.ask(f"item replace entity {ME} weapon.offhand with player_head")
    y.ask(f"execute as {ME} run item modify entity @s weapon.offhand {{function:fill_player_head,entity:this}}")
    y.check("name", y.get("equipment.offhand.components.'minecraft:profile'.name", ME))
    y.check("id", y.get("equipment.offhand.components.'minecraft:profile'.id", ME) == y.get("UUID", ME))
    ctx.ask(f"item replace entity {ME} weapon.offhand with stone")
    y.ask(f"execute as {ME} run item modify entity @s weapon.offhand {{function:fill_player_head,entity:this}}")
    y.check("only_heads", y.get("equipment.offhand", ME))
    y.ask(f"summon pig {y.rel(0.5, 0, 0.5)} {{NoAI:1b,CustomName:'Joe'}}")
    ctx.ask(f"item replace entity {ME} weapon.offhand with stone")
    y.ask(f"execute as @e[type=pig] run item modify entity {ME} weapon.offhand {{function:copy_name,source:this}}")
    y.check("copied_name", y.get("equipment.offhand", ME))


def get_scenarios() -> list[Scenario]:
    l = [(f"{i + 1}", _modified(i), f"Functions of an item modifier, part {i + 1}") for i in range(3)]
    l.append(("who", _head, "Item modifiers that take something from an entity"))
    return [Scenario(id=f"item_modifiers_{n}", category="items", description=d, run_fn=f, needs_fresh_server=False) for n, f, d in l]
