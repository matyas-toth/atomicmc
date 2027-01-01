//! Getting around.

use crate::select::{add, height};
use crate::state::{Cx, plural};
use atomic_sdk::fail;
use atomic_sdk::prelude::*;

/// What the item that travels needs, for either button.
pub const JUMP: &str = "worldedit.navigation.jumpto.tool";
pub const THROUGH: &str = "worldedit.navigation.thru.tool";

/// Whether one can stand within a block, as far as its name tells.
fn open(block: &Block) -> bool {
    const PARTS: [&str; 24] = [
        "air",
        "water",
        "sapling",
        "torch",
        "button",
        "sign",
        "banner",
        "pressure_plate",
        "carpet",
        "_rail",
        "flower",
        "tulip",
        "mushroom",
        "fern",
        "roots",
        "coral_fan",
        "vine",
        "wheat",
        "carrots",
        "potatoes",
        "beetroots",
        "_grass",
        "bush",
        "petals",
    ];
    const NAMES: [&str; 25] = [
        "rail",
        "redstone_wire",
        "lever",
        "tripwire",
        "tripwire_hook",
        "dandelion",
        "poppy",
        "blue_orchid",
        "allium",
        "azure_bluet",
        "oxeye_daisy",
        "cornflower",
        "lily_of_the_valley",
        "wither_rose",
        "lilac",
        "peony",
        "snow",
        "seagrass",
        "tall_seagrass",
        "kelp",
        "kelp_plant",
        "sugar_cane",
        "nether_wart",
        "leaf_litter",
        "structure_void",
    ];
    let name = block.name().trim_start_matches("minecraft:");
    let full = name.contains("_block")
        || matches!(name, "dead_bush_block" | "flowering_azalea_leaves" | "muddy_mangrove_roots" | "mangrove_roots");
    !full && (NAMES.contains(&name) || PARTS.iter().any(|p| name.contains(p)))
}

/// Blocks around a place.
pub struct Seen(atomic_sdk::api::Area);

impl Seen {
    pub fn around(space: Space, at: BlockPos, r: i32, up: i32) -> Result<Self> {
        let (low, high) = height(space.dimension);
        let from = BlockPos::new(at.x - r, (at.y - up).clamp(low, high), at.z - r);
        let to = BlockPos::new(at.x + r, (at.y + up).clamp(low, high), at.z + r);
        Ok(Self(space.read(Area::new(from, to))?))
    }

    fn column(space: Space, at: BlockPos) -> Result<Self> {
        let (low, high) = height(space.dimension);
        Ok(Self(space.read(Area::new(BlockPos::new(at.x, low, at.z), BlockPos::new(at.x, high, at.z)))?))
    }

    /// Whether it is open there. Above and below the world, it is.
    fn open(&self, at: BlockPos) -> bool {
        self.0.get(at).is_none_or(open)
    }

    /// The highest block at or below `y` that one can stand on.
    pub fn ground(&self, x: i32, y: i32, z: i32) -> Option<BlockPos> {
        let ok = |y: i32| {
            let p = BlockPos::new(x, y, z);
            self.0.get(p).is_some() && !self.open(p) && self.open(add(p, [0, 1, 0]))
        };
        (self.0.from.y..=y.min(self.0.to.y)).rev().find(|y| ok(*y)).map(|y| BlockPos::new(x, y, z))
    }

    /// Whether somebody fits with the feet there.
    fn fits(&self, feet: BlockPos) -> bool {
        self.open(feet) && self.open(add(feet, [0, 1, 0]))
    }

    /// Where the feet are after a fall from there, or there if nothing is below. `None` where nobody fits.
    fn lands(&self, at: BlockPos) -> Option<BlockPos> {
        let ground = self.ground(at.x, at.y, at.z).map_or(at, |g| add(g, [0, 1, 0]));
        Some(ground).filter(|feet| self.fits(*feet))
    }

    /// Whether somebody fits with the feet there, on something.
    fn stands(&self, feet: BlockPos) -> bool {
        self.fits(feet) && self.0.get(add(feet, [0, -1, 0])).is_some_and(|b| !open(b))
    }
}

fn go(cx: &Cx, feet: BlockPos) -> Result<()> {
    let now = cx.info()?.position;
    cx.player.teleport(Position { x: f64::from(feet.x) + 0.5, y: f64::from(feet.y), z: f64::from(feet.z) + 0.5, ..now })
}

/// To the next free place at or above `at`.
pub fn go_up(cx: &Cx, at: BlockPos) -> Result<()> {
    let space = cx.space()?;
    let (low, high) = height(space.dimension);
    let at = BlockPos::new(at.x, at.y.clamp(low, high + 1), at.z);
    let seen = Seen::column(space, at)?;
    let y = (at.y..=high + 1).find(|y| seen.fits(BlockPos::new(at.x, *y, at.z))).unwrap_or(high + 1);
    go(cx, BlockPos::new(at.x, y, at.z))
}

