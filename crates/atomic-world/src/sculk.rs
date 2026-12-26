//! Game events (`GameEvent`), the sculk sensors that hear them and the catalysts that spread sculk.

use atomic_protocol::types::BlockPos;

use crate::overlay::TenantWorld;
use crate::vredstone::{
    bid, bname, flag, prio, rel, schedule_tick, set, set_block, setb, seti, tagged, update_neighbors_at, Cx, Dir, UPDATE_ALL, UPDATE_LIMIT,
};
pub use crate::worldgen::feature::sculk::Cursor;

macro_rules! events {
    ($($n:ident $s:literal $f:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Event { $($n,)* }
        const EVENTS: &[(Event, &str, u8)] = &[$((Event::$n, $s, $f),)*];
    };
}

// Name and `VibrationSystem.VIBRATION_FREQUENCY_FOR_EVENT`; sensors do not hear 0.
events! {
    Step "step" 1,
    Swim "swim" 1,
    Flap "flap" 1,
    ProjectileLand "projectile_land" 2,
    HitGround "hit_ground" 2,
    Splash "splash" 2,
    ItemInteractFinish "item_interact_finish" 3,
    ProjectileShoot "projectile_shoot" 3,
    InstrumentPlay "instrument_play" 3,
    EntityAction "entity_action" 4,
    ElytraGlide "elytra_glide" 4,
    Unequip "unequip" 4,
    EntityDismount "entity_dismount" 5,
    Equip "equip" 5,
    EntityInteract "entity_interact" 6,
    Shear "shear" 6,
    EntityMount "entity_mount" 6,
    EntityDamage "entity_damage" 7,
    Drink "drink" 8,
    Eat "eat" 8,
    ContainerClose "container_close" 9,
    BlockClose "block_close" 9,
    BlockDeactivate "block_deactivate" 9,
    BlockDetach "block_detach" 9,
    ContainerOpen "container_open" 10,
    BlockOpen "block_open" 10,
    BlockActivate "block_activate" 10,
    BlockAttach "block_attach" 10,
    PrimeFuse "prime_fuse" 10,
    NoteBlockPlay "note_block_play" 10,
    BlockChange "block_change" 11,
    BlockDestroy "block_destroy" 12,
    FluidPickup "fluid_pickup" 12,
    BlockPlace "block_place" 13,
    FluidPlace "fluid_place" 13,
    EntityPlace "entity_place" 14,
    LightningStrike "lightning_strike" 14,
    Teleport "teleport" 14,
    EntityDie "entity_die" 15,
    Explode "explode" 15,
    Resonate1 "resonate_1" 1,
    Resonate2 "resonate_2" 2,
    Resonate3 "resonate_3" 3,
    Resonate4 "resonate_4" 4,
    Resonate5 "resonate_5" 5,
    Resonate6 "resonate_6" 6,
    Resonate7 "resonate_7" 7,
    Resonate8 "resonate_8" 8,
    Resonate9 "resonate_9" 9,
    Resonate10 "resonate_10" 10,
    Resonate11 "resonate_11" 11,
    Resonate12 "resonate_12" 12,
    Resonate13 "resonate_13" 13,
    Resonate14 "resonate_14" 14,
    Resonate15 "resonate_15" 15,
    ItemInteractStart "item_interact_start" 0,
    TendrilsClicking "sculk_sensor_tendrils_clicking" 0,
    Shriek "shriek" 0,
}

impl Event {
    pub fn name(self) -> &'static str {
        EVENTS[self as usize].1
    }

    pub fn frequency(self) -> u8 {
        EVENTS[self as usize].2
    }

    pub fn by_name(name: &str) -> Option<Event> {
        let n = name.strip_prefix("minecraft:").unwrap_or(name);
        EVENTS.iter().find(|e| e.1 == n).map(|e| e.0)
    }

    /// `VibrationSystem.getResonanceEventByFrequency`
    pub fn resonance(frequency: u8) -> Event {
        EVENTS[Event::Resonate1 as usize + frequency.clamp(1, 15) as usize - 1].0
    }

    /// `#ignore_vibrations_sneaking`
    pub fn careful(self) -> bool {
        use Event::*;
        matches!(self, HitGround | ProjectileShoot | Step | Swim | ItemInteractStart | ItemInteractFinish)
    }
}

/// Something that happened where others may hear it.
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    pub event: Event,
    pub at: [f64; 3],
    /// Entity behind it, -1 when there is none.
    pub by: i32,
    /// `GameEvent.Context.affectedState`, 0 when there is none.
    pub state: u16,
}

