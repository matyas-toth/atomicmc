//! Villagers and wandering traders: professions and levels, what they offer, prices, gossip and
//! restocking (`Villager`, `AbstractVillager`, `VillagerTrades`, `GossipContainer`).

use super::cmd_data::item_from_nbt;
use super::entity_nbt::{item_nbt, uuid_tag};
use super::menus;
use super::mob_interact::R;
use super::nbt::{Compound, Tag};
use crate::mob::meta::{PROFESSIONS, VILLAGER_TYPES};
use crate::mob_ai::WorldMob;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::packets::{encode_entity_event, encode_merchant_offers, MerchantOfferWire};
use atomic_world::worldgen::random::{LegacyRandom, RandomSource};
use atomic_world::{loot, vdata};
use serde_json::Value;
use uuid::Uuid;

/// `GossipType`: name, weight, maximum, loss per day.
const GOSSIP: [(&str, i32, i32, i32); 5] = [
    ("major_negative", -5, 100, 10),
    ("minor_negative", -1, 200, 20),
    ("minor_positive", 1, 25, 1),
    ("major_positive", 5, 20, 0),
    ("trading", 1, 25, 2),
];
pub const MAJOR_NEGATIVE: usize = 0;
pub const MINOR_NEGATIVE: usize = 1;
const MINOR_POSITIVE: usize = 2;
const MAJOR_POSITIVE: usize = 3;
const TRADING: usize = 4;

/// Experience at which each level ends.
const LEVEL_XP: [i32; 5] = [10, 70, 150, 250, i32::MAX];

/// What villagers, zombie villagers and wandering traders have on top of other mobs.
#[derive(Debug, Clone)]
pub struct Villager {
    /// Index into [`VILLAGER_TYPES`] and [`PROFESSIONS`].
    pub kind: u8,
    pub profession: u8,
    pub level: u8,
    pub xp: i32,
    pub food: i8,
    pub gossip: Vec<(Uuid, [i32; 5])>,
    pub last_restock: i64,
    pub last_decay: i64,
    pub restocks: i32,
    /// `lastRestockCheckDayTime`
    last_check: i64,
    pub offers: Option<Vec<MerchantOfferWire>>,
    pub inventory: Vec<ItemStack>,
    /// `DATA_UNHAPPY_COUNTER`
    pub unhappy: i32,
    /// Ticks until the villager reacts to a trade, and whether it moves up then.
    update: i32,
    promote: bool,
    traded: Option<i32>,
    /// Who has the screen open.
    pub customer: Option<i32>,
    /// Came with a village and takes the first job it finds (`assignProfessionWhenSpawned`).
    pub new_in_village: bool,
    /// `lastGossipTime`
    pub last_gossip: i64,
}

impl Default for Villager {
    fn default() -> Self {
        Villager {
            kind: 2,
            profession: 0,
            level: 1,
            xp: 0,
            food: 0,
            gossip: Vec::new(),
            last_restock: 0,
            last_decay: 0,
            restocks: 0,
            last_check: 0,
            offers: None,
            inventory: Vec::new(),
            unhappy: 0,
            update: 0,
            promote: false,
            traded: None,
            customer: None,
            new_in_village: false,
            last_gossip: 0,
        }
    }
}

impl Villager {
    /// `GossipContainer.add`
    pub fn gossip(&mut self, about: Uuid, kind: usize, n: i32) {
        let i = self.gossip.iter().position(|g| g.0 == about).unwrap_or_else(|| {
            self.gossip.push((about, [0; 5]));
            self.gossip.len() - 1
        });
        let v = &mut self.gossip[i].1[kind];
        let sum = *v + n;
        let max = GOSSIP[kind].2;
        *v = if sum > max { max.max(*v).min(max) } else { sum };
        if *v < 2 {
            *v = 0;
        }
        self.gossip.retain(|g| g.1 != [0; 5]);
    }

    /// `getPlayerReputation`
    pub fn reputation(&self, of: Uuid) -> i32 {
        self.gossip.iter().find(|g| g.0 == of).map_or(0, |g| g.1.iter().zip(GOSSIP).map(|(v, t)| v * t.1).sum())
    }