pub fn unstuck(cx: &Cx) -> Result<()> {
    let at = cx.info()?.position.block();
    if Seen::column(cx.space()?, at)?.fits(at) {
        return fail("You are not stuck");
    }
    go_up(cx, at)?;
    cx.tell("You are free");
    Ok(())
}

pub fn levels(cx: &Cx, times: u32, up: bool) -> Result<()> {
    let at = cx.info()?.position.block();
    let seen = Seen::column(cx.space()?, at)?;
    let at_y = |y: i32| BlockPos::new(at.x, y, at.z);
    let all: Vec<i32> = if up { (at.y + 1..=seen.0.to.y + 1).collect() } else { (seen.0.from.y..at.y).rev().collect() };
    let found: Vec<i32> = all.into_iter().filter(|y| seen.stands(at_y(*y))).take(times.max(1) as usize).collect();
    let Some(y) = found.last() else {
        return fail(if up { "There is nothing above you" } else { "There is nothing below you" });
    };
    go(cx, at_y(*y))?;
    cx.tell(format!("{} {}", plural(found.len() as u64, "floor"), if up { "up" } else { "down" }));
    Ok(())
}

/// Go there and stay there: on glass, or flying for those who can.
fn stay(cx: &Cx, at: BlockPos, said: String) -> Result<()> {
    let glass = cx.args.has('g') || cx.we.config.navigation_glass && !cx.args.has('f');
    if !glass && matches!(cx.info()?.gamemode, GameMode::Creative | GameMode::Spectator) {
        cx.player.fly(true)?;
        go(cx, at)?;
        cx.tell(said);
        return Ok(());
    }
    let below = add(at, [0, -1, 0]);
    let place = atomic_sdk::edit::Region::cuboid(below, below);
    let set = atomic_sdk::edit::Action::set("glass");
    // The player only goes there once there is something to stand on.
    cx.edit_then(Some(place), set, Some("#air".into()), move |cx, _| match go(cx, at) {
        Ok(()) => cx.tell(said),
        Err(e) => cx.error(e.message),
    })
}

pub fn up(cx: &Cx, n: i32) -> Result<()> {
    if n < 1 {
        return fail("How many blocks up?");
    }
    let space = cx.space()?;
    let at = cx.info()?.position.block();
    let seen = Seen::column(space, at)?;
    let n = n.min(height(space.dimension).1 + 1 - at.y);
    if n < 1 || !(1..=n + 1).all(|d| seen.open(add(at, [0, d, 0]))) {
        return fail("There is something above you");
    }
    stay(cx, add(at, [0, n, 0]), format!("{} up", plural(n as u64, "block")))
}

/// Right below the ceiling.
pub fn ceiling(cx: &Cx, clear: i32) -> Result<()> {
    let at = cx.info()?.position.block();
    let seen = Seen::column(cx.space()?, at)?;
    let Some(top) = (at.y + 2..=seen.0.to.y).find(|y| !seen.open(BlockPos::new(at.x, *y, at.z))) else {
        return fail("There is no ceiling above you");
    };
    let feet = (top - 2).saturating_sub(clear.max(0));
    if feet <= at.y {
        return fail("There is not enough room");
    }
    stay(cx, BlockPos::new(at.x, feet, at.z), "You are at the ceiling".into())
}

pub fn jump_to(cx: &Cx, range: f64) -> Result<()> {
    match cx.player.looks_at(range)? {
        Some(t) => go_up(cx, t.pos),
        None => fail("There is no block in sight"),
    }
}

/// Through the wall ahead and onto the ground behind it, which is at most `range` blocks from the eyes.
pub fn through(cx: &Cx, range: f64) -> Result<()> {
    const STEP: f64 = 0.2;
    let info = cx.info()?;
    let at = info.position;
    let eyes = if info.sneaking { 1.27 } else { 1.62 };
    let (yaw, pitch) = (f64::from(at.yaw).to_radians(), f64::from(at.pitch).to_radians());
    let look = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let mut walls = false;
    let mut last = None;
    let mut seen: Option<Seen> = None;
    for step in 0..=(range / STEP).round() as i32 {
        let d = f64::from(step) * STEP;
        let p = Position { x: at.x + look[0] * d, y: at.y + eyes + look[1] * d, z: at.z + look[2] * d, ..at }.block();
        if last.replace(p) == Some(p) {
            continue;
        }
        // A small box is read again whenever the way leaves it.
        if seen.as_ref().is_none_or(|s| s.0.get(p).is_none()) {
            seen = Some(Seen::around(at.space(), p, 8, 8)?);
        }
        if !seen.as_ref().expect("just read").open(p) {
            walls = true;
        } else if walls {
            if let Some(feet) = Seen::column(at.space(), p)?.lands(p) {
                return go(cx, feet);
            }
        }
    }
    fail("There is no way through")
}
