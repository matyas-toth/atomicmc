//! Rail shapes and powered-rail propagation (`BaseRailBlock`, `RailState`, `PoweredRailBlock`,
//! `DetectorRailBlock`).

use atomic_data::BlockClass as C;
use atomic_protocol::types::BlockPos;

use crate::overlay::TenantWorld;
use crate::vredstone::{
    Cx, Dir, UPDATE_ALL, UPDATE_LIMIT, bid, bname, flag, handle_neighbor_changed,
    has_neighbor_signal, prio, prop, rel, schedule_tick, set, set_block, setb, update_neighbors_at,
    update_neighbour_for_output_signal,
};

pub fn is_rail(st: u16) -> bool {
    atomic_data::is_instance(st, C::BaseRailBlock)
}

/// `BaseRailBlock.isStraight` (everything but the plain rail).
fn is_straight(st: u16) -> bool {
    bname(st) != "rail"
}

fn shape(st: u16) -> &'static str {
    prop(st, "shape").unwrap_or("north_south")
}

fn is_slope(s: &str) -> bool {
    s.starts_with("ascending")
}

#[derive(Clone)]
struct RailState {
    pos: BlockPos,
    state: u16,
    connections: Vec<BlockPos>,
}

impl RailState {
    fn new(pos: BlockPos, state: u16) -> Self {
        let mut r = RailState {
            pos,
            state,
            connections: Vec::new(),
        };
        r.update_connections(shape(state));
        r
    }

    fn is_valid(&self, w: &TenantWorld) -> bool {
        bid(w.get_block(self.pos)) == bid(self.state)
    }

    fn update_connections(&mut self, s: &str) {
        let p = self.pos;
        let (n, so, we, e) = (
            rel(p, Dir::North),
            rel(p, Dir::South),
            rel(p, Dir::West),
            rel(p, Dir::East),
        );
        let up = |b| rel(b, Dir::Up);
        self.connections = match s {
            "north_south" => vec![n, so],
            "east_west" => vec![we, e],
            "ascending_east" => vec![we, up(e)],
            "ascending_west" => vec![up(we), e],
            "ascending_north" => vec![up(n), so],
            "ascending_south" => vec![n, up(so)],
            "south_east" => vec![e, so],
            "south_west" => vec![we, so],
            "north_west" => vec![we, n],
            _ => vec![e, n],
        };
    }

    fn get_rail(w: &TenantWorld, pos: BlockPos) -> Option<RailState> {
        for p in [pos, rel(pos, Dir::Up), rel(pos, Dir::Down)] {
            let st = w.get_block(p);
            if is_rail(st) {
                return Some(RailState::new(p, st));
            }
        }
        None
    }

    fn remove_soft_connections(&mut self, w: &TenantWorld) {
        let me = self.pos;
        self.connections = self
            .connections
            .iter()
            .filter_map(|&c| {
                Self::get_rail(w, c)
                    .filter(|r| r.has_connection(me))
                    .map(|r| r.pos)
            })
            .collect();
    }

    fn has_connection(&self, p: BlockPos) -> bool {
        self.connections.iter().any(|c| c.x == p.x && c.z == p.z)
    }

    fn can_connect_to(&self, other: BlockPos) -> bool {
        self.has_connection(other) || self.connections.len() != 2
    }

    fn has_neighbor_rail(&self, w: &TenantWorld, p: BlockPos) -> bool {
        let Some(mut r) = Self::get_rail(w, p) else {
            return false;
        };
        r.remove_soft_connections(w);
        r.can_connect_to(self.pos)
    }