    /// `GossipContainer.transferFrom`: up to ten things somebody else has to say.
    pub fn hear(&mut self, of: &[(Uuid, [i32; 5])], r: &mut crate::mob::Rng) {
        let l: Vec<(Uuid, usize, i32)> =
            of.iter().flat_map(|(u, v)| v.iter().enumerate().filter(|x| *x.1 != 0).map(|(k, n)| (*u, k, *n))).collect();
        let mut sums = Vec::new();
        let mut sum = 0;
        for (_, k, n) in &l {
            sum += (n * GOSSIP[*k].1).abs();
            sums.push(sum);
        }
        if sum == 0 {
            return;
        }
        let mut heard: Vec<usize> = (0..10)
            .map(|_| {
                let x = r.int(sum);
                sums.partition_point(|s| *s <= x)
            })
            .collect();
        heard.sort_unstable();
        heard.dedup();
        for (who, k, n) in heard.into_iter().map(|i| l[i]) {
            // decayPerTransfer; what is known already is not added up
            let n = n - [10, 20, 5, 20, 20][k];
            if n < 2 {
                continue;
            }
            let i = self.gossip.iter().position(|g| g.0 == who).unwrap_or_else(|| {
                self.gossip.push((who, [0; 5]));
                self.gossip.len() - 1
            });
            let v = &mut self.gossip[i].1[k];
            *v = n.max(*v);
        }
    }

    fn decay(&mut self) {
        for (_, v) in &mut self.gossip {
            for (n, t) in v.iter_mut().zip(GOSSIP) {
                *n = if *n - t.3 < 2 { 0 } else { *n - t.3 };
            }
        }
        self.gossip.retain(|g| g.1 != [0; 5]);
    }

    /// `setVillagerData`: another profession has other offers.
    pub fn set_profession(&mut self, p: u8) {
        if self.profession != p {
            self.offers = None;
        }
        self.profession = p;
    }

    pub fn name_key(&self) -> String {
        format!("entity.minecraft.villager.{}", PROFESSIONS[self.profession as usize])
    }
}

pub fn villager(m: &WorldMob) -> Option<&Villager> {
    m.keep.as_ref()?.villager.as_deref()
}

pub fn villager_mut(m: &mut WorldMob) -> Option<&mut Villager> {
    m.keep.as_mut()?.villager.as_deref_mut()
}

pub fn has_trade_data(kind: &str) -> bool {
    matches!(kind, "villager" | "zombie_villager" | "wandering_trader")
}

/// `onReputationEventFrom(ZOMBIE_VILLAGER_CURED)`
pub fn cured(m: &mut WorldMob, by: Uuid) {
    if let Some(v) = villager_mut(m) {
        v.gossip(by, MAJOR_POSITIVE, 20);
        v.gossip(by, MINOR_POSITIVE, 25);
    }
}

// ---------------------------------------------------------------------------------------------
// Offers
// ---------------------------------------------------------------------------------------------

/// `getModifiedCostCount`
pub fn price(o: &MerchantOfferWire) -> i32 {
    let more = ((o.cost_a_count * o.demand) as f32 * o.price_multiplier).floor().max(0.0) as i32;
    (o.cost_a_count + o.special_price + more).clamp(1, atomic_data::item_def(o.cost_a_id as u16).max_stack as i32)
}

/// `satisfiedBy`
pub fn pays(o: &MerchantOfferWire, a: &ItemStack, b: &ItemStack) -> bool {
    let first = !a.is_empty() && a.item_id == o.cost_a_id && a.count as i32 >= price(o) && (!o.water || a.potion() == Some(0));
    first
        && match o.cost_b {
            Some((id, n)) => !b.is_empty() && b.item_id == id && b.count as i32 >= n,
            None => b.is_empty(),
        }
}

fn stack(n: &str, count: i32) -> ItemStack {
    atomic_data::item_id_by_name(n).map_or(ItemStack::EMPTY, |i| ItemStack::new(i as i32, count as u8))
}

fn offer(cost: (&str, i32), b: Option<(&str, i32)>, result: ItemStack, max_uses: i32, xp: i32, price_multiplier: f32) -> MerchantOfferWire {
    let id = |n: &str| atomic_data::item_id_by_name(n).unwrap_or(0) as i32;
    let water = cost.0 == "water_potion";
    MerchantOfferWire {
        cost_a_id: id(if water { "potion" } else { cost.0 }),
        cost_a_count: cost.1,
        water,
        cost_b: b.map(|(n, c)| (id(n), c)),
        result,
        uses: 0,
        max_uses,
        xp,
        reward_exp: true,
        special_price: 0,
        price_multiplier,
        demand: 0,
    }
}

