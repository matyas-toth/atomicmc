//! How villagers spend their day (`VillagerGoalPackages` and the behaviors only they have).

use super::brain::{beh, bit, brain, brain_mut, brain_of, golem_seen, run_one, someone, Activity, Beh, Brain, Kind, Mem, Sensor, Spot, Val, B};
use super::meta::PROFESSIONS;
use super::{index_of, Cx, Ent, Rng};
use crate::mob_ai::WorldMob;
use crate::vanilla::villager::{villager, villager_mut, Villager};
use atomic_data::block_state::get_property;
use atomic_data::{is_instance, BlockClass, MobCategory};
use atomic_protocol::items::ItemStack;
use atomic_world::poi::{self, Occupancy};
use atomic_protocol::types::BlockPos;
use uuid::Uuid;

pub const SENSORS: &[Sensor] = &[
    Sensor::Living,
    Sensor::Players,
    Sensor::Items,
    Sensor::Bed,
    Sensor::HurtBy,
    Sensor::Hostiles,
    Sensor::Babies,
    Sensor::Secondary,
    Sensor::Golem,
];

const ADULT: &[(i32, Activity)] =
    &[(10, Activity::Idle), (2000, Activity::Work), (9000, Activity::Meet), (11000, Activity::Idle), (12000, Activity::Rest)];
const BABY: &[(i32, Activity)] =
    &[(10, Activity::Idle), (3000, Activity::Play), (6000, Activity::Idle), (10000, Activity::Play), (12000, Activity::Rest)];

const NONE: u8 = 0;
const FARMER: u8 = 5;
const NITWIT: u8 = 11;

/// What its behaviors depend on.
pub fn made_for(m: &WorldMob) -> u32 {
    villager(m).map_or(0, |v| v.profession as u32) << 1 | m.is_baby as u32
}

pub fn is_farmer(m: &WorldMob) -> bool {
    villager(m).is_some_and(|v| v.profession == FARMER)
}

/// Workstation of a profession; the points of interest count without the two that have none.
fn station(profession: u8) -> Option<u8> {
    match profession {
        NONE | NITWIT => None,
        p if p < NITWIT => Some(p - 1),
        p => Some(p - 2),
    }
}

/// `VillagerProfession.heldJobSite`
fn held_site(profession: u8) -> u32 {
    station(profession).map_or(0, |k| 1 << k)
}

/// `VillagerProfession.acquirableJobSite`
fn wanted_site(profession: u8) -> u32 {
    if profession == NONE {
        (1 << 13) - 1
    } else {
        held_site(profession)
    }
}

/// `Villager.POI_MEMORIES`: what a memory may hold a ticket of.
pub fn holds(m: &WorldMob, k: Mem) -> u32 {
    let p = villager(m).map_or(0, |v| v.profession);
    match k {
        Mem::Home => 1 << poi::HOME,
        Mem::JobSite => held_site(p),
        Mem::PotentialJobSite => (1 << 13) - 1,
        Mem::Meeting => 1 << poi::MEETING,
        _ => 0,
    }
}

/// `Villager.releaseAllPois`
pub fn release_all(c: &mut Cx) {
    for m in [Mem::Home, Mem::JobSite, Mem::PotentialJobSite, Mem::Meeting] {
        c.release(m);
    }
}

fn move_sink() -> B {
    B::MoveSink { cooldown: 0, last: None, speed: 0.0, path: None }
}

fn look(kinds: &[(Kind, i32)], nothing: i32) -> (i32, Beh) {
    let mut l: Vec<_> = kinds.iter().map(|(k, w)| (beh(B::LookAt(*k, 8.0)), *w)).collect();
    l.push((beh(B::DoNothing).lasts(30, 60), nothing));
    (5, run_one(l))
}

fn minimal_look() -> (i32, Beh) {
    look(&[(Kind::Is("villager"), 2), (Kind::Player, 2)], 8)
}

fn full_look() -> (i32, Beh) {
    use MobCategory::*;
    let of = Kind::Of;
    look(
        &[
            (Kind::Is("cat"), 8),
            (Kind::Is("villager"), 2),
            (Kind::Player, 2),
            (of(Creature), 1),
            (of(WaterCreature), 1),
            (of(Axolotls), 1),
            (of(UndergroundWater), 1),
            (of(WaterAmbient), 1),
            (of(Monster), 1),
        ],
        2,
    )
}