    fn slopes(&self, w: &TenantWorld, s: Option<&'static str>) -> Option<&'static str> {
        let above = |d: Dir| is_rail(w.get_block(rel(rel(self.pos, d), Dir::Up)));
        match s {
            Some("north_south") => {
                if above(Dir::South) {
                    Some("ascending_south")
                } else if above(Dir::North) {
                    Some("ascending_north")
                } else {
                    s
                }
            }
            Some("east_west") => {
                if above(Dir::West) {
                    Some("ascending_west")
                } else if above(Dir::East) {
                    Some("ascending_east")
                } else {
                    s
                }
            }
            _ => s,
        }
    }

    fn connect_to(&mut self, w: &mut TenantWorld, cx: &mut Cx, other: BlockPos) {
        if !self.is_valid(w) || !is_rail(w.get_block(other)) {
            return;
        }
        self.connections.push(other);
        let c = |d: Dir| self.has_connection(rel(self.pos, d));
        let (n, s, we, e) = (c(Dir::North), c(Dir::South), c(Dir::West), c(Dir::East));
        let mut sh = None;
        if n || s {
            sh = Some("north_south");
        }
        if we || e {
            sh = Some("east_west");
        }
        if !is_straight(self.state) {
            if s && e && !n && !we {
                sh = Some("south_east");
            }
            if s && we && !n && !e {
                sh = Some("south_west");
            }
            if n && we && !s && !e {
                sh = Some("north_west");
            }
            if n && e && !s && !we {
                sh = Some("north_east");
            }
        }
        let sh = self.slopes(w, sh).unwrap_or("north_south");
        self.state = set(self.state, "shape", sh);
        set_block(w, cx, self.pos, self.state, UPDATE_ALL, UPDATE_LIMIT);
    }

    fn place(
        &mut self,
        w: &mut TenantWorld,
        cx: &mut Cx,
        powered: bool,
        always: bool,
        current: &'static str,
    ) {
        let r = |d: Dir| self.has_neighbor_rail(w, rel(self.pos, d));
        let (n, s, we, e) = (r(Dir::North), r(Dir::South), r(Dir::West), r(Dir::East));
        let (ns, ew) = (n || s, we || e);
        let straight = is_straight(self.state);
        let mut sh: Option<&'static str> = None;
        if ns && !ew {
            sh = Some("north_south");
        }
        if ew && !ns {
            sh = Some("east_west");
        }
        let (se, sw, ne, nw) = (s && e, s && we, n && e, n && we);
        if !straight {
            if se && !n && !we {
                sh = Some("south_east");
            }
            if sw && !n && !e {
                sh = Some("south_west");
            }
            if nw && !s && !e {
                sh = Some("north_west");
            }
            if ne && !s && !we {
                sh = Some("north_east");
            }
        }
        if sh.is_none() {
            if ns && ew {
                sh = Some(current);
            } else if ns {
                sh = Some("north_south");
            } else if ew {
                sh = Some("east_west");
            }
            if !straight {
                let order: [(bool, &'static str); 4] = if powered {
                    [
                        (se, "south_east"),
                        (sw, "south_west"),
                        (ne, "north_east"),
                        (nw, "north_west"),
                    ]
                } else {
                    [
                        (nw, "north_west"),
                        (ne, "north_east"),
                        (sw, "south_west"),
                        (se, "south_east"),
                    ]
                };
                for (c, name) in order {
                    if c {
                        sh = Some(name);
                    }
                }
            }
        }
        let sh = self.slopes(w, sh).unwrap_or(current);
        self.update_connections(sh);
        self.state = set(self.state, "shape", sh);
        if always || w.get_block(self.pos) != self.state {
            set_block(w, cx, self.pos, self.state, UPDATE_ALL, UPDATE_LIMIT);
            if !self.is_valid(w) {
                return;
            }
            for i in 0..self.connections.len() {
                if let Some(mut other) = Self::get_rail(w, self.connections[i]) {
                    other.remove_soft_connections(w);
                    if other.can_connect_to(self.pos) {
                        other.connect_to(w, cx, self.pos);
                    }
                }
            }
        }
    }

    fn potential_connections(&self, w: &TenantWorld) -> usize {
        Dir::HORIZONTAL
            .iter()
            .filter(|&&d| {
                let p = rel(self.pos, d);
                [p, rel(p, Dir::Up), rel(p, Dir::Down)]
                    .iter()
                    .any(|&q| is_rail(w.get_block(q)))
            })
            .count()
    }
}

/// `BaseRailBlock.updateDir`.
fn update_dir(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, always: bool) -> u16 {
    let powered = has_neighbor_signal(w, cx, pos);
    RailState::new(pos, st).place(w, cx, powered, always, shape(st));
    w.get_block(pos)
}

/// `BaseRailBlock.onPlace` -> `updateState(state, level, pos, moved)`.
pub fn on_place(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16) {
    let ns = update_dir(w, cx, pos, st, true);
    if is_straight(st) && is_rail(ns) {
        handle_neighbor_changed(w, cx, pos, ns, bid(ns));
    }
}

/// `updateState(state, level, pos, neighborBlock)` on neighbour changes.
pub fn update_state(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, st: u16, from: u16) {
    match bname(st) {
        "rail" => {
            let from_state = atomic_data::block_def(from).default_state;
            if crate::vredstone::is_signal_source(cx, from_state)
                && RailState::new(pos, st).potential_connections(w) == 3
            {
                update_dir(w, cx, pos, st, false);
            }
        }
        "powered_rail" | "activator_rail" => {
            let on = has_neighbor_signal(w, cx, pos)
                || find_powered(w, cx, pos, st, true, 0)
                || find_powered(w, cx, pos, st, false, 0);
            if on != flag(st, "powered") {
                set_block(
                    w,
                    cx,
                    pos,
                    setb(st, "powered", on),
                    UPDATE_ALL,
                    UPDATE_LIMIT,
                );
                update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
                if is_slope(shape(st)) {
                    update_neighbors_at(w, cx, rel(pos, Dir::Up), bid(st));
                }
            }
        }
        _ => {}
    }
}

/// `PoweredRailBlock.findPoweredRailSignal`.
fn find_powered(
    w: &TenantWorld,
    cx: &Cx,
    pos: BlockPos,
    st: u16,
    forward: bool,
    depth: i32,
) -> bool {
    if depth >= 8 {
        return false;
    }
    let (mut x, mut y, mut z) = (pos.x, pos.y, pos.z);
    let mut check_below = true;
    let mut s = shape(st);
    let climb = |y: &mut i32, below: &mut bool| {
        *y += 1;
        *below = false;
    };
    match s {
        "north_south" => z += if forward { 1 } else { -1 },
        "east_west" => x += if forward { -1 } else { 1 },
        "ascending_east" => {
            if forward {
                x -= 1;
            } else {
                x += 1;
                climb(&mut y, &mut check_below);
            }
            s = "east_west";
        }
        "ascending_west" => {
            if forward {
                x -= 1;
                climb(&mut y, &mut check_below);
            } else {
                x += 1;
            }
            s = "east_west";
        }
        "ascending_north" => {
            if forward {
                z += 1;
            } else {
                z -= 1;
                climb(&mut y, &mut check_below);
            }
            s = "north_south";
        }
        "ascending_south" => {
            if forward {
                z += 1;
                climb(&mut y, &mut check_below);
            } else {
                z -= 1;
            }
            s = "north_south";
        }
        _ => {}
    }
    same_rail_powered(w, cx, BlockPos::new(x, y, z), bid(st), forward, depth, s)
        || (check_below
            && same_rail_powered(
                w,
                cx,
                BlockPos::new(x, y - 1, z),
                bid(st),
                forward,
                depth,
                s,
            ))
}

fn same_rail_powered(
    w: &TenantWorld,
    cx: &Cx,
    pos: BlockPos,
    block: u16,
    forward: bool,
    depth: i32,
    from: &str,
) -> bool {
    let st = w.get_block(pos);
    if bid(st) != block {
        return false;
    }
    let s = shape(st);
    let ns = matches!(s, "north_south" | "ascending_north" | "ascending_south");
    let ew = matches!(s, "east_west" | "ascending_east" | "ascending_west");
    if (from == "east_west" && ns) || (from == "north_south" && ew) {
        return false;
    }
    flag(st, "powered")
        && (has_neighbor_signal(w, cx, pos) || find_powered(w, cx, pos, st, forward, depth + 1))
}

/// `BaseRailBlock.affectNeighborsAfterRemoval`.
pub fn after_removal(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, old: u16) {
    if is_slope(shape(old)) {
        update_neighbors_at(w, cx, rel(pos, Dir::Up), bid(old));
    }
    if is_straight(old) {
        update_neighbors_at(w, cx, pos, bid(old));
        update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(old));
    }
}

/// `DetectorRailBlock.checkPressed` with the server's answer to "is a minecart on it".
pub fn detector_check(w: &mut TenantWorld, cx: &mut Cx, pos: BlockPos, occupied: bool) {
    let st = w.get_block(pos);
    if bname(st) != "detector_rail" {
        return;
    }
    if occupied != flag(st, "powered") {
        let ns = setb(st, "powered", occupied);
        set_block(w, cx, pos, ns, UPDATE_ALL, UPDATE_LIMIT);
        for c in RailState::new(pos, ns).connections {
            let s = w.get_block(c);
            handle_neighbor_changed(w, cx, c, s, bid(s));
        }
        update_neighbors_at(w, cx, pos, bid(st));
        update_neighbors_at(w, cx, rel(pos, Dir::Down), bid(st));
    }
    if occupied {
        schedule_tick(w, cx, pos, bid(st), 20, prio::NORMAL);
    }
    update_neighbour_for_output_signal(w, cx, pos, bid(st));
}