/// `ItemListing.getOffer` of an entry of `villager_trades`.
fn listing(l: &Value, village: &str, r: &mut dyn RandomSource) -> Option<MerchantOfferWire> {
    let a = l.as_array()?;
    let n = |i: usize, d: i32| a.get(i).and_then(Value::as_i64).map_or(d, |v| v as i32);
    // Items that have to be stacks already come as ["ItemStack", name].
    let s = |i: usize| a.get(i).and_then(|v| v.as_str().or_else(|| v[1].as_str())).unwrap_or("");
    let f = |i: usize, d: f32| a.get(i).and_then(Value::as_f64).map_or(d, |v| v as f32);
    Some(match s(0) {
        "EmeraldForItems" => match a.get(1)?.as_str()? {
            // Costs with components come without a count
            "water_potion" => offer(("water_potion", 1), None, stack("emerald", n(4, 1)), n(2, 12), n(3, 1), 0.05),
            item => offer((item, n(2, 1)), None, stack("emerald", n(5, 1)), n(3, 12), n(4, 1), 0.05),
        },
        "ItemsForEmeralds" => {
            let mut out = match s(1).strip_prefix("potion:") {
                Some(p) => {
                    let mut i = stack("potion", 1);
                    i.set_potion(atomic_data::POTIONS.iter().find(|d| d.name == p).map(|d| d.id));
                    i
                }
                None => stack(s(1), 1),
            };
            out.count = n(3, 1) as u8;
            // Without a number of uses it is twelve times.
            let (uses, xp) = if a.len() == 5 { (12, n(4, 1)) } else { (n(4, 12), n(5, 1)) };
            offer(("emerald", n(2, 1)), None, out, uses, xp, f(6, 0.05))
        }
        "ItemsAndEmeraldsToItems" => offer(("emerald", n(3, 1)), Some((s(1), n(2, 1))), stack(s(4), n(5, 1)), n(6, 12), n(7, 1), f(8, 0.05)),
        "SuspiciousStewForEmerald" => {
            let e = atomic_data::status_effect_by_name(s(1))?.id;
            let mut out = stack("suspicious_stew", 1);
            out.modify_extra(|x| x.stew_effects = vec![(e, n(2, 160))]);
            offer(("emerald", 1), None, out, 12, n(3, 1), 0.05)
        }
        "EnchantedItemForEmeralds" => {
            let level = 5 + r.next_int(15);
            let out = loot::enchant_item(r, stack(s(1), 1), level, &loot::enchantment_tag("on_traded_equipment"));
            offer(("emerald", (n(2, 1) + level).min(64)), None, out, n(3, 12), n(4, 1), f(5, 0.05))
        }
        "EnchantBookForEmeralds" => {
            let all = loot::enchantment_tag("tradeable");
            let e = *all.get(r.next_int(all.len() as i32) as usize)?;
            let name = atomic_data::ENCHANTMENTS.iter().find(|x| x.id == e)?.name;
            let max = vdata::require(&format!("enchantment/{name}"))["max_level"].as_i64().unwrap_or(1) as i32;
            let level = r.next_between(1, max);
            let mut cost = 2 + r.next_int(5 + level * 10) + 3 * level;
            if loot::enchantment_tag("double_trade_price").contains(&e) {
                cost *= 2;
            }
            let mut out = stack("enchanted_book", 1);
            out.set_stored_enchant(e, level as u8);
            offer(("emerald", cost.min(64)), Some(("book", 1)), out, 12, n(1, 1), 0.2)
        }
        "DyedArmorForEmeralds" => {
            let mut dyes = vec![r.next_int(16) as u8];
            if r.next_f32() > 0.7 {
                dyes.push(r.next_int(16) as u8);
            }
            if r.next_f32() > 0.8 {
                dyes.push(r.next_int(16) as u8);
            }
            let mut out = stack(s(1), 1);
            out.set_dyed_color(Some(mix_dyes(None, &dyes)));
            offer(("emerald", n(2, 1)), None, out, n(3, 12), n(4, 1), 0.2)
        }
        "TippedArrowForItemsAndEmeralds" => {
            let brewable = |id: u8| atomic_data::BREWING_RECIPES.iter().any(|b| b.to_potion == id);
            let all: Vec<u8> = atomic_data::POTIONS.iter().filter(|p| p.effect_len > 0 && brewable(p.id)).map(|p| p.id).collect();
            let mut out = stack(s(3), n(4, 1));
            out.set_potion(Some(all[r.next_int(all.len() as i32) as usize]));
            offer(("emerald", n(5, 1)), Some((s(1), n(2, 1))), out, n(6, 12), n(7, 1), 0.05)
        }
        "EmeraldsForVillagerTypeItem" => {
            let l = a.get(4)?.as_array()?;
            let i = l.iter().position(|v| v.as_str() == Some(village))?;
            offer((l.get(i + 1)?.as_str()?, n(1, 1)), None, stack("emerald", 1), n(2, 12), n(3, 1), 0.05)
        }
        "oneTradeInBiomes" => return if a[2..].iter().any(|v| v.as_str() == Some(village)) { listing(&a[1], village, r) } else { None },
        "TreasureMapForEmeralds" => {
            // Where to is looked up once somebody sees the offer.
            let mut out = stack("map", 1);
            out.set_component("atomic_explore", &format!("{{to:\"{}\",mark:\"{}\",zoom:2,radius:100}}", s(2), s(4)));
            out.set_component("item_name", &format!("{{translate:\"{}\"}}", s(3)));
            offer(("emerald", n(1, 1)), Some(("compass", 1)), out, n(5, 12), n(6, 1), 0.2)
        }
        _ => return None,
    })
}