/// `registerBrainGoals`
pub fn fill(br: &mut Brain, key: u32) {
    let (p, baby) = ((key >> 1) as u8, key & 1 != 0);
    let s = 0.5f32;
    let farmer = p == FARMER;
    let validate = |k: u32, m: Mem| beh(B::ValidatePoi(k, m));
    let acquire = |kinds: u32, mem: Mem, adult: bool, event: bool| beh(B::AcquirePoi { kinds, mem, adult, event, next: 0, tried: Vec::new() });
    let to = |mem: Mem, speed: f32, close: i32, far: i32, long: i64| beh(B::ToMemory { mem, speed, close, far, long });
    let up = |who: Kind, mem: Mem| beh(B::WalkUp { who, mem, speed: s });
    let stroll = |speed: f32, h: i32, v: i32| beh(B::VillageStroll { speed, h, v });
    let schedule = || (99, beh(B::Schedule));
    let show = || (10, beh(B::ShowTrades { shown: Vec::new(), held: -1, cycle: 0, index: 0, time: 0 }).lasts(400, 1600));
    let gift = || (3, beh(B::Gift { wait: 600, given: false, since: 0 }).lasts(100, 100));
    let jump = || beh(B::JumpOnBed { speed: s, bed: None, reach: 0, jumps: 0, wait: 0 });
    let gate = |exit: Mem, b: Beh| (3, beh(B::Gate { shuffled: false, all: false, exit: bit(exit), list: vec![(b, 1)] }));
    let trade = || gate(Mem::Interaction, beh(B::Trade { give: Vec::new() }));
    let trades = || (3, show().1);

    if baby {
        br.schedule = BABY;
        let play = run_one(vec![
            (up(Kind::Is("villager"), Mem::Interaction), 2),
            (up(Kind::Is("cat"), Mem::Interaction), 1),
            (stroll(s, 10, 7), 1),
            (beh(B::ToLookTarget(s, 2)), 1),
            (jump(), 2),
            (beh(B::DoNothing).lasts(20, 40), 2),
        ])
        .without(Mem::Babies);
        br.add(Activity::Play, 0, vec![(0, beh(move_sink()).lasts(80, 120)), full_look(), (5, beh(B::Tag)), (5, play), schedule()]);
    } else {
        br.schedule = ADULT;
        let work = run_one(vec![
            (beh(B::Work { last: 0 }), 7),
            (beh(B::StrollAround { mem: Mem::JobSite, speed: 0.4, far: 4.0, next: 0 }), 2),
            (beh(B::StrollTo { mem: Mem::JobSite, speed: 0.4, close: 1, far: 10.0, next: 0 }), 5),
            (beh(B::StrollToFarm { next: 0 }), 5),
            (beh(B::Harvest { at: None, around: Vec::new(), next: 0, worked: 0 }), if farmer { 2 } else { 5 }),
            (beh(B::Bonemeal { at: None, next: 0, last: 0, worked: 0 }), if farmer { 4 } else { 7 }),
        ]);
        br.add(
            Activity::Work,
            bit(Mem::JobSite),
            vec![
                minimal_look(),
                (5, work),
                show(),
                (10, beh(B::Interact(Kind::Player, 4.0))),
                (2, to(Mem::JobSite, s, 9, 100, 1200)),
                gift(),
                schedule(),
            ],
        );
    }
    br.add(
        Activity::Core,
        0,
        vec![
            (0, beh(B::Swim(0.8))),
            (0, beh(B::Doors { node: None, wait: 0 })),
            (0, beh(B::LookSink).lasts(45, 90)),
            (0, beh(B::Panic)),
            (0, beh(B::WakeUp)),
            (0, beh(B::HearBell)),
            (0, validate(held_site(p), Mem::JobSite)),
            (0, validate(wanted_site(p), Mem::PotentialJobSite)),
            (1, beh(move_sink()).lasts(150, 250)),
            (2, beh(B::PoiRivals)),
            (3, beh(B::FollowCustomer(s))),
            (5, beh(B::WantedItem(s, 4.0))),
            (6, acquire(wanted_site(p), Mem::PotentialJobSite, true, false)),
            (7, beh(B::GoToJobSite(s)).lasts(1200, 1200)),
            (8, beh(B::YieldJobSite(s))),
            (10, acquire(1 << poi::HOME, Mem::Home, false, true)),
            (10, acquire(1 << poi::MEETING, Mem::Meeting, true, true)),
            (10, beh(B::TakeJob)),
            (10, beh(B::LoseJob)),
        ],
    );
    br.add(
        Activity::Meet,
        bit(Mem::Meeting),
        vec![
            (2, beh(B::OneOf(vec![(beh(B::StrollAround { mem: Mem::Meeting, speed: 0.4, far: 40.0, next: 0 }), 2), (beh(B::Socialize), 2)]))),
            show(),
            (10, beh(B::Interact(Kind::Player, 4.0))),
            (2, to(Mem::Meeting, s, 6, 100, 200)),
            gift(),
            (3, validate(1 << poi::MEETING, Mem::Meeting)),
            trade(),
            full_look(),
            schedule(),
        ],
    );
    let homeless = run_one(vec![
        (beh(B::ClosestHome { speed: s, last: 0, tried: Vec::new() }), 1),
        (beh(B::IndoorWalk(s)), 4),
        (beh(B::ToVillage(s, 4)), 2),
        (beh(B::DoNothing).lasts(20, 40), 2),
    ])
    .without(Mem::Home);
    br.add(
        Activity::Rest,
        0,
        vec![
            (2, to(Mem::Home, s, 1, 150, 1200)),
            (3, validate(1 << poi::HOME, Mem::Home)),
            (3, beh(B::Sleep { next: 0 })),
            (5, homeless),
            minimal_look(),
            schedule(),
        ],
    );
    let idle = run_one(vec![
        (up(Kind::Is("villager"), Mem::Interaction), 2),
        (up(Kind::Parent, Mem::Breed), 1),
        (up(Kind::Is("cat"), Mem::Interaction), 1),
        (stroll(s, 10, 7), 1),
        (beh(B::ToLookTarget(s, 2)), 1),
        (jump(), 1),
        (beh(B::DoNothing).lasts(30, 60), 1),
    ]);
    br.add(
        Activity::Idle,
        0,
        vec![
            (2, idle),
            gift(),
            (3, beh(B::Interact(Kind::Player, 4.0))),
            trades(),
            trade(),
            gate(Mem::Breed, beh(B::MakeLove { birth: 0 }).lasts(350, 350)),
            full_look(),
            schedule(),
        ],
    );
    let f = s * 1.5;
    br.add(
        Activity::Panic,
        0,
        vec![
            (0, beh(B::CalmDown)),
            (1, beh(B::AwayFrom { mem: Mem::Hostile, speed: f, dist: 6.0 })),
            (1, beh(B::AwayFrom { mem: Mem::HurtByEntity, speed: f, dist: 6.0 })),
            (3, stroll(f, 2, 2)),
            minimal_look(),
        ],
    );
    br.add(Activity::Hide, 0, vec![(0, beh(B::Hidden { n: 0 })), (1, beh(B::Hide { radius: 32, speed: s * 1.25, close: 2 })), minimal_look()]);
}

// ---------------------------------------------------------------------------------------------
// What they carry
// ---------------------------------------------------------------------------------------------

fn item(n: &str) -> i32 {
    atomic_data::item_id_by_name(n).map_or(-1, |i| i as i32)
}

fn food_points(id: i32) -> i32 {
    match atomic_protocol::items::item_name(id) {
        "bread" => 4,
        "potato" | "carrot" | "beetroot" => 1,
        _ => 0,
    }
}

/// Slots of the inventory of a villager or trader.
const SLOTS: usize = 8;

impl Villager {
    /// `SimpleContainer.countItem`
    pub fn count(&self, id: i32) -> i32 {
        self.inventory.iter().filter(|s| s.item_id == id).map(|s| s.count as i32).sum()
    }

    /// `SimpleContainer.canAddItem`
    pub fn has_room(&self, s: &ItemStack) -> bool {
        self.inventory.len() < SLOTS || self.inventory.iter().any(|o| o.is_empty() || o.can_stack_with(s) && o.count < o.max_stack_size())
    }

