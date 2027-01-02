"""What villagers do all day: jobs, beds, meetings, farms, children, gossip and golems.

A villager gets around to things in its own time, so every wait ends as soon as the thing has
happened; only what happened is compared.
"""

from __future__ import annotations

import re
from typing import Callable

from harness.dsl import Scenario, ScenarioContext

V = "@e[type=villager,limit=1,sort=nearest]"


class Yard:
    """A walled yard of 15 by 15 blocks around the arena."""

    def __init__(self, ctx: ScenarioContext, time: int) -> None:
        self.ctx = ctx
        self.rel = lambda x, y, z: f"{ctx.ox + x} {ctx.oy + y} {ctx.oz + z}"
        self.ask(f"time set {time}")
        self.ask(f"fill {self.rel(-8, 0, -8)} {self.rel(8, 3, 8)} glass hollow")
        self.ask(f"fill {self.rel(-7, 0, -7)} {self.rel(7, 3, 7)} air")
        self.ask(f"fill {self.rel(-7, 4, -7)} {self.rel(7, 4, 7)} air")

    def ask(self, line: str) -> list[str]:
        return self.ctx.ask(line)

    def put(self, x: int, y: int, z: int, block: str) -> None:
        self.ask(f"setblock {self.rel(x, y, z)} {block}")

    def villager(self, x: float, z: float, nbt: str = "", y: float = 0) -> None:
        self.ask(f"summon villager {self.ctx.ox + x} {self.ctx.oy + y} {self.ctx.oz + z} {{PersistenceRequired:1b,CanPickUpLoot:1b{',' + nbt if nbt else ''}}}")

    def get(self, path: str, who: str = V) -> str:
        lines = self.ask(f"data get entity {who} {path}")
        return lines[-1] if lines else "<nothing>"

    def until(self, test: Callable[[], bool], ticks: int, step: int = 20) -> bool:
        for _ in range(0, ticks, step):
            if test():
                return True
            self.ctx.step_ticks(step)
        return test()

    def has(self, path: str, who: str = V) -> Callable[[], bool]:
        return lambda: "found no elements" not in (s := self.get(path, who).lower()) and "nothing.found" not in s and "nbtpath" not in s

    def reads(self, path: str, what: str, who: str = V) -> Callable[[], bool]:
        return lambda: what in self.get(path, who)

    def count(self, kind: str, more: str = ",distance=..30") -> int:
        lines = self.ask(f"execute if entity @e[type={kind}{more}]")
        found = re.findall(r"\d+", lines[-1]) if lines else []
        return int(found[-1]) if found and "pass" in lines[-1].lower() else 0

    def check(self, name: str, value: object) -> None:
        self.ctx.record_check(name, value)

    def check_memory(self, name: str, who: str = V) -> None:
        self.check(name, self.get(f"Brain.memories.minecraft:{name}.value", who))


STATIONS = {
    "armorer": "blast_furnace",
    "butcher": "smoker",
    "cartographer": "cartography_table",
    "cleric": "brewing_stand",
    "farmer": "composter",
    "fisherman": "barrel",
    "fletcher": "fletching_table",
    "leatherworker": "cauldron",
    "librarian": "lectern",
    "mason": "stonecutter",
    "shepherd": "loom",
    "toolsmith": "smithing_table",
    "weaponsmith": "grindstone",
}


def _job(station: str):
    def run(ctx: ScenarioContext) -> None:
        y = Yard(ctx, 3000)
        y.put(4, 0, 4, station)
        y.villager(1.5, 3.5)
        y.until(y.has("Brain.memories.minecraft:job_site"), 1200)
        y.check("data", y.get("VillagerData"))
        y.check_memory("job_site")
        y.put(4, 0, 4, "air")
        y.until(y.reads("VillagerData.profession", "none"), 400)
        y.check("data_without_station", y.get("VillagerData"))
        y.check("memory_without_station", y.get("Brain.memories.minecraft:job_site"))

    return run