/// `DyedItemColor.applyDyes`
pub fn mix_dyes(old: Option<u32>, dyes: &[u8]) -> u32 {
    const COLORS: [u32; 16] = [
        16383998, 16351261, 13061821, 3847130, 16701501, 8439583, 15961002, 4673362, 10329495, 1481884, 8991416, 3949738, 8606770, 6192150, 11546150, 1908001,
    ];
    let (mut sum, mut bright, mut n) = ([0u32; 3], 0, 0);
    for c in old.into_iter().chain(dyes.iter().map(|d| COLORS[*d as usize & 15])) {
        let p = [c >> 16 & 255, c >> 8 & 255, c & 255];
        (0..3).for_each(|i| sum[i] += p[i]);
        bright += p[0].max(p[1]).max(p[2]);
        n += 1;
    }
    if n == 0 {
        return 0;
    }
    let avg = sum.map(|s| s / n);
    let k = bright as f32 / n as f32;
    let top = avg[0].max(avg[1]).max(avg[2]) as f32;
    let c = avg.map(|v| (v as f32 * k / top) as u32);
    c[0] << 16 | c[1] << 8 | c[2]
}

/// `addOffersFromItemListings`
fn add_offers(out: &mut Vec<MerchantOfferWire>, from: &Value, amount: usize, village: &str, r: &mut dyn RandomSource) {
    let mut l: Vec<&Value> = from.as_array().into_iter().flatten().collect();
    let mut n = 0;
    while n < amount && !l.is_empty() {
        let k = r.next_int(l.len() as i32) as usize;
        if let Some(o) = listing(l.remove(k), village, r) {
            out.push(o);
            n += 1;
        }
    }
}

/// `getOffers`: made up when somebody first asks.
pub fn ensure_offers(m: &mut WorldMob, seed: i64) {
    let trader = m.def().name == "wandering_trader";
    let Some(v) = villager_mut(m).filter(|v| v.offers.is_none()) else { return };
    let mut l = Vec::new();
    if trader {
        let mut r = LegacyRandom::new(seed);
        for pool in vdata::require("villager_trades")["wandering_trader"].as_array().into_iter().flatten() {
            add_offers(&mut l, &pool[0], pool[1].as_u64().unwrap_or(0) as usize, "", &mut r);
        }
    }
    v.offers = Some(l);
    if !trader {
        update_trades(v, seed);
    }
}

/// `Villager.updateTrades`: two more offers of the current level.
fn update_trades(v: &mut Villager, seed: i64) {
    let mut r = LegacyRandom::new(seed);
    let from = &vdata::require("villager_trades")[PROFESSIONS[v.profession as usize]][(v.level as usize).to_string()];
    let village = VILLAGER_TYPES[v.kind as usize];
    let mut l = v.offers.take().unwrap_or_default();
    add_offers(&mut l, from, 2, village, &mut r);
    v.offers = Some(l);
}

fn cost_tag(id: i32, n: i32, water: bool) -> Tag {
    let mut s = ItemStack::new(id, n.clamp(1, 127) as u8);
    if water {
        s.set_potion(Some(0));
    }
    Tag::Compound(item_nbt(&s))
}

fn offers_tag(l: &[MerchantOfferWire]) -> Tag {
    let all = l.iter().map(|o| {
        let mut c = Compound::new();
        c.put("buy", cost_tag(o.cost_a_id, o.cost_a_count, o.water));
        if let Some((id, n)) = o.cost_b {
            c.put("buyB", cost_tag(id, n, false));
        }
        c.put("sell", Tag::Compound(item_nbt(&o.result)));
        for (k, v, d) in [("uses", o.uses, 0), ("maxUses", o.max_uses, 4), ("specialPrice", o.special_price, 0), ("demand", o.demand, 0), ("xp", o.xp, 1)] {
            if v != d {
                c.put(k, Tag::Int(v));
            }
        }
        if !o.reward_exp {
            c.put("rewardExp", Tag::Byte(0));
        }
        if o.price_multiplier != 0.0 {
            c.put("priceMultiplier", Tag::Float(o.price_multiplier));
        }
        Tag::Compound(c)
    });
    let mut c = Compound::new();
    c.put("Recipes", Tag::List(all.collect()));
    Tag::Compound(c)
}