    /// `SimpleContainer.addItem`: what did not fit.
    pub fn add_item(&mut self, mut s: ItemStack) -> ItemStack {
        let like = s;
        for o in self.inventory.iter_mut().filter(|o| !o.is_empty() && o.can_stack_with(&like)) {
            let n = (o.max_stack_size().saturating_sub(o.count)).min(s.count);
            o.count += n;
            s.count -= n;
        }
        if s.is_empty() || s.count == 0 {
            return ItemStack::EMPTY;
        }
        if let Some(o) = self.inventory.iter_mut().find(|o| o.is_empty()) {
            *o = s;
        } else if self.inventory.len() < SLOTS {
            self.inventory.push(s);
        } else {
            return s;
        }
        ItemStack::EMPTY
    }

    /// `SimpleContainer.removeItemType`
    fn remove(&mut self, id: i32, mut n: i32) {
        for s in self.inventory.iter_mut().rev().filter(|s| s.item_id == id) {
            let k = n.min(s.count as i32);
            shrink(s, k);
            n -= k;
        }
    }

    /// `countFoodPointsInInventory`
    fn food_carried(&self) -> i32 {
        self.inventory.iter().filter(|s| !s.is_empty()).map(|s| food_points(s.item_id) * s.count as i32).sum()
    }

    /// `eatAndDigestFood`
    fn eat_and_digest(&mut self) {
        let mut food = self.food as i32;
        'eat: for s in self.inventory.iter_mut() {
            let p = food_points(s.item_id);
            while p > 0 && !s.is_empty() {
                if food >= 12 {
                    break 'eat;
                }
                food += p;
                shrink(s, 1);
            }
        }
        self.food = (food - 12) as i8;
    }
}

fn shrink(s: &mut ItemStack, n: i32) {
    if n >= s.count as i32 {
        *s = ItemStack::EMPTY;
    } else {
        s.count -= n.max(0) as u8;
    }
}

/// `Villager.canBreed`
pub fn can_breed(m: &WorldMob) -> bool {
    m.age == 0 && m.sleeping().is_none() && villager(m).is_some_and(|v| m.def().name == "villager" && v.food as i32 + v.food_carried() >= 12)
}

/// `Villager.wantsToPickUp`
pub fn wants(m: &WorldMob, s: &ItemStack) -> bool {
    let Some(v) = villager(m) else { return false };
    let n = atomic_protocol::items::item_name(s.item_id);
    let farm = matches!(n, "bread" | "potato" | "carrot" | "wheat" | "wheat_seeds" | "beetroot" | "beetroot_seeds" | "torchflower_seeds" | "pitcher_pod");
    (farm || v.profession == FARMER && n == "bone_meal") && v.has_room(s)
}

fn plantable(id: i32) -> Option<&'static str> {
    // `villager_plantable_seeds`
    Some(match atomic_protocol::items::item_name(id) {
        "wheat_seeds" => "wheat",
        "potato" => "potatoes",
        "carrot" => "carrots",
        "beetroot_seeds" => "beetroots",
        "torchflower_seeds" => "torchflower_crop",
        "pitcher_pod" => "pitcher_crop",
        _ => return None,
    })
}

fn ripe(st: u16) -> bool {
    let age = get_property(st, "age").and_then(|a| a.parse::<i32>().ok()).unwrap_or(0);
    let max = match atomic_data::block_def_for_state(st).name {
        "beetroots" => 3,
        "torchflower_crop" => 2,
        _ => 7,
    };
    age >= max
}

fn is_crop(st: u16) -> bool {
    is_instance(st, BlockClass::CropBlock)
}

impl Cx<'_> {
    pub fn vm(&mut self) -> &mut Villager {
        villager_mut(self.mm()).expect("a villager")
    }

    fn set_hand(&mut self, s: ItemStack) {
        let m = self.mm();
        if s.is_empty() && m.equipment.is_none() {
            return;
        }
        m.equipment.get_or_insert_with(|| Box::new([ItemStack::EMPTY; 8]))[0] = s;
    }

    fn villager_near(&self, e: &Ent) -> bool {
        index_of(self.g, e.id).is_some_and(|i| self.g.mobs[i].def().name == "villager")
    }
}

/// `golemSpawnConditionsMet` and no golem seen lately
pub fn wants_golem(m: &WorldMob, now: i64) -> bool {
    brain(m).is_some_and(|b| !b.has(Mem::Golem) && b.time(Mem::LastSlept).is_some_and(|t| now - t < 24000))
}

