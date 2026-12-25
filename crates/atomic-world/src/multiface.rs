//! `MultifaceSpreader` with the default configuration (glow lichen, sculk vein growth).

use atomic_protocol::types::BlockPos;

use crate::behavior::{is, multiface_can_attach};
use crate::blocks;
use crate::fluids::{self, Fluid};
use crate::overlay::TenantWorld;
use crate::vredstone::{Cx, Dir, UPDATE_CLIENTS, UPDATE_LIMIT, bid, flag, rel, set_block, setb};

/// `getSpreadFromFaceTowardDirection`: where the face `from` spreads when moving `toward`.
fn spread_pos(
    w: &TenantWorld,
    pos: BlockPos,
    st: u16,
    from: Dir,
    toward: Dir,
) -> Option<(BlockPos, Dir)> {
    if toward.axis() == from.axis() || !flag(st, from.name()) || flag(st, toward.name()) {
        return None;
    }
    // SAME_POSITION, SAME_PLANE, WRAP_AROUND
    let side = rel(pos, toward);
    [
        (pos, toward),
        (side, from),
        (rel(side, from), toward.opposite()),
    ]
    .into_iter()
    .find(|&(p, face)| can_spread_into(w, p, face, st))
}

fn can_spread_into(w: &TenantWorld, p: BlockPos, face: Dir, block: u16) -> bool {
    let s = w.get_block(p);
    let same = bid(s) == bid(block);
    let free = blocks::is_air(s) || same || (is(s, "water") && Fluid::of(s).source);
    free && !(same && flag(s, face.name())) && multiface_can_attach(w, p, face)
}

/// `canSpreadInAnyDirection(state, level, pos, face)`.
pub fn can_spread_in_any_direction(w: &TenantWorld, pos: BlockPos, st: u16, from: Dir) -> bool {
    Dir::ALL
        .iter()
        .any(|&d| spread_pos(w, pos, st, from, d).is_some())
}

fn shuffled(w: &mut TenantWorld) -> [Dir; 6] {
    let mut d = Dir::ALL;
    for i in (1..6).rev() {
        let j = w.rand_int(i as u32 + 1) as usize;
        d.swap(i, j);
    }
    d
}

/// `spreadFromRandomFaceTowardRandomDirection`.
pub fn spread_from_random_face(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    for from in shuffled(w) {
        if !flag(st, from.name()) {
            continue;
        }
        for toward in shuffled(w) {
            if let Some((p, face)) = spread_pos(w, pos, st, from, toward) {
                let s = w.get_block(p);
                let base = if bid(s) == bid(st) {
                    s
                } else {
                    let f = Fluid::of(s);
                    setb(
                        atomic_data::block_def(bid(st)).default_state,
                        "waterlogged",
                        f.kind == fluids::WATER && f.source,
                    )
                };
                set_block(
                    w,
                    cx,
                    p,
                    setb(base, face.name(), true),
                    UPDATE_CLIENTS,
                    UPDATE_LIMIT,
                );
                return;
            }
        }
    }
}