fn offers_from(t: &Tag) -> Option<Vec<MerchantOfferWire>> {
    let Some(Tag::List(l)) = t.as_compound()?.get("Recipes") else { return None };
    let one = |c: &Compound| {
        let item = |k: &str| c.get(k).and_then(Tag::as_compound).and_then(item_from_nbt);
        let n = |k: &str, d: i32| c.get(k).and_then(Tag::as_f64).map_or(d, |v| v as i32);
        let a = item("buy")?;
        Some(MerchantOfferWire {
            cost_a_id: a.item_id,
            cost_a_count: a.count as i32,
            water: a.potion() == Some(0),
            cost_b: item("buyB").map(|b| (b.item_id, b.count as i32)),
            result: item("sell")?,
            uses: n("uses", 0),
            max_uses: n("maxUses", 4),
            xp: n("xp", 1),
            reward_exp: n("rewardExp", 1) != 0,
            special_price: n("specialPrice", 0),
            price_multiplier: c.get("priceMultiplier").and_then(Tag::as_f64).unwrap_or(0.0) as f32,
            demand: n("demand", 0),
        })
    };
    Some(l.iter().filter_map(Tag::as_compound).filter_map(one).collect())
}

/// `readAdditionalSaveData`
pub fn load(m: &mut WorldMob, nbt: &Compound) {
    let num = |k: &str| nbt.get(k).and_then(Tag::as_f64);
    let Some(v) = villager_mut(m) else { return };
    if let Some(Tag::Compound(c)) = nbt.get("VillagerData") {
        let word = |k: &str, l: &[&str], d: u8| {
            let s = c.get(k).and_then(Tag::as_str).unwrap_or("").trim_start_matches("minecraft:");
            l.iter().position(|x| *x == s).map_or(d, |i| i as u8)
        };
        v.kind = word("type", &VILLAGER_TYPES, 2);
        v.set_profession(word("profession", &PROFESSIONS, 0));
        v.level = c.get("level").and_then(Tag::as_f64).unwrap_or(1.0).max(1.0) as u8;
    }
    if let Some(x) = num("Xp") {
        v.xp = x as i32;
    }
    if let Some(x) = num("FoodLevel") {
        v.food = x as i8;
    }
    if let Some(x) = num("LastRestock") {
        v.last_restock = x as i64;
    }
    if let Some(x) = num("LastGossipDecay") {
        v.last_decay = x as i64;
    }
    if let Some(x) = num("RestocksToday") {
        v.restocks = x as i32;
    }
    if let Some(o) = nbt.get("Offers").and_then(offers_from) {
        v.offers = Some(o);
    }
    if let Some(Tag::List(l)) = nbt.get("Inventory") {
        v.inventory = l.iter().filter_map(Tag::as_compound).filter_map(item_from_nbt).collect();
    }
    v.new_in_village |= num("AssignProfessionWhenSpawned") == Some(1.0);
    if let Some(Tag::List(l)) = nbt.get("Gossips") {
        v.gossip.clear();
        for c in l.iter().filter_map(Tag::as_compound) {
            let Some(Tag::IntArray(a)) = c.get("Target") else { continue };
            let who = Uuid::from_u128(a.iter().fold(0u128, |u, x| u << 32 | *x as u32 as u128));
            let kind = GOSSIP.iter().position(|g| Some(g.0) == c.get("Type").and_then(Tag::as_str));
            if let Some(k) = kind {
                v.gossip(who, k, c.get("Value").and_then(Tag::as_f64).unwrap_or(0.0) as i32);
            }
        }
    }
    let seed = m.uuid.as_u128() as i64;
    if m.def().name != "zombie_villager" {
        ensure_offers(m, seed);
    }
    if let (Some(b), Some(t)) = (crate::mob::brain::brain_mut(m), nbt.get("Brain")) {
        b.load(t);
    }
    if let Some(Tag::IntArray(p)) = nbt.get("sleeping_pos") {
        if let (&[x, y, z], Some(k)) = (&p[..], m.keep.as_mut().filter(|k| k.brain.is_some())) {
            k.sleeping = Some(atomic_protocol::types::BlockPos::new(x, y, z));
        }
    }
}

