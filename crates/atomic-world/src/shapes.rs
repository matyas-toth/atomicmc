//! Face queries over collision boxes (`VoxelShape.getFaceShape`, `Shapes.mergedFaceOccludes`,
//! `Block.isFaceFull`), computed directly from the per-state box lists.

use crate::vredstone::Dir;

/// A rectangle on a block face: `[u0, v0, u1, v1]`.
pub type Rect = [f64; 4];

const EPS: f64 = 1.0e-7;

/// Rectangles of `boxes` that lie on the face `d` of the unit cube.
pub fn face_rects(boxes: &[[f64; 6]], d: Dir) -> Vec<Rect> {
    let axis = d.axis() as usize;
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let positive = matches!(d, Dir::Up | Dir::South | Dir::East);
    boxes
        .iter()
        .filter(|bx| {
            if positive {
                bx[axis] <= 1.0 - EPS && bx[axis + 3] > 1.0 - EPS
            } else {
                bx[axis] <= EPS && bx[axis + 3] > EPS
            }
        })
        .map(|bx| [bx[a], bx[b], bx[a + 3], bx[b + 3]])
        .collect()
}

/// Whether the union of `rects` covers `target` completely.
pub fn covers(rects: &[Rect], target: Rect) -> bool {
    if rects.iter().any(|r| {
        r[0] <= target[0] + EPS
            && r[1] <= target[1] + EPS
            && r[2] >= target[2] - EPS
            && r[3] >= target[3] - EPS
    }) {
        return true;
    }
    if rects.len() < 2 {
        return false;
    }
    let mut us = vec![target[0], target[2]];
    let mut vs = vec![target[1], target[3]];
    for r in rects {
        us.extend(
            [r[0], r[2]]
                .iter()
                .copied()
                .filter(|&x| x > target[0] && x < target[2]),
        );
        vs.extend(
            [r[1], r[3]]
                .iter()
                .copied()
                .filter(|&x| x > target[1] && x < target[3]),
        );
    }
    us.sort_by(f64::total_cmp);
    vs.sort_by(f64::total_cmp);
    for uw in us.windows(2) {
        if uw[1] - uw[0] < EPS {
            continue;
        }
        let um = (uw[0] + uw[1]) * 0.5;
        for vw in vs.windows(2) {
            if vw[1] - vw[0] < EPS {
                continue;
            }
            let vm = (vw[0] + vw[1]) * 0.5;
            if !rects
                .iter()
                .any(|r| r[0] <= um && um <= r[2] && r[1] <= vm && vm <= r[3])
            {
                return false;
            }
        }
    }
    true
}

/// `Block.isFaceFull(state.getCollisionShape(), d)`.
pub fn collision_face_full(state: u16, d: Dir) -> bool {
    if atomic_data::state_props::full_block(state) {
        return true;
    }
    let boxes = atomic_data::collision_boxes(state);
    !boxes.is_empty() && covers(&face_rects(boxes, d), [0.0, 0.0, 1.0, 1.0])
}

/// `!state.getCollisionShape().getFaceShape(d).isEmpty()`.
pub fn collision_face_nonempty(state: u16, d: Dir) -> bool {
    !face_rects(atomic_data::collision_boxes(state), d).is_empty()
}

/// `Shapes.mergedFaceOccludes(from, to, dir)`: the touching faces of the two shapes cover the
/// whole square between the blocks.
pub fn merged_face_occludes(from: u16, to: u16, d: Dir) -> bool {
    if atomic_data::state_props::full_block(from) || atomic_data::state_props::full_block(to) {
        return true;
    }
    let mut rects = face_rects(atomic_data::collision_boxes(from), d);
    rects.extend(face_rects(atomic_data::collision_boxes(to), d.opposite()));
    covers(&rects, [0.0, 0.0, 1.0, 1.0])
}

/// The collision shape intersects the column `[lo, hi]²` over the full height (used for drips).
pub fn column_blocked(state: u16, lo: f64, hi: f64) -> bool {
    atomic_data::collision_boxes(state).iter().any(|b| {
        b[0] < hi - EPS && b[3] > lo + EPS && b[2] < hi - EPS && b[5] > lo + EPS && b[4] > b[1]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_and_stairs_faces() {
        let st = |s: &str| atomic_data::block_state::parse_block_state(s).unwrap();
        assert!(collision_face_full(st("oak_slab[type=bottom]"), Dir::Down));
        assert!(!collision_face_full(st("oak_slab[type=bottom]"), Dir::Up));
        assert!(!collision_face_full(
            st("oak_slab[type=bottom]"),
            Dir::North
        ));
        assert!(collision_face_full(
            st("oak_stairs[facing=north,half=bottom,shape=straight]"),
            Dir::North
        ));
        assert!(merged_face_occludes(
            st("oak_slab[type=bottom]"),
            st("oak_slab[type=top]"),
            Dir::North
        ));
        assert!(!merged_face_occludes(
            st("oak_slab[type=bottom]"),
            blocks_air(),
            Dir::North
        ));
    }

    fn blocks_air() -> u16 {
        crate::blocks::AIR
    }
}