/// `Villager.spawnGolemIfNeeded`
fn golem_if_needed(c: &mut Cx, least: usize) {
    let now = c.now as i64;
    if !wants_golem(c.m(), now) {
        return;
    }
    let b = c.bb();
    let near = |m: &WorldMob| {
        let (w, h, _) = super::dims(m);
        m.x + w / 2.0 > b.min[0] - 10.0
            && m.x - w / 2.0 < b.max[0] + 10.0
            && m.z + w / 2.0 > b.min[2] - 10.0
            && m.z - w / 2.0 < b.max[2] + 10.0
            && m.y + h > b.min[1] - 10.0
            && m.y < b.max[1] + 10.0
    };
    let around: Vec<i32> =
        c.g.mobs.iter().filter(|m| m.dimension == c.dim && m.def().name == "villager" && near(m)).map(|m| m.entity_id).collect();
    let willing = around.iter().filter(|i| index_of(c.g, **i).is_some_and(|i| wants_golem(&c.g.mobs[i], now))).count();
    if willing.min(5) < least {
        return;
    }
    let at = c.block();
    let mut r: Rng = c.rng().clone();
    let spawned = c.rt.summon_golem(c.g, c.dim, at, &mut r);
    *c.rng() = r;
    c.sync();
    if spawned {
        for id in around {
            if let Some(b) = brain_of(c.g, id) {
                golem_seen(b);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Behaviors
// ---------------------------------------------------------------------------------------------

pub fn shot(c: &mut Cx, b: &mut B) -> Option<bool> {
    let now = c.now as i64;
    Some(match b {
        B::CalmDown => {
            let close = someone(c, Mem::HurtByEntity).is_some_and(|e| c.dist2_to(&e) <= 36.0);
            if !(c.br().has(Mem::HurtBy) || c.br().has(Mem::Hostile) || close) {
                let day = c.g.day_time(c.dim);
                let b = c.brm();
                b.erase(Mem::HurtBy);
                b.erase(Mem::HurtByEntity);
                b.by_schedule(day, now);
            }
            true
        }
        B::PoiRivals => {
            let Some(site) = c.br().at(Mem::JobSite) else { return Some(false) };
            let Some(kind) = c.poi_at(site.1).map(|p| p.kind) else { return Some(true) };
            let mut winner = c.id;
            for id in c.br().crowd(Mem::Living).to_vec() {
                let Some(o) = index_of(c.g, id).map(|i| &c.g.mobs[i]) else { continue };
                let same = brain(o).and_then(|b| b.at(Mem::JobSite)) == Some(site);
                let Some(v) = villager(o).filter(|v| same && o.health > 0.0 && held_site(v.profession) >> kind & 1 != 0) else { continue };
                let best = index_of(c.g, winner).and_then(|i| villager(&c.g.mobs[i])).map_or(0, |v| v.xp);
                let loser = if best > v.xp { id } else { std::mem::replace(&mut winner, id) };
                if let Some(b) = brain_of(c.g, loser) {
                    b.erase(Mem::JobSite);
                }
            }
            true
        }
        B::YieldJobSite(speed) => {
            if c.m().is_baby || villager(c.m()).is_none_or(|v| v.profession != NONE) {
                return Some(false);
            }
            let Some((dim, p)) = c.br().at(Mem::PotentialJobSite) else { return Some(false) };
            let Some(kind) = c.poi_at(p).map(|p| p.kind) else { return Some(true) };
            let taker = c.br().crowd(Mem::Living).to_vec().into_iter().find(|id| {
                let Some(o) = index_of(c.g, *id).map(|i| &c.g.mobs[i]) else { return false };
                let (Some(v), Some(b)) = (villager(o), brain(o)) else { return false };
                if o.health <= 0.0 || b.has(Mem::PotentialJobSite) || held_site(v.profession) >> kind & 1 == 0 {
                    return false;
                }
                match b.at(Mem::JobSite) {
                    Some(j) => j.1 == p,
                    None => can_reach(c, *id, p, poi::valid_range(kind)),
                }
            });
            if let Some(id) = taker {
                let b = c.brm();
                b.erase(Mem::WalkTarget);
                b.erase(Mem::LookTarget);
                b.erase(Mem::PotentialJobSite);
                if let Some(b) = brain_of(c.g, id).filter(|b| !b.has(Mem::JobSite)) {
                    b.look_to(Spot::Block(p));
                    b.walk_to(Spot::Block(p), *speed, 1);
                    b.set(Mem::PotentialJobSite, Val::At(dim, p));
                }
            }
            true
        }
        B::TakeJob => {
            let Some((dim, p)) = c.br().at(Mem::PotentialJobSite) else { return Some(false) };
            let fresh = villager(c.m()).is_some_and(|v| v.new_in_village);
            if !c.near(p, 2.0) && !fresh {
                return Some(false);
            }
            let b = c.brm();
            b.erase(Mem::PotentialJobSite);
            b.set(Mem::JobSite, Val::At(dim, p));
            c.event(14);
            if villager(c.m()).is_some_and(|v| v.profession == NONE) {
                if let Some(k) = c.poi_at(p).map(|p| p.kind) {
                    let job = (0..PROFESSIONS.len() as u8).find(|j| held_site(*j) >> k & 1 != 0);
                    if let Some(j) = job {
                        c.vm().set_profession(j);
                    }
                }
            }
            true
        }
        B::LoseJob => {
            let v = c.vm();
            let lost = v.profession != NONE && v.profession != NITWIT && v.xp == 0 && v.level <= 1;
            if lost {
                v.set_profession(NONE);
            }
            lost
        }
        B::StrollToFarm { next } => {
            let l = c.br().places(Mem::SecondaryJobSite).to_vec();
            let Some((_, site)) = c.br().at(Mem::JobSite).filter(|_| !l.is_empty()) else { return Some(false) };
            let to = l[c.rng().int(l.len() as i32) as usize];
            if !c.near(site, 6.0) {
                return Some(false);
            }
            if now > *next {
                c.brm().walk_to(Spot::Block(to), 0.5, 1);
                *next = now + 100;
            }
            true
        }
        B::Tag => {
            if c.rng().int(10) != 0 {
                return Some(false);
            }
            let kids = c.br().crowd(Mem::Babies).to_vec();
            let chases = |c: &Cx, k: i32| index_of(c.g, k).and_then(|i| brain(&c.g.mobs[i])?.who(Mem::Interaction));
            if kids.iter().any(|k| chases(c, *k) == Some(c.id)) {
                for _ in 0..10 {
                    if let Some(p) = c.land_pos(20, 8) {
                        let p = BlockPos::new(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
                        if c.is_village(p) {
                            c.brm().walk_to(Spot::Block(p), 0.6, 0);
                            break;
                        }
                    }
                }
                return Some(true);
            }
            let mut chased: Vec<(i32, i32)> = Vec::new();
            for t in kids.iter().filter_map(|k| chases(c, *k)) {
                match chased.iter_mut().find(|x| x.0 == t) {
                    Some(x) => x.1 += 1,
                    None => chased.push((t, 1)),
                }
            }
            chased.sort_by_key(|x| x.1);
            if let Some(k) = chased.iter().find(|x| x.1 <= 5).map(|x| x.0).or(kids.first().copied()) {
                let b = c.brm();
                b.set(Mem::Interaction, Val::Who(k));
                b.look_to(Spot::Ent(k, true));
                b.walk_to(Spot::Ent(k, false), 0.6, 1);
            }
            true
        }
        B::Socialize => {
            let Some((d, p)) = c.br().at(Mem::Meeting) else { return Some(false) };
            if c.rng().int(100) != 0 || d != c.dim || !c.near(p, 4.0) || c.closest(|c, e| c.villager_near(e)).is_none() {
                return Some(false);
            }
            if let Some(e) = c.closest(|c, e| c.villager_near(e) && c.dist2_to(e) <= 32.0) {
                let b = c.brm();
                b.set(Mem::Interaction, Val::Who(e.id));
                b.look_to(Spot::Ent(e.id, true));
                b.walk_to(Spot::Ent(e.id, false), 0.3, 1);
            }
            true
        }
        _ => return None,
    })
}

/// Whether another villager finds a way to a point of interest.
fn can_reach(c: &mut Cx, id: i32, p: BlockPos, range: i32) -> bool {
    let Some(i) = index_of(c.g, id) else { return false };
    if c.g.mobs[i].ai.is_none() {
        return false;
    }
    let mut o = Cx { rt: c.rt, g: &mut *c.g, interner: c.interner, id, i, dim: c.dim, now: c.now };
    o.path_to_block(p, range).is_some_and(|p| p.reached)
}

fn hero(c: &Cx) -> Option<Ent> {
    let e = someone(c, Mem::Player)?;
    let hero = c.g.players.get(&e.id)?.vitals.effects.has(crate::combat::effect_id::HERO_OF_THE_VILLAGE);
    hero.then_some(e)
}

fn at_site(c: &Cx) -> bool {
    c.br().at(Mem::JobSite).is_some_and(|(d, p)| d == c.dim && c.near(p, 1.73))
}

pub(super) fn customer(c: &Cx) -> Option<Ent> {
    let e = c.ent(villager(c.m())?.customer?)?;
    let open = c.g.players.get(&e.id).is_some_and(|p| p.trading_with() == Some(c.id));
    (open && !c.ai().in_water && c.dist2_to(&e) <= 16.0).then_some(e)
}

/// The one it is in love with, when both could have a child.
fn mate(c: &mut Cx) -> Option<Ent> {
    let e = someone(c, Mem::Breed).filter(|e| c.villager_near(e) && e.alive)?;
    let ready = can_breed(c.m()) && index_of(c.g, e.id).is_some_and(|i| can_breed(&c.g.mobs[i]));
    (c.aware_of(e.id) && ready).then_some(e)
}

fn partner(c: &mut Cx) -> Option<Ent> {
    let e = someone(c, Mem::Interaction).filter(|e| c.villager_near(e) && e.alive)?;
    c.aware_of(e.id).then_some(e)
}

fn buyer(c: &Cx) -> Option<Ent> {
    someone(c, Mem::Interaction).filter(|e| e.player && e.alive && !c.m().is_baby && c.dist2_to(e) <= 17.0)
}

fn feet(c: &Cx, dx: i32, dy: i32, dz: i32) -> BlockPos {
    let p = c.pos();
    BlockPos::new((p[0] + dx as f64).floor() as i32, (p[1] + dy as f64).floor() as i32, (p[2] + dz as f64).floor() as i32)
}

fn farm_work(c: &Cx, p: BlockPos) -> bool {
    let st = c.state(p);
    is_crop(st) && ripe(st)
        || atomic_world::blocks::is_air(st) && is_instance(c.state(BlockPos::new(p.x, p.y - 1, p.z)), BlockClass::FarmBlock)
}

fn pick(c: &mut Cx, l: &[BlockPos]) -> Option<BlockPos> {
    (!l.is_empty()).then(|| l[c.rng().int(l.len() as i32) as usize])
}

/// A crop next to it that is not ripe yet.
fn unripe(c: &mut Cx) -> Option<BlockPos> {
    let b = c.block();
    let mut out = None;
    let mut n = 0;
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                let p = BlockPos::new(b.x + x, b.y + y, b.z + z);
                let st = c.state(p);
                if is_crop(st) && !ripe(st) {
                    n += 1;
                    if c.rng().int(n) == 0 {
                        out = Some(p);
                    }
                }
            }
        }
    }
    out
}

fn go_and_look(c: &mut Cx, p: BlockPos) {
    let b = c.brm();
    b.look_to(Spot::Block(p));
    b.walk_to(Spot::Block(p), 0.5, 1);
}

pub fn can_start(c: &mut Cx, b: &mut B) -> bool {
    let now = c.now as i64;
    match b {
        B::Panic => true,
        B::FollowCustomer(_) => customer(c).is_some(),
        B::GoToJobSite(_) => matches!(c.br().active, Activity::Idle | Activity::Work | Activity::Play),
        B::Work { last } => {
            if now - *last < 300 || c.rng().int(2) != 0 {
                return false;
            }
            *last = now;
            at_site(c)
        }
        B::Harvest { at, around, .. } => {
            if !c.mob_griefing() || !is_farmer(c.m()) {
                return false;
            }
            around.clear();
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let p = feet(c, x, y, z);
                        if farm_work(c, p) {
                            around.push(p);
                        }
                    }
                }
            }
            *at = pick(c, around);
            at.is_some()
        }
        B::Bonemeal { at, last, .. } => {
            let t = c.ai().tick_count as i64;
            if t % 10 != 0 || *last != 0 && *last + 160 > t || c.vm().count(item("bone_meal")) <= 0 {
                return false;
            }
            *at = unripe(c);
            at.is_some()
        }
        B::ShowTrades { .. } => buyer(c).is_some(),
        B::Gift { wait, .. } => {
            if hero(c).is_none() {
                return false;
            }
            if *wait > 0 {
                *wait -= 1;
                return false;
            }
            true
        }
        B::Trade { .. } => partner(c).is_some(),
        B::MakeLove { .. } => mate(c).is_some(),
        _ => false,
    }
}