/// `addAdditionalSaveData`; `known` tells which keys this kind has.
pub fn save(m: &WorldMob, c: &mut Compound) {
    let Some(v) = villager(m) else { return };
    let kind = m.def().name;
    if kind != "wandering_trader" {
        let mut d = Compound::new();
        d.put("type", Tag::String(format!("minecraft:{}", VILLAGER_TYPES[v.kind as usize])));
        d.put("profession", Tag::String(format!("minecraft:{}", PROFESSIONS[v.profession as usize])));
        d.put("level", Tag::Int(v.level as i32));
        c.put("VillagerData", Tag::Compound(d));
        c.put("Xp", Tag::Int(v.xp));
        let l: Vec<Tag> = v
            .gossip
            .iter()
            .flat_map(|(who, n)| n.iter().zip(GOSSIP).filter(|(n, _)| **n != 0).map(|(n, t)| (*who, t.0, *n)))
            .map(|(who, t, n)| {
                let mut g = Compound::new();
                g.put("Target", uuid_tag(who));
                g.put("Type", Tag::String(t.to_string()));
                g.put("Value", Tag::Int(n));
                Tag::Compound(g)
            })
            .collect();
        if kind == "villager" || !l.is_empty() {
            c.put("Gossips", Tag::List(l));
        }
    }
    if kind == "villager" {
        c.put("FoodLevel", Tag::Byte(v.food));
        c.put("LastRestock", Tag::Long(v.last_restock));
        c.put("LastGossipDecay", Tag::Long(v.last_decay));
        c.put("RestocksToday", Tag::Int(v.restocks));
        if v.new_in_village {
            c.put("AssignProfessionWhenSpawned", Tag::Byte(1));
        }
    }
    if let Some(b) = crate::mob::brain::brain(m) {
        c.put("Brain", b.save());
    }
    if let Some(p) = m.sleeping() {
        c.put("sleeping_pos", Tag::IntArray(vec![p.x, p.y, p.z]));
    }
    if kind != "zombie_villager" {
        c.put("Inventory", Tag::List(v.inventory.iter().filter(|s| !s.is_empty()).map(|s| Tag::Compound(item_nbt(s))).collect()));
    }
    if let Some(o) = v.offers.as_ref().filter(|o| !o.is_empty()) {
        c.put("Offers", offers_tag(o));
    }
}

impl TenantRuntime {
    /// `Villager.setLastHurtByMob`
    pub(crate) fn villager_hurt(&self, g: &mut TenantInner, i: usize, by: i32) {
        let who = g.players.get(&by).map(|p| p.uuid).or_else(|| crate::mob::index_of(g, by).map(|j| g.mobs[j].uuid));
        let m = &mut g.mobs[i];
        let (id, alive) = (m.entity_id, m.health > 0.0);
        if let (Some(v), Some(who)) = (villager_mut(m), who) {
            v.gossip(who, MINOR_NEGATIVE, 25);
        }
        if alive && g.players.contains_key(&by) {
            g.to_watchers(id, encode_entity_event(id, 13, self.compression()));
        }
    }

