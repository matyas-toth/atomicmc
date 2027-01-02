//! What a region is, and what the regions at a place say together.

use atomic_sdk::InstanceName;
use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The flags of a whole dimension are those of a region with this name, which is always there.
pub const GLOBAL: &str = "global";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Flag {
    Build,
    Use,
    Containers,
    Animals,
    Pvp,
    Damage,
    MobDamage,
    MobSpawning,
    MobGriefing,
    Explosions,
    Fire,
    Liquids,
    Pistons,
    Entry,
    Exit,
}

impl Flag {
    /// With its name, what it is about, and what holds while nobody has set it.
    pub const ALL: [(Flag, &str, &str, &str); 15] = [
        (Flag::Build, "build", "Building, and whatever has no flag of its own", "members"),
        (Flag::Use, "use", "Doors, buttons, levers, beds, boats and villagers", "like build"),
        (Flag::Containers, "containers", "Opening chests, furnaces and the like", "like build"),
        (Flag::Animals, "animals", "Hurting animals and villagers", "like build"),
        (Flag::Pvp, "pvp", "Players hurt each other", "allow"),
        (Flag::Damage, "damage", "Players get hurt at all", "allow"),
        (Flag::MobDamage, "mob-damage", "Mobs hurt players", "allow"),
        (Flag::MobSpawning, "mob-spawning", "Mobs appear by themselves or from spawners", "allow"),
        (Flag::MobGriefing, "mob-griefing", "Mobs change blocks, such as endermen and zombies at doors", "deny"),
        (Flag::Explosions, "explosions", "Explosions break blocks and what hangs and stands there", "deny"),
        (Flag::Fire, "fire", "Fire spreads and burns blocks", "deny"),
        (Flag::Liquids, "liquids", "Water and lava flow", "only from inside"),
        (Flag::Pistons, "pistons", "Pistons move blocks", "only from inside"),
        (Flag::Entry, "entry", "Others than members come in", "allow"),
        (Flag::Exit, "exit", "Others than members go out", "allow"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|f| f.0 == self).map_or("", |f| f.1)
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|f| f.1 == name).map(|f| f.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    #[serde(default)]
    pub world: World,
    pub dimension: Dimension,
    /// The lowest and the highest corner, both inside. Of no meaning for [`GLOBAL`].
    pub from: BlockPos,
    pub to: BlockPos,
    /// Where regions overlap, the highest one decides.
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub owners: Vec<Player>,
    #[serde(default)]
    pub members: Vec<Player>,
    /// Whether something is allowed. What is not in here is as [`Flag::ALL`] says.
    #[serde(default)]
    pub flags: BTreeMap<Flag, bool>,
    /// Shown to those who come in, and who go out.
    #[serde(default)]
    pub greeting: Option<String>,
    #[serde(default)]
    pub farewell: Option<String>,
}

impl Region {
    pub fn new(name: &str, space: Space, from: BlockPos, to: BlockPos) -> Self {
        let Area { from, to } = Area::new(from, to);
        Self {
            name: name.into(),
            world: space.world,
            dimension: space.dimension,
            from,
            to,
            priority: 0,
            owners: Vec::new(),
            members: Vec::new(),
            flags: BTreeMap::new(),
            greeting: None,
            farewell: None,
        }
    }

    pub fn is_global(&self) -> bool {
        self.name == GLOBAL
    }

    pub fn space(&self) -> Space {
        self.world.at(self.dimension)
    }

    fn holds(&self, pos: BlockPos) -> bool {
        (self.from.x..=self.to.x).contains(&pos.x)
            && (self.from.y..=self.to.y).contains(&pos.y)
            && (self.from.z..=self.to.z).contains(&pos.z)
    }

    pub fn is_owner(&self, player: &Player) -> bool {
        self.owners.iter().any(|o| o.id == player.id)
    }

    fn key(&self, instance: &str) -> String {
        format!("region/{instance}/{}", self.id())
    }

    /// Every dimension has a [`GLOBAL`] of its own. Other names are there once in an Instance.
    fn id(&self) -> String {
        if self.is_global() {
            format!("{GLOBAL}/{}/{:?}", self.world.name(), self.dimension)
        } else {
            self.name.clone()
        }
    }
}

/// Somebody who wants to do something.
pub struct Who<'a> {
    pub player: &'a Player,
    /// Whether a permission can make them a member. Not for those who want to see the regions as others do, as they have
    /// every permission.
    pub by_permission: bool,
}

impl Who<'_> {
    pub fn is_member(&self, region: &Region) -> bool {
        region.owners.iter().chain(&region.members).any(|m| m.id == self.player.id)
            || self.by_permission && self.player.has(&format!("regions.member.{}", region.name))
    }
}

/// The regions at a place, the highest priority first.
pub struct Here<'a> {
    regions: Vec<&'a Region>,
    global: Option<&'a Region>,
}