pub fn start(c: &mut Cx, b: &mut B) {
    let now = c.now as i64;
    match b {
        B::Panic => {
            if c.br().has(Mem::HurtBy) || c.br().has(Mem::Hostile) {
                let b = c.brm();
                if b.active != Activity::Panic {
                    for m in [Mem::Path, Mem::WalkTarget, Mem::LookTarget, Mem::Breed, Mem::Interaction] {
                        b.erase(m);
                    }
                }
                b.enter(Activity::Panic);
            }
        }
        B::FollowCustomer(speed) => follow_customer(c, *speed),
        B::Work { .. } => {
            let b = c.brm();
            b.set(Mem::LastWorked, Val::Time(now));
            if let Some((_, p)) = b.at(Mem::JobSite) {
                b.look_to(Spot::Block(p));
            }
            let p = villager(c.m()).map_or(0, |v| v.profession);
            if station(p).is_some() {
                let pitch = super::sounds::voice_pitch(c);
                c.sound(&format!("entity.villager.work_{}", PROFESSIONS[p as usize]), 1.0, pitch);
            }
            if p == FARMER {
                compost(c);
            }
            c.rt.restock(c.g, c.id);
        }
        B::Harvest { at, next, .. } => {
            if let Some(p) = at.filter(|_| now > *next) {
                go_and_look(c, p);
            }
        }
        B::Bonemeal { at, next, worked, .. } => {
            if let Some(p) = *at {
                go_and_look(c, p);
            }
            c.set_hand(ItemStack::new(item("bone_meal"), 1));
            *next = now;
            *worked = 0;
        }
        B::ShowTrades { cycle, index, time, .. } => {
            look_at_partner(c);
            (*cycle, *index, *time) = (0, 0, 40);
        }
        B::Gift { given, since, .. } => {
            (*given, *since) = (false, now);
            if let Some(h) = hero(c) {
                let b = c.brm();
                b.set(Mem::Interaction, Val::Who(h.id));
                b.look_to(Spot::Ent(h.id, true));
            }
        }
        B::Trade { give } => {
            let Some(o) = c.br().who(Mem::Interaction) else { return };
            c.meet(o, 0.5, 2);
            let theirs = index_of(c.g, o).is_some_and(|i| is_farmer(&c.g.mobs[i]));
            let wanted = ["wheat", "wheat_seeds", "beetroot_seeds", "bone_meal"];
            *give = if theirs && !is_farmer(c.m()) { wanted.iter().map(|n| item(n)).collect() } else { Vec::new() };
        }
        B::MakeLove { birth } => {
            if let Some(o) = c.br().who(Mem::Breed) {
                c.meet(o, 0.5, 2);
                c.event(18);
                let p = atomic_protocol::packets::encode_entity_event(o, 18, c.rt.compression());
                c.g.to_watchers(o, p);
            }
            *birth = now + 275 + c.rng().int(50) as i64;
        }
        _ => {}
    }
}