    fn villager_sound(&self, g: &TenantInner, id: i32, what: &str) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        if m.ext.as_ref().is_some_and(|e| e.silent) {
            return;
        }
        let kind = m.def().name;
        g.play_sound(m.dimension, (m.x, m.y, m.z), &format!("entity.{kind}.{what}"), 6, 1.0, 1.0, None, self.compression());
    }

    /// `Villager.mobInteract`, `WanderingTrader.mobInteract`
    pub(crate) fn use_villager(&self, g: &mut TenantInner, eid: i32, id: i32, hand: u8) -> R {
        let seed = g.meta.world_age ^ (id as i64) << 32;
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return R::Pass };
        let trader = m.def().name == "wandering_trader";
        let baby = m.is_baby;
        let busy = villager(m).and_then(|v| v.customer).is_some_and(|c| g.players.contains_key(&c)) || m.sleeping().is_some();
        if hand == 0 && !busy && !(baby && !trader) {
            self.award_custom(g, eid, "talked_to_villager", 1);
        }
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return R::Pass };
        ensure_offers(m, seed);
        self.find_ways(g, id);
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return R::Pass };
        let who = g.players.get(&eid).map(|p| (p.uuid, p.vitals.effects.level(crate::combat::effect_id::HERO_OF_THE_VILLAGE)));
        if m.sleeping().is_some() {
            return R::Pass;
        }
        let Some(v) = villager_mut(m) else { return R::Pass };
        if v.customer.is_some_and(|c| g.players.contains_key(&c)) {
            return R::Pass;
        }
        let none = v.offers.as_ref().is_none_or(Vec::is_empty);
        if !trader && (baby || none && hand == 0) {
            // setUnhappy: it shakes its head
            v.unhappy = 40;
            self.villager_sound(g, id, "no");
            return if baby { R::Success } else { R::Consume };
        }
        if none {
            return R::Consume;
        }
        // updateSpecialPrices
        let (uuid, hero) = who.unwrap_or_default();
        let known = v.reputation(uuid);
        if !trader {
            for o in v.offers.iter_mut().flatten() {
                if known != 0 {
                    o.special_price -= (known as f32 * o.price_multiplier).floor() as i32;
                }
                if hero > 0 {
                    let k = 0.3 + 0.0625 * (hero - 1) as f64;
                    o.special_price -= ((k * o.cost_a_count as f64).floor() as i32).max(1);
                }
            }
        }
        let offers = v.offers.clone().unwrap_or_default();
        v.customer = Some(eid);
        let title = g.entity_view(id).map_or(atomic_protocol::text::Text::lit(""), |v| v.display_name());
        self.open_menu(g, eid, menus::Kind::Merchant { eid: id, hint: 0, offers, active: None }, &title);
        self.send_offers(g, id);
        R::Success
    }

    /// Offers of maps get the map; what leads nowhere is not on offer.
    fn find_ways(&self, g: &mut TenantInner, id: i32) {
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return };
        let (dim, at) = (m.dimension, atomic_protocol::types::BlockPos::new(m.x.floor() as i32, m.y.floor() as i32, m.z.floor() as i32));
        let Some(l) = villager_mut(m).and_then(|v| v.offers.as_mut()) else { return };
        if l.iter().all(|o| o.result.component("atomic_explore").is_none()) {
            return;
        }
        let mut l = std::mem::take(l);
        l.retain_mut(|o| match self.resolve_explorer(g, dim, at, &o.result) {
            Some(s) if atomic_protocol::items::item_name(s.item_id) == "map" => false,
            Some(s) => {
                o.result = s;
                true
            }
            None => true,
        });
        if let Some(v) = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(villager_mut) {
            v.offers = Some(l);
        }
    }

    /// `ServerPlayer.sendMerchantOffers`
    pub(crate) fn send_offers(&self, g: &TenantInner, id: i32) {
        let Some(m) = g.mobs.iter().find(|m| m.entity_id == id) else { return };
        let Some((v, l)) = villager(m).and_then(|v| Some((v, v.offers.as_ref()?))) else { return };
        let Some(p) = v.customer.and_then(|c| g.players.get(&c)) else { return };
        let window = p.menu.as_ref().map_or(0, |m| m.id);
        let regular = m.def().name == "villager";
        let level = if regular { v.level as i32 } else { 1 };
        let _ = p.tx.try_send(encode_merchant_offers(window, l, level, v.xp, regular, regular, self.compression()));
    }

    /// `stopTrading`
    pub(crate) fn stop_trading(&self, g: &mut TenantInner, id: i32) {
        if let Some(v) = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(villager_mut) {
            v.customer = None;
            v.offers.iter_mut().flatten().for_each(|o| o.special_price = 0);
        }
    }

    /// `notifyTradeUpdated`: the villager comments on what is on the table, though not all the time.
    pub(crate) fn trade_updated(&self, g: &mut TenantInner, id: i32, yes: bool) {
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return };
        let d = m.def();
        let every = crate::mob::sounds::interval(d.name, d.category);
        let Some(a) = m.ai.as_mut() else { return };
        if a.ambient_time > -every + 20 {
            a.ambient_time = -every;
            self.villager_sound(g, id, if yes { "yes" } else { "no" });
        }
    }

    /// `AbstractVillager.processTrade`
    pub(crate) fn process_trade(&self, g: &mut TenantInner, id: i32, eid: i32, offer: usize, uses: i32) {
        let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == id) else { return };
        let d = m.def();
        let trader = d.name == "wandering_trader";
        if let Some(a) = m.ai.as_mut() {
            a.ambient_time = -crate::mob::sounds::interval(d.name, d.category);
        }
        let (dim, at) = (m.dimension, (m.x, m.y + 0.5, m.z));
        let Some(v) = villager_mut(m) else { return };
        let Some(o) = v.offers.as_mut().and_then(|l| l.get_mut(offer)) else { return };
        o.uses = uses;
        let (xp, rewards) = (o.xp, o.reward_exp);
        let mut more = 0;
        if !trader {
            v.xp += xp;
            v.traded = Some(eid);
            if v.level < 5 && v.xp >= LEVEL_XP[v.level as usize - 1] {
                v.update = 40;
                v.promote = true;
                more = 5;
            }
        }
        self.criterion(g, eid, "villager_trade", &|_, _, _| true);
        if rewards {
            let n = 3 + g.world_for_mut(dim).rand_int(4) as i32 + more;
            self.award_xp_locked(g, dim, at, n);
        }
    }

    /// The part of `Villager.tick` and `customServerAiStep` that is not its brain.
    pub(crate) fn tick_villager(&self, g: &mut TenantInner, id: i32) {
        let now = g.meta.world_age;
        let Some(i) = g.mobs.iter().position(|m| m.entity_id == id) else { return };
        let m = &mut g.mobs[i];
        let kind = m.def().name;
        let no_ai = m.no_ai();
        let Some(v) = villager_mut(m) else { return };
        v.unhappy = (v.unhappy - 1).max(0);
        if kind == "wandering_trader" {
            let trading = v.customer.is_some();
            let k = m.keep_mut();
            if k.life > 0 && !trading {
                k.life -= 1;
                if k.life == 0 {
                    g.mobs.remove(i);
                }
            }
            return;
        }
        if kind != "villager" {
            return;
        }
        if v.last_decay == 0 {
            v.last_decay = now;
        } else if now >= v.last_decay + 24000 {
            v.decay();
            v.last_decay = now;
        }
        if no_ai {
            return;
        }
        let mut heal = false;
        if v.customer.is_none() && v.update > 0 {
            v.update -= 1;
            if v.update == 0 {
                if std::mem::take(&mut v.promote) {
                    v.level += 1;
                    update_trades(v, now ^ (id as i64) << 32);
                }
                heal = true;
            }
        }
        let traded = v.traded.take();
        let homeless = v.profession == 0 && v.customer.is_some();
        if heal {
            m.ext_mut().effects.add(crate::combat::effect_id::REGENERATION, 0, 200);
        }
        if let Some(who) = traded.and_then(|e| g.players.get(&e)).map(|p| p.uuid) {
            if let Some(v) = villager_mut(&mut g.mobs[i]) {
                v.gossip(who, TRADING, 2);
            }
            g.to_watchers(id, encode_entity_event(id, 14, self.compression()));
        }
        if homeless {
            self.stop_trading(g, id);
        }
    }

    /// `Villager.shouldRestock` and `restock`, when it works at its job site.
    pub(crate) fn restock(&self, g: &mut TenantInner, id: i32) -> bool {
        let (now, day) = (g.meta.world_age, g.meta.time_of_day);
        let Some(v) = g.mobs.iter_mut().find(|m| m.entity_id == id).and_then(villager_mut) else { return false };
        let mut fresh = now > v.last_restock + 12000;
        if v.last_check > 0 {
            fresh |= day / 24000 > v.last_check / 24000;
        }
        v.last_check = day;
        let demand = |l: &mut Option<Vec<MerchantOfferWire>>| {
            l.iter_mut().flatten().for_each(|o| o.demand += o.uses - (o.max_uses - o.uses));
        };
        if fresh {
            v.last_restock = now;
            // resetNumberOfRestocks: make up for what was missed
            let missed = 2 - v.restocks;
            if missed > 0 {
                v.offers.iter_mut().flatten().for_each(|o| o.uses = 0);
            }
            (0..missed).for_each(|_| demand(&mut v.offers));
            v.restocks = 0;
        }
        let allowed = v.restocks == 0 || v.restocks < 2 && now > v.last_restock + 2400;
        if !allowed || !v.offers.iter().flatten().any(|o| o.uses > 0) {
            return false;
        }
        demand(&mut v.offers);
        v.offers.iter_mut().flatten().for_each(|o| o.uses = 0);
        v.last_restock = now;
        v.restocks += 1;
        self.send_offers(g, id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profession_has_offers_at_every_level() {
        for (p, name) in PROFESSIONS.iter().enumerate().filter(|(_, n)| !matches!(**n, "none" | "nitwit")) {
            for level in 1..=5 {
                let mut v = Villager { level, ..Default::default() };
                v.set_profession(p as u8);
                update_trades(&mut v, 7 + level as i64);
                let l = v.offers.unwrap();
                assert!(!l.is_empty() || *name == "cartographer", "{name} {level}");
                assert!(l.iter().all(|o| o.cost_a_id > 0 && !o.result.is_empty() && o.max_uses > 0), "{name} {level}: {l:?}");
            }
        }
    }

    #[test]
    fn gossip_adds_up_to_a_reputation() {
        let mut v = Villager::default();
        let who = Uuid::from_u128(1);
        v.gossip(who, TRADING, 2);
        v.gossip(who, MINOR_NEGATIVE, 25);
        assert_eq!(v.reputation(who), -23);
        v.decay();
        assert_eq!(v.gossip, vec![(who, [0, 5, 0, 0, 0])]);
    }

    #[test]
    fn dyes_mix_like_vanilla() {
        assert_eq!(mix_dyes(None, &[14]), 11546150);
        assert_eq!(mix_dyes(None, &[0, 15]), 0x8B8E90);
    }
}