/// `Level.gameEvent(event, pos, context)`; whoever drains `out` hands it to the listeners.
#[inline]
pub fn game_event(w: &TenantWorld, cx: &mut Cx, event: Event, pos: BlockPos, by: i32, state: u16) {
    if w.listening() {
        cx.out.heard.push(Heard { event, at: [pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5], by, state });
    }
}

/// `VibrationSystem.Listener.isOccluded`: wool in the way from every side.
pub fn occluded(w: &TenantWorld, from: BlockPos, to: BlockPos) -> bool {
    let mid = |p: BlockPos| [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5];
    let (a, b) = (mid(from), mid(to));
    Dir::ALL.iter().all(|d| {
        let (x, y, z) = d.offset();
        let e = 1.0e-5f32 as f64;
        crate::physics::in_line(w, [a[0] + x as f64 * e, a[1] + y as f64 * e, a[2] + z as f64 * e], b, |st| tagged(st, "occludes_vibration_signals"))
    })
}

/// `VibrationSystem.getRedstoneStrengthForDistance`
pub fn strength(distance: f32, radius: i32) -> u8 {
    let d = 15.0 / radius as f64;
    (15 - (d * distance as f64).floor() as i32).max(1) as u8
}

pub fn radius_of(st: u16) -> i32 {
    if bname(st) == "calibrated_sculk_sensor" {
        16
    } else {
        8
    }
}

pub fn is_sensor(st: u16) -> bool {
    matches!(bname(st), "sculk_sensor" | "calibrated_sculk_sensor")
}

/// `SculkSensorBlock.canActivate`
pub fn can_activate(st: u16) -> bool {
    is_sensor(st) && crate::vredstone::prop(st, "sculk_sensor_phase") == Some("inactive")
}

/// `CalibratedSculkSensorBlockEntity.VibrationUser.getBackSignal`; 0 for plain sensors.
pub fn back_signal(w: &TenantWorld, cx: &Cx, pos: BlockPos, st: u16) -> u8 {
    if bname(st) != "calibrated_sculk_sensor" {
        return 0;
    }
    let d = crate::vredstone::facing(st).opposite();
    crate::vredstone::signal(w, cx, rel(pos, d), d)
}

/// `SculkSensorBlock.activate`.
pub fn activate(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, power: u8, frequency: u8, by: i32) {
    let st = w.get_block(pos);
    let ns = seti(set(st, "sculk_sensor_phase", "active"), "power", power);
    set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
    let active = if bname(st) == "calibrated_sculk_sensor" { 10 } else { 30 };
    schedule_tick(w, cx, pos, bid(st), active, prio::NORMAL);
    update_neighbors_at(w, cx, pos, bid(st));
    update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    // tryResonateVibration
    for d in Dir::ALL {
        let p = rel(pos, d);
        let s = w.get_block(p);
        if tagged(s, "vibration_resonators") {
            game_event(w, cx, Event::resonance(frequency), p, by, s);
            const NOTES: [i32; 16] = [0, 0, 2, 4, 6, 7, 9, 10, 12, 14, 15, 18, 19, 21, 22, 24];
            let pitch = 2.0f64.powf((NOTES[frequency.min(15) as usize] - 12) as f64 / 12.0) as f32;
            cx.out.sound("block.amethyst_block.resonate", p, 1.0, pitch);
        }
    }
    game_event(w, cx, Event::TendrilsClicking, pos, by, 0);
    if !flag(st, "waterlogged") {
        let pitch = w.rand_f32() * 0.2 + 0.8;
        cx.out.sound("block.sculk_sensor.clicking", pos, 1.0, pitch);
    }
}

/// `SculkShriekerBlockEntity.shriek`
pub fn shriek(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, by: i32) {
    let st = w.get_block(pos);
    set_block(w, cx, pos, setb(st, "shrieking", true), 2, UPDATE_LIMIT);
    schedule_tick(w, cx, pos, bid(st), 90, prio::NORMAL);
    cx.out.level_events.push((3007, pos, 0));
    game_event(w, cx, Event::Shriek, pos, by, 0);
}

/// `SculkCatalystBlockEntity.CatalystListener.bloom` without its particles.
pub fn bloom(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos) {
    let st = w.get_block(pos);
    set_block(w, cx, pos, setb(st, "bloom", true), UPDATE_ALL, UPDATE_LIMIT);
    schedule_tick(w, cx, pos, bid(st), 8, prio::NORMAL);
    let pitch = 0.6 + w.rand_f32() * 0.4;
    cx.out.sound("block.sculk_catalyst.bloom", pos, 2.0, pitch);
}