fn follow_customer(c: &mut Cx, speed: f32) {
    if let Some(e) = customer(c) {
        let b = c.brm();
        b.walk_to(Spot::Ent(e.id, false), speed, 2);
        b.look_to(Spot::Ent(e.id, true));
    }
}

fn look_at_partner(c: &mut Cx) {
    let b = c.brm();
    if let Some(e) = b.who(Mem::Interaction) {
        b.look_to(Spot::Ent(e, true));
    }
}

pub fn goes_on(c: &mut Cx, b: &mut B) -> bool {
    match b {
        B::Panic => c.br().has(Mem::HurtBy) || c.br().has(Mem::Hostile),
        B::FollowCustomer(_) => customer(c).is_some(),
        B::GoToJobSite(_) => c.br().has(Mem::PotentialJobSite),
        B::Work { .. } => at_site(c),
        B::Harvest { worked, .. } => *worked < 200,
        B::Bonemeal { at, worked, .. } => *worked < 80 && at.is_some(),
        B::ShowTrades { time, .. } => buyer(c).is_some() && *time > 0,
        B::Gift { given, .. } => hero(c).is_some() && !*given,
        B::Trade { .. } => partner(c).is_some(),
        B::MakeLove { birth } => c.now as i64 <= *birth && mate(c).is_some(),
        _ => false,
    }
}

pub fn tick(c: &mut Cx, b: &mut B) {
    let now = c.now as i64;
    match b {
        B::Panic => {
            if now % 100 == 0 {
                golem_if_needed(c, 3);
            }
        }
        B::FollowCustomer(speed) => follow_customer(c, *speed),
        B::GoToJobSite(speed) => {
            let b = c.brm();
            if let Some((_, p)) = b.at(Mem::PotentialJobSite) {
                b.look_to(Spot::Block(p));
                b.walk_to(Spot::Block(p), *speed, 1);
            }
        }
        B::Harvest { at, around, next, worked } => harvest(c, at, around, next, worked),
        B::Bonemeal { at, next, worked, .. } => {
            let Some(p) = at.filter(|p| now >= *next && c.near(*p, 1.0)) else { return };
            let meal = item("bone_meal");
            if c.vm().count(meal) > 0 {
                let grown = c.rt.world_act(c.g, c.dim, c.interner, |w, cx| atomic_world::bonemeal::grow_crop(w, cx, p));
                if grown {
                    if let Some(s) = c.vm().inventory.iter_mut().find(|s| s.item_id == meal) {
                        shrink(s, 1);
                    }
                    c.g.level_event(c.dim, 1505, p, 15, false, c.rt.compression());
                    *at = unripe(c);
                    if let Some(p) = *at {
                        go_and_look(c, p);
                    }
                    *next = now + 40;
                }
            }
            *worked += 1;
        }
        B::ShowTrades { shown, held, cycle, index, time } => {
            look_at_partner(c);
            let hand = c.br().who(Mem::Interaction).and_then(|i| c.g.players.get(&i)).map_or(0, |p| p.inventory.hotbar_slot(p.held_slot).item_id);
            if *held != hand {
                *held = hand;
                shown.clear();
                if hand > 0 {
                    let seed = c.g.meta.world_age ^ (c.id as i64) << 32;
                    crate::vanilla::villager::ensure_offers(c.mm(), seed);
                    let l = villager(c.m()).and_then(|v| v.offers.as_ref());
                    for o in l.into_iter().flatten().filter(|o| o.uses < o.max_uses) {
                        if o.cost_a_id == hand || o.cost_b.is_some_and(|b| b.0 == hand) {
                            shown.push(o.result);
                        }
                    }
                    if let Some(s) = shown.first() {
                        *time = 900;
                        c.set_hand(*s);
                    }
                }
            }
            if shown.is_empty() {
                c.set_hand(ItemStack::EMPTY);
                *time = (*time).min(40);
            } else if shown.len() >= 2 {
                *cycle += 1;
                if *cycle >= 40 {
                    *cycle = 0;
                    *index = (*index + 1) % shown.len();
                    c.set_hand(shown[*index]);
                }
            }
            *time -= 1;
        }
        B::Gift { given, since, .. } => {
            let Some(h) = hero(c) else { return };
            c.brm().look_to(Spot::Ent(h.id, true));
            let (a, b) = (c.block(), h.block());
            if (a.x - b.x).pow(2) + (a.y - b.y).pow(2) + (a.z - b.z).pow(2) < 25 {
                if now - *since > 20 {
                    let p = villager(c.m()).map_or(0, |v| v.profession);
                    let table = match PROFESSIONS[p as usize] {
                        _ if c.m().is_baby => "baby_gift".to_string(),
                        _ if station(p).is_none() => "unemployed_gift".to_string(),
                        n => format!("{n}_gift"),
                    };
                    let who = crate::vanilla::drops::mob_who(c.m());
                    for s in c.rt.roll_at(c.g, &format!("gameplay/hero_of_the_village/{table}"), c.dim, a, who, ItemStack::EMPTY) {
                        c.throw(s, h.pos());
                    }
                    *given = true;
                }
            } else {
                let b = c.brm();
                b.look_to(Spot::Ent(h.id, true));
                b.walk_to(Spot::Ent(h.id, true), 0.5, 5);
            }
        }
        B::Trade { give } => {
            let Some(o) = someone(c, Mem::Interaction).filter(|e| c.dist2_to(e) <= 5.0) else { return };
            c.meet(o.id, 0.5, 2);
            gossip(c, o.id);
            let farmer = is_farmer(c.m());
            let hungry = index_of(c.g, o.id).and_then(|i| villager(&c.g.mobs[i])).is_some_and(|v| v.food_carried() < 12);
            if c.vm().food_carried() >= 24 && (farmer || hungry) {
                throw_half(c, |i| food_points(i) > 0, &o);
            }
            let wheat = item("wheat");
            if farmer && c.vm().count(wheat) > 32 {
                throw_half(c, |i| i == wheat, &o);
            }
            if !give.is_empty() {
                throw_half(c, |i| give.contains(&i), &o);
            }
        }
        B::MakeLove { birth } => {
            let Some(o) = someone(c, Mem::Breed).filter(|e| c.dist2_to(e) <= 5.0) else { return };
            c.meet(o.id, 0.5, 2);
            if now >= *birth {
                c.vm().eat_and_digest();
                if let Some(v) = index_of(c.g, o.id).and_then(|i| villager_mut(&mut c.g.mobs[i])) {
                    v.eat_and_digest();
                }
                give_birth(c, &o);
            } else if c.rng().int(35) == 0 {
                let p = atomic_protocol::packets::encode_entity_event(o.id, 12, c.rt.compression());
                c.g.to_watchers(o.id, p);
                c.event(12);
            }
        }
        _ => {}
    }
}