impl<'a> Here<'a> {
    /// What the flag says here, and the region that says so. Among regions of the same priority, one that denies wins.
    pub fn flag(&self, flag: Flag) -> Option<(bool, &'a Region)> {
        let set = |r: &&'a Region| r.flags.get(&flag).map(|v| (*v, *r));
        let first = self.regions.iter().find_map(set);
        let Some((_, top)) = first else { return self.global.as_ref().and_then(set) };
        self.regions
            .iter()
            .take_while(|r| r.priority >= top.priority)
            .filter_map(set)
            .find(|(allowed, _)| !allowed)
            .or(first)
    }

    /// What the flag says, or `otherwise` inside a region and always allowed outside.
    pub fn allows(&self, flag: Flag, otherwise: bool) -> bool {
        self.flag(flag).map_or(otherwise || self.is_free(), |(allowed, _)| allowed)
    }

    /// No region is here, apart from that of the whole dimension.
    pub fn is_free(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn regions(&self) -> &[&'a Region] {
        &self.regions
    }

    pub fn has(&self, region: &Region) -> bool {
        self.regions.iter().any(|r| std::ptr::eq(*r, region))
    }

    /// Whether something from `there` may come here as if it had always been here: every region here is there as well.
    pub fn is_within(&self, there: &Here) -> bool {
        self.regions.iter().all(|r| there.has(r))
    }

    /// Whether a player may do something. The first of the flags that is set decides; otherwise one has to be a member of
    /// every region with the highest priority here.
    pub fn lets(&self, who: &Who, flags: &[Flag]) -> bool {
        // A region counts for more than the whole dimension, whichever flag it is.
        let inner = Here { regions: self.regions.clone(), global: None };
        if let Some((allowed, _)) = flags.iter().find_map(|f| inner.flag(*f)) {
            return allowed;
        }
        match self.regions.first() {
            Some(top) => self.regions.iter().take_while(|r| r.priority == top.priority).all(|r| who.is_member(r)),
            None => flags.iter().find_map(|f| self.flag(*f)).is_none_or(|(allowed, _)| allowed),
        }
    }
}

/// All regions of this Instance. Only this copy changes them, so what it has in memory is what is stored.
pub struct Regions {
    instance: String,
    all: RefCell<Vec<Region>>,
}

impl Regions {
    pub fn load(instance: &InstanceName) -> Result<Self> {
        let instance = instance.address();
        let all = storage::all::<Region>(&format!("region/{instance}/"))?.into_iter().map(|r| r.1).collect();
        let regions = Self { instance, all: RefCell::new(all) };
        regions.sort();
        Ok(regions)
    }

    fn sort(&self) {
        self.all.borrow_mut().sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.name.cmp(&b.name)));
    }

    pub fn is_empty(&self) -> bool {
        self.all.borrow().is_empty()
    }

    /// Ask the regions at a place.
    pub fn at<T>(&self, space: Space, pos: BlockPos, ask: impl FnOnce(&Here) -> T) -> T {
        self.several(space, [pos], |[here]| ask(here))
    }

    /// Ask the regions at several places at once.
    pub fn several<const N: usize, T>(&self, space: Space, at: [BlockPos; N], ask: impl FnOnce(&[Here; N]) -> T) -> T {
        let all = self.all.borrow();
        let near: Vec<&Region> = all.iter().filter(|r| r.space() == space).collect();
        let global = near.iter().find(|r| r.is_global()).copied();
        let here = at.map(|pos| Here {
            regions: near.iter().filter(|r| !r.is_global() && r.holds(pos)).copied().collect(),
            global,
        });
        ask(&here)
    }

    pub fn list(&self) -> Vec<Region> {
        self.all.borrow().clone()
    }

    pub fn get(&self, name: &str) -> Option<Region> {
        self.all.borrow().iter().find(|r| r.name == name && !r.is_global()).cloned()
    }

    /// That of a whole dimension. It is stored once somebody changes it.
    pub fn global(&self, space: Space) -> Region {
        let here = self.all.borrow().iter().find(|r| r.is_global() && r.space() == space).cloned();
        here.unwrap_or_else(|| Region::new(GLOBAL, space, BlockPos::new(0, 0, 0), BlockPos::new(0, 0, 0)))
    }

    /// Keep a region, new or changed.
    pub fn put(&self, region: Region) -> Result<()> {
        storage::set(&region.key(&self.instance), &region)?;
        let mut all = self.all.borrow_mut();
        all.retain(|r| r.id() != region.id());
        all.push(region);
        drop(all);
        self.sort();
        Ok(())
    }

    pub fn remove(&self, region: &Region) -> Result<()> {
        storage::remove(&region.key(&self.instance))?;
        self.all.borrow_mut().retain(|r| r.id() != region.id());
        Ok(())
    }
}