def _keeps_job(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.put(4, 0, 4, "lectern")
    y.villager(1.5, 3.5, "Xp:1,VillagerData:{type:plains,profession:librarian,level:1}")
    y.until(y.has("Brain.memories.minecraft:job_site"), 1200)
    y.check_memory("job_site")
    y.put(4, 0, 4, "air")
    ctx.step_ticks(200)
    y.check("data", y.get("VillagerData"))
    y.check("memory", y.get("Brain.memories.minecraft:job_site"))
    y.put(-4, 0, 4, "smoker")
    ctx.step_ticks(400)
    y.check("not_interested", y.get("VillagerData"))
    y.put(-4, 0, -4, "lectern")
    y.until(y.has("Brain.memories.minecraft:job_site"), 1200)
    y.check_memory("job_site")


def _no_job(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.put(4, 0, 4, "lectern")
    y.villager(1.5, 3.5, "VillagerData:{type:plains,profession:nitwit,level:1}")
    y.villager(-1.5, 3.5, "Age:-20000,Tags:[kid]")
    ctx.step_ticks(600)
    y.check("nitwit", y.get("VillagerData", "@e[type=villager,tag=!kid,limit=1]"))
    y.check("kid", y.get("VillagerData", "@e[tag=kid,limit=1]"))
    y.check("nitwit_job", y.get("Brain.memories.minecraft:job_site", "@e[type=villager,tag=!kid,limit=1]"))
    y.check("kid_job", y.get("Brain.memories.minecraft:job_site", "@e[tag=kid,limit=1]"))


def _one_job_for_two(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.put(4, 0, 4, "lectern")
    y.villager(1.5, 3.5, "Tags:[a]")
    y.villager(1.5, 5.5, "Tags:[b]")
    y.until(lambda: y.count("villager", ",distance=..30,nbt={VillagerData:{profession:'minecraft:librarian'}}") > 0, 1200)
    ctx.step_ticks(400)
    y.check("librarians", y.count("villager", ",distance=..30,nbt={VillagerData:{profession:'minecraft:librarian'}}"))
    y.check("unemployed", y.count("villager", ",distance=..30,nbt={VillagerData:{profession:'minecraft:none'}}"))


def _sleep(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 11500)
    y.put(4, 0, 4, "red_bed[part=foot,facing=south]")
    y.put(4, 0, 5, "red_bed[part=head,facing=south]")
    y.villager(1.5, 3.5)
    y.until(y.has("Brain.memories.minecraft:home"), 1200)
    y.check_memory("home")
    y.ask("time set 13000")
    y.until(y.has("sleeping_pos"), 1600)
    y.check("sleeping_pos", y.get("sleeping_pos"))
    y.check("bed", ctx.get_block(4, 0, 5))
    y.check("slept", y.has("Brain.memories.minecraft:last_slept")())
    y.ask("time set 1000")
    y.until(lambda: not y.has("sleeping_pos")(), 200)
    y.check("awake", y.get("sleeping_pos"))
    y.check("bed_after", ctx.get_block(4, 0, 5))
    y.check("woke", y.has("Brain.memories.minecraft:last_woken")())


def _woken(how: str):
    def run(ctx: ScenarioContext) -> None:
        y = Yard(ctx, 13000)
        y.put(4, 0, 4, "red_bed[part=foot,facing=south]")
        y.put(4, 0, 5, "red_bed[part=head,facing=south]")
        y.villager(2.5, 3.5)
        y.until(y.has("sleeping_pos"), 2400)
        y.check("asleep", y.has("sleeping_pos")())
        if how == "hurt":
            y.ask(f"damage {V} 1")
        else:
            y.put(4, 0, 5, "air")
        ctx.step_ticks(1)
        y.check("awake", y.get("sleeping_pos"))
        y.check("bed", ctx.get_block(4, 0, 5))

    return run


def _bed_lost(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.put(4, 0, 4, "red_bed[part=foot,facing=south]")
    y.put(4, 0, 5, "red_bed[part=head,facing=south]")
    y.villager(1.5, 3.5, "Tags:[a]")
    y.until(y.has("Brain.memories.minecraft:home"), 1200)
    y.villager(-1.5, 3.5, "Tags:[b]")
    ctx.step_ticks(300)
    y.check("second", y.get("Brain.memories.minecraft:home", "@e[tag=b,limit=1]"))
    y.put(4, 0, 5, "air")
    y.ask("time set 13000")
    y.until(lambda: not y.has("Brain.memories.minecraft:home", "@e[tag=a,limit=1]")(), 400)
    y.check("lost", y.get("Brain.memories.minecraft:home", "@e[tag=a,limit=1]"))


def _meeting(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 9500)
    y.put(5, 0, 5, "bell")
    y.villager(-3.5, -3.5)
    y.until(y.has("Brain.memories.minecraft:meeting_point"), 1200)
    y.check_memory("meeting_point")
    near = lambda: y.count("villager", f",x={ctx.ox + 5},y={ctx.oy},z={ctx.oz + 5},distance=..7") > 0
    y.until(near, 1200)
    y.check("came", near())


def _door(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 13000)
    y.ask(f"fill {y.rel(-7, 0, 1)} {y.rel(7, 2, 1)} glass")
    y.put(0, 0, 1, "oak_door[half=lower,facing=south]")
    y.put(0, 1, 1, "oak_door[half=upper,facing=south]")
    y.put(0, 0, 4, "red_bed[part=foot,facing=south]")
    y.put(0, 0, 5, "red_bed[part=head,facing=south]")
    y.ask("gamemode spectator")
    y.villager(0.5, -3.5)
    y.until(y.has("sleeping_pos"), 2400)
    y.check("in_bed", y.get("sleeping_pos"))
    y.check("door", ctx.get_block(0, 0, 1))


def _farm(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.ask(f"fill {y.rel(2, -1, 2)} {y.rel(4, -1, 4)} farmland[moisture=7]")
    y.ask(f"fill {y.rel(2, 0, 2)} {y.rel(4, 0, 4)} wheat[age=7]")
    y.put(3, -1, 3, "water")
    y.put(3, 0, 3, "air")
    y.put(1, 0, 1, "composter")
    y.ask("gamerule randomTickSpeed 0")
    y.villager(1.5, 3.5, "VillagerData:{type:plains,profession:farmer,level:1},Xp:1,Inventory:[{id:wheat_seeds,count:20}]")
    y.until(y.reads("Inventory", "minecraft:wheat\""), 3000)
    y.check("has_wheat", "minecraft:wheat\"" in y.get("Inventory"))
    young = lambda: any(ctx.get_block(2 + x, 0, 2 + z) == "minecraft:wheat[age=0]" for x in range(3) for z in range(3))
    y.until(young, 2000, 60)
    y.check("planted", young())


def _composter(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.put(3, 0, 3, "composter")
    y.villager(1.5, 3.5, "VillagerData:{type:plains,profession:farmer,level:1},Xp:1,Inventory:[{id:wheat_seeds,count:64},{id:wheat,count:9}]")
    y.until(y.reads("Inventory", "minecraft:bread"), 4000)
    bread = re.findall(r"count: (\d+)[^}]*bread|bread[^}]*count: (\d+)", y.get("Inventory"))
    y.check("bread", bread)
    y.check("worked", y.has("Brain.memories.minecraft:last_worked_at_poi")())
    y.check("filled", ctx.get_block(3, 0, 3) != "minecraft:composter[level=0]")


def _children(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 1000)
    for i, x in enumerate((-5, 0, 5)):
        y.put(x, 0, 5, "red_bed[part=foot,facing=south]")
        y.put(x, 0, 6, "red_bed[part=head,facing=south]")
        if i < 2:
            y.villager(-0.5 + i * 2, 1.5, f"Tags:[parent{i}],Inventory:[{{id:bread,count:6}}]")
    kids = lambda: y.count("villager", ",distance=..30,nbt={Age:-24000}") + y.count("villager", ",distance=..30,nbt=!{Age:0}") > 0
    y.until(lambda: y.count("villager") > 2, 8000, 40)
    y.check("villagers", y.count("villager"))
    y.check("has_kids", kids())
    # Not the child, which is as hungry as they are.
    y.check("bread_left", [y.get("Inventory", f"@e[tag=parent{i},limit=1]") for i in range(2)])
    ctx.step_ticks(1500)
    y.check("not_more", y.count("villager"))


def _no_children(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 1000)
    y.villager(-0.5, 1.5, "Inventory:[{id:bread,count:6}]")
    y.villager(1.5, 1.5, "Inventory:[{id:bread,count:6}]")
    ctx.step_ticks(3000)
    y.check("without_beds", y.count("villager"))


def _restock(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 3000)
    y.put(3, 0, 3, "lectern")
    offer = "{buy:{id:paper,count:24},sell:{id:emerald,count:1},uses:7,maxUses:16,demand:0,priceMultiplier:0.05f}"
    # Who has not restocked for half a day makes up for it first, which depends on the age of the world.
    now = int(re.findall(r"\d+", y.ask("time query gametime")[-1])[-1])
    y.villager(1.5, 3.5, f"LastRestock:{now}L,Xp:10,VillagerData:{{type:plains,profession:librarian,level:2}},Offers:{{Recipes:[{offer}]}}")
    y.until(lambda: "uses: 7" not in y.get("Offers.Recipes[0]"), 4000)
    y.check("offer", y.get("Offers.Recipes[0]"))
    y.check("restocks", y.get("RestocksToday"))


def _picks_up(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.villager(3.5, 3.5, "Tags:[a]")
    y.villager(-5.5, -5.5, "Tags:[b],CanPickUpLoot:0b")
    y.ask(f"summon item {y.rel(-5, 0, -5)} {{Item:{{id:bread,count:3}}}}")
    for item in ("bread", "wheat_seeds", "stone", "bone_meal", "beetroot", "torchflower_seeds"):
        y.ask(f"summon item {y.rel(4, 0, 4)} {{Item:{{id:{item},count:3}}}}")
    y.until(y.reads("Inventory", "torchflower", "@e[tag=a,limit=1]"), 800)
    ctx.step_ticks(60)
    y.check("may_not", y.get("Inventory", "@e[tag=b,limit=1]"))
    got = y.get("Inventory", "@e[tag=a,limit=1]")
    y.check("taken", {i: i in got for i in ("bread", "wheat_seeds", "stone", "bone_meal", "beetroot", "torchflower_seeds")})


def _shares_food(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.villager(2.5, 3.5, "Tags:[rich],Inventory:[{id:bread,count:60}]")
    y.villager(4.5, 3.5, "Tags:[poor]")
    poor = "@e[tag=poor,limit=1]"
    y.until(y.reads("Inventory", "bread", poor), 8000, 40)
    y.check("given", y.reads("Inventory", "bread", poor)())


def _gossip(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.villager(1.5, 1.5, "Tags:[victim]")
    # Seen by one who does not listen to the gossip of the other.
    y.villager(3.5, 1.5, "Tags:[witness],NoAI:1b")
    ctx.step_ticks(40)
    who = ctx.bot.username
    victim = "@e[tag=victim,limit=1]"
    y.ask(f"damage {victim} 1 player_attack by {who}")
    y.check("hurt", re.sub(r"\[I;[^\]]*\]", "<uuid>", y.get("Gossips", victim)))
    ctx.step_ticks(20)
    y.ask(f"damage {victim} 100 player_attack by {who}")
    ctx.step_ticks(5)
    y.check("witness", re.sub(r"\[I;[^\]]*\]", "<uuid>", y.get("Gossips", "@e[tag=witness,limit=1]")))


def _golem(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    now = int(re.findall(r"\d+", y.ask("time query gametime")[-1])[-1])
    slept = "Brain:{memories:{'minecraft:last_slept':{value:" + str(now) + "L}}}"
    for i in range(4):
        y.villager(-3.5 + i * 2, 3.5, slept)
    y.ask(f"summon zombie {y.rel(0, 0, 0)} {{NoAI:1b,PersistenceRequired:1b,Silent:1b,Invulnerable:1b,ArmorItems:[{{}},{{}},{{}},{{id:stone,count:1}}]}}")
    y.until(lambda: y.count("iron_golem") > 0, 1200)
    y.check("golems", y.count("iron_golem"))
    y.check("made_by_a_player", y.get("PlayerCreated", "@e[type=iron_golem,limit=1]"))
    y.check("remembered", y.get("Brain.memories.minecraft:golem_detected_recently.value"))


def _no_golem(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    for i in range(4):
        y.villager(-3.5 + i * 2, 3.5)
    y.ask(f"summon zombie {y.rel(0, 0, 0)} {{NoAI:1b,PersistenceRequired:1b,Silent:1b,Invulnerable:1b}}")
    ctx.step_ticks(500)
    y.check("never_slept", y.count("iron_golem"))


def _flees(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.ask("gamemode spectator")
    y.ask(f"summon zombie {y.rel(-6, 0, -6)} {{NoAI:1b,PersistenceRequired:1b,Silent:1b}}")
    y.villager(-3.5, -3.5)
    far = lambda: y.count("villager", f",x={ctx.ox - 5.5},y={ctx.oy},z={ctx.oz - 5.5},distance=8..") > 0
    y.until(far, 600, 10)
    y.check("got_away", far())


def _shows_trades(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    offers = ",".join(
        "{buy:{id:" + a + ",count:1},sell:{id:" + b + ",count:1},maxUses:9}" for a, b in (("paper", "emerald"), ("emerald", "book"), ("emerald", "clock"))
    )
    y.villager(1.5, 1.5, "Xp:10,VillagerData:{type:plains,profession:librarian,level:2},Offers:{Recipes:[" + offers + "]}")
    y.ask(f"item replace entity {ctx.bot.username} weapon.mainhand with paper")
    y.until(y.reads("equipment.mainhand", "emerald"), 1200)
    y.check("for_paper", y.get("equipment.mainhand"))
    y.ask(f"item replace entity {ctx.bot.username} weapon.mainhand with emerald")
    y.until(y.reads("equipment.mainhand", "clock"), 1200)
    y.check("second_for_emeralds", y.get("equipment.mainhand"))
    y.ask(f"item replace entity {ctx.bot.username} weapon.mainhand with stone")
    y.until(lambda: not y.has("equipment.mainhand")(), 1200)
    y.check("for_stone", y.get("equipment.mainhand"))


def _hears(ctx: ScenarioContext) -> None:
    """Two talk; the one who has not seen the crime knows of it afterwards, though less."""
    y = Yard(ctx, 6000)
    y.villager(2.5, 3.5, "Tags:[knows],Gossips:[{Type:major_negative,Target:[I;1,2,3,4],Value:100},{Type:trading,Target:[I;1,2,3,4],Value:20}]")
    y.villager(4.5, 3.5, "Tags:[told]")
    told = "@e[tag=told,limit=1]"
    # Once a day gossip loses some of its weight.
    y.until(y.has("Gossips[0]", told), 23000, 40)
    y.check("told", y.get("Gossips", told))


def _hero(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.villager(1.5, 1.5, "VillagerData:{type:plains,profession:cleric,level:2},Xp:9")
    y.ask(f"effect give {ctx.bot.username} hero_of_the_village infinite")
    y.ask(f"tp {ctx.bot.username} {y.rel(-6, 0, -6)}")
    thing = lambda: y.count("item") > 0 or bool(y.ask(f"execute if items entity {ctx.bot.username} container.* *") and y.has("Inventory[0]", ctx.bot.username)())
    y.until(thing, 4000, 40)
    y.check("gift", thing())


def _hides(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    y.put(6, 0, 4, "red_bed[part=foot,facing=south]")
    y.put(6, 0, 5, "red_bed[part=head,facing=south]")
    y.put(-4, 0, -4, "bell")
    y.villager(-3.5, -1.5)
    ctx.step_ticks(40)
    x, yy, z = ctx.abs_pos(-4, 0, -4)
    y.ask(f"tp {ctx.bot.username} {y.rel(-4, 0, -6)} 0 40")
    ctx.bot.send_place(x, yy, z, 2)
    near = lambda: y.count("villager", f",x={ctx.ox + 6},y={ctx.oy},z={ctx.oz + 5},distance=..3.5") > 0
    y.until(near, 300, 10)
    y.check("at_the_bed", near())


def _types(ctx: ScenarioContext) -> None:
    y = Yard(ctx, 6000)
    for biome in ("desert", "jungle", "savanna", "snowy_plains", "swamp", "taiga", "plains", "badlands", "grove", "beach"):
        y.ask(f"fillbiome {y.rel(-8, -4, -8)} {y.rel(8, 4, 8)} {biome}")
        y.ask(f"summon villager {y.rel(2, 0, 2)}")
        y.check(biome, y.get("VillagerData"))
        y.ask("tp @e[type=villager] ~ -200 ~")
        y.ask("kill @e[type=villager]")
    y.ask(f"fillbiome {y.rel(-8, -4, -8)} {y.rel(8, 4, 8)} plains")


def get_scenarios() -> list[Scenario]:
    def make(name: str, run, **kw) -> Scenario:
        return Scenario(id=f"villager_{name}", category="villagers", description=f"Villagers: {name.replace('_', ' ')}", run_fn=run, difficulty="easy", **kw)

    return [make(f"becomes_{job}", _job(station), meta={"station": station}) for job, station in STATIONS.items()] + [
        make("keeps_job", _keeps_job),
        make("no_job", _no_job),
        make("one_job_for_two", _one_job_for_two),
        make("sleep", _sleep),
        make("woken_by_pain", _woken("hurt"), meta={"how": "hurt"}),
        make("woken_by_loss", _woken("bed"), meta={"how": "bed"}),
        make("bed_lost", _bed_lost),
        make("meeting", _meeting),
        make("door", _door),
        make("farm", _farm),
        make("composter", _composter),
        make("children", _children),
        make("no_children", _no_children),
        make("restock", _restock),
        make("picks_up", _picks_up),
        make("shares_food", _shares_food),
        make("gossip", _gossip),
        make("golem", _golem),
        make("no_golem", _no_golem),
        make("flees", _flees),
        make("shows_trades", _shows_trades),
        make("hears", _hears),
        make("hero", _hero),
        make("hides", _hides),
        make("types", _types),
    ]