pub fn stop(c: &mut Cx, b: &mut B) {
    let now = c.now as i64;
    match b {
        B::FollowCustomer(_) => {
            let b = c.brm();
            b.erase(Mem::WalkTarget);
            b.erase(Mem::LookTarget);
        }
        B::GoToJobSite(_) => {
            if let Some((d, p)) = c.br().at(Mem::PotentialJobSite) {
                if d == c.dim {
                    c.index_pois(p, 0);
                }
                c.g.world_for_mut(d).release_poi(p);
            }
            c.brm().erase(Mem::PotentialJobSite);
        }
        B::Harvest { next, worked, .. } => {
            let b = c.brm();
            b.erase(Mem::LookTarget);
            b.erase(Mem::WalkTarget);
            (*worked, *next) = (0, now + 40);
        }
        B::Bonemeal { last, .. } => {
            c.set_hand(ItemStack::EMPTY);
            *last = c.ai().tick_count as i64;
        }
        B::ShowTrades { held, .. } => {
            c.brm().erase(Mem::Interaction);
            c.set_hand(ItemStack::EMPTY);
            *held = -1;
        }
        B::Gift { wait, .. } => {
            *wait = 600 + c.rng().int(6001);
            let b = c.brm();
            for m in [Mem::Interaction, Mem::WalkTarget, Mem::LookTarget] {
                b.erase(m);
            }
        }
        B::Trade { .. } => c.brm().erase(Mem::Interaction),
        B::MakeLove { .. } => c.brm().erase(Mem::Breed),
        _ => {}
    }
}

fn harvest(c: &mut Cx, at: &mut Option<BlockPos>, around: &mut Vec<BlockPos>, next: &mut i64, worked: &mut i32) {
    let now = c.now as i64;
    if at.is_some_and(|p| !c.near(p, 1.0)) {
        return;
    }
    if let Some(p) = at.filter(|_| now > *next) {
        let st = c.state(p);
        let below = c.state(BlockPos::new(p.x, p.y - 1, p.z));
        if is_crop(st) && ripe(st) && c.may_alter(p) {
            c.rt.destroy_block(c.g, c.dim, p, true, c.interner);
        }
        if atomic_world::blocks::is_air(st) && is_instance(below, BlockClass::FarmBlock) {
            let seed = c.vm().inventory.iter().position(|s| !s.is_empty() && plantable(s.item_id).is_some());
            if let Some(k) = seed.filter(|_| c.may_alter(p)) {
                let crop = plantable(c.vm().inventory[k].item_id).and_then(atomic_data::default_state_by_name).unwrap_or(0);
                c.set_block(p, crop, 3);
                let mid = (p.x as f64, p.y as f64, p.z as f64);
                c.g.play_sound(c.dim, mid, "item.crop.plant", 4, 1.0, 1.0, None, c.rt.compression());
                shrink(&mut c.vm().inventory[k], 1);
            }
        }
        if is_crop(st) && !ripe(st) {
            around.retain(|q| *q != p);
            *at = pick(c, around);
            if let Some(p) = *at {
                *next = now + 20;
                go_and_look(c, p);
            }
        }
    }
    *worked += 1;
}

/// `WorkAtComposter.useWorkstation`
fn compost(c: &mut Cx) {
    let Some((_, p)) = c.br().at(Mem::JobSite) else { return };
    let level = |st: u16| get_property(st, "level").and_then(|l| l.parse::<i32>().ok()).unwrap_or(0);
    let mut st = c.state(p);
    if atomic_data::block_def_for_state(st).name != "composter" {
        return;
    }
    // makeBread
    let (wheat, bread) = (item("wheat"), item("bread"));
    let v = c.vm();
    if v.count(bread) <= 36 {
        let n = (v.count(wheat) / 3).min(3);
        if n > 0 {
            v.remove(wheat, n * 3);
            let left = v.add_item(ItemStack::new(bread, n as u8));
            if !left.is_empty() {
                let q = c.pos();
                c.rt.spawn_dropped_item_locked(c.g, c.dim, left, q[0], q[1] + 0.5, q[2]);
            }
        }
    }
    if level(st) == 8 {
        c.rt.empty_composter(c.g, c.dim, p, c.interner);
        st = c.state(p);
    }
    let before = st;
    let kinds = [item("wheat_seeds"), item("beetroot_seeds")];
    let mut had = [0; 2];
    let mut left = 20;
    'slots: for k in (0..c.vm().inventory.len()).rev() {
        let s = c.vm().inventory[k];
        let Some(j) = kinds.iter().position(|i| *i == s.item_id).filter(|_| !s.is_empty()) else { continue };
        had[j] += s.count as i32;
        let n = (had[j] - 10).min(left).min(s.count as i32);
        if n <= 0 {
            continue;
        }
        left -= n;
        for _ in 0..n {
            let l = level(c.state(p));
            if l < 7 {
                c.rt.compost(c.g, c.dim, p, l, &s);
                shrink(&mut c.vm().inventory[k], 1);
            }
            if level(c.state(p)) == 7 {
                break 'slots;
            }
        }
        if left <= 0 {
            break;
        }
    }
    let changed = c.state(p) != before;
    c.g.level_event(c.dim, 1500, p, changed as i32, false, c.rt.compression());
}

/// `Villager.gossip`
fn gossip(c: &mut Cx, other: i32) {
    let now = c.now as i64;
    let ready = |t: i64| now < t || now >= t + 1200;
    let Some(j) = index_of(c.g, other) else { return };
    let theirs = match villager(&c.g.mobs[j]).filter(|v| ready(v.last_gossip)) {
        Some(v) if villager(c.m()).is_some_and(|v| ready(v.last_gossip)) => v.gossip.clone(),
        _ => return,
    };
    let mut r = c.rng().clone();
    c.vm().hear(&theirs, &mut r);
    *c.rng() = r;
    c.vm().last_gossip = now;
    if let Some(v) = villager_mut(&mut c.g.mobs[j]) {
        v.last_gossip = now;
    }
    golem_if_needed(c, 5);
}

/// `TradeWithVillager.throwHalfStack`
fn throw_half(c: &mut Cx, f: impl Fn(i32) -> bool, to: &Ent) {
    let mut out = ItemStack::EMPTY;
    for s in c.vm().inventory.iter_mut().filter(|s| !s.is_empty() && f(s.item_id)) {
        let n = match s.count {
            n if n > s.max_stack_size() / 2 => n / 2,
            n if n > 24 => n - 24,
            _ => continue,
        };
        out = ItemStack::new(s.item_id, n);
        shrink(s, n as i32);
        break;
    }
    c.throw(out, to.pos());
}

/// `VillagerMakeLove.tryToGiveBirth`
fn give_birth(c: &mut Cx, o: &Ent) {
    let at = c.block();
    c.index_pois(at, 48);
    let beds = c.w().pois_near(at, 48, Occupancy::HasSpace, |k| k == poi::HOME);
    let bed = beds.into_iter().map(|b| b.pos).find(|b| c.path_to_block(*b, 1).is_some_and(|p| p.reached));
    let Some(bed) = bed else {
        let p = atomic_protocol::packets::encode_entity_event(o.id, 13, c.rt.compression());
        c.g.to_watchers(o.id, p);
        return c.event(13);
    };
    let dim = c.dim;
    c.g.world_for_mut(dim).take_poi(bed);
    let r = c.rng().f64();
    let of = |c: &Cx, id: i32| index_of(c.g, id).and_then(|i| villager(&c.g.mobs[i])).map_or(2, |v| v.kind);
    let kind = if r < 0.5 { kind_of_biome(c.w().biome(at)) } else if r < 0.75 { of(c, c.id) } else { of(c, o.id) };
    let p = c.pos();
    let mut m = WorldMob::new(c.rt.alloc_entity_id(), Uuid::new_v4(), c.m().entity_type_id, dim, p[0], p[1], p[2]);
    m.age = -24000;
    m.is_baby = true;
    if let Some(v) = villager_mut(&mut m) {
        v.kind = kind;
    }
    m.let_pick_up();
    if let Some(b) = brain_mut(&mut m) {
        b.set(Mem::Home, Val::At(dim, bed));
    }
    c.mm().age = 6000;
    if let Some(i) = index_of(c.g, o.id) {
        c.g.mobs[i].age = 6000;
    }
    c.rt.add_mob(c.g, m);
    c.g.survival_dirty = true;
    // The hearts of the child are lost on clients that do not know it yet.
}

/// `VillagerType.byBiome`
pub fn kind_of_biome(b: u8) -> u8 {
    match atomic_world::worldgen::biome::biome_name(b) {
        "badlands" | "desert" | "eroded_badlands" | "wooded_badlands" => 0,
        "bamboo_jungle" | "jungle" | "sparse_jungle" => 1,
        "savanna_plateau" | "savanna" | "windswept_savanna" => 3,
        "deep_frozen_ocean" | "frozen_ocean" | "frozen_river" | "ice_spikes" | "snowy_beach" | "snowy_taiga" | "snowy_plains" | "grove"
        | "snowy_slopes" | "frozen_peaks" | "jagged_peaks" => 4,
        "swamp" | "mangrove_swamp" => 5,
        "old_growth_spruce_taiga" | "old_growth_pine_taiga" | "windswept_gravelly_hills" | "windswept_hills" | "taiga" | "windswept_forest" => 6,
        _ => 2,
    }
}

/// Who saw it die talks about it (`Villager.tellWitnessesThatIWasMurdered`), and what it held is
/// free again.
pub fn died(g: &mut crate::tenant::TenantInner, dead: &WorldMob, by: Option<i32>) {
    let Some(b) = brain(dead) else { return };
    for (d, p) in b.held().collect::<Vec<_>>() {
        g.world_for_mut(d).release_poi(p);
    }
    let by = by.and_then(|i| g.players.get(&i).map(|p| p.uuid).or_else(|| index_of(g, i).map(|i| g.mobs[i].uuid)));
    let Some(by) = by else { return };
    let w = dead.def();
    let eye = [dead.x, dead.y + super::dims(dead).2, dead.z];
    for id in b.crowd(Mem::Living).to_vec() {
        let Some(i) = index_of(g, id) else { continue };
        let m = &g.mobs[i];
        if m.def().name != w.name || m.health <= 0.0 {
            continue;
        }
        let to = [m.x, m.y + super::dims(m).2, m.z];
        let sees = g.world_for(dead.dimension).is_some_and(|w| atomic_world::physics::clip_blocks(w, eye, to).is_none());
        if let Some(v) = villager_mut(&mut g.mobs[i]).filter(|_| sees) {
            v.gossip(by, crate::vanilla::villager::MAJOR_NEGATIVE, 25);
        }
    }
}
