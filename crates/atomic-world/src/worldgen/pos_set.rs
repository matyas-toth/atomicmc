//! `java.util.HashSet<BlockPos>`: the exact iteration order of the Java class, including the bins
//! it turns into red-black trees. Several features iterate such sets while drawing random numbers.

use atomic_protocol::types::BlockPos;

#[derive(Default)]
pub struct PosSet {
    buckets: Vec<Vec<BlockPos>>,
    len: usize,
    /// No element lives in a bucket below this index.
    first: usize,
    /// Treeified buckets; the lists above keep their `next` order.
    trees: Vec<(usize, Tree)>,
}

fn pos_hash(p: BlockPos) -> u32 {
    let h = (p.y.wrapping_add(p.z.wrapping_mul(31)))
        .wrapping_mul(31)
        .wrapping_add(p.x) as u32;
    h ^ (h >> 16)
}

impl PosSet {
    fn bucket(&self, p: BlockPos) -> usize {
        pos_hash(p) as usize & (self.buckets.len() - 1)
    }

    pub fn contains(&self, p: &BlockPos) -> bool {
        self.len != 0 && self.buckets[self.bucket(*p)].contains(p)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn insert(&mut self, p: BlockPos) -> bool {
        if self.buckets.is_empty() {
            self.buckets = vec![Vec::new(); 16];
        }
        let b = self.bucket(p);
        let small = self.buckets.len() < 64;
        let list = &mut self.buckets[b];
        if list.contains(&p) {
            return false;
        }
        self.first = self.first.min(b);
        self.len += 1;
        if let Some((_, t)) = self.trees.iter_mut().find(|t| t.0 == b) {
            // `putTreeVal`: the new node follows its tree parent, then the root moves to the front.
            match t
                .insert(p)
                .and_then(|parent| list.iter().position(|q| *q == parent))
            {
                Some(at) => list.insert(at + 1, p),
                None => list.push(p),
            }
            root_to_front(list, t);
        } else {
            list.push(p);
            if list.len() > 8 {
                // `treeifyBin` resizes small tables instead of treeifying.
                if small {
                    self.grow();
                } else {
                    let t = treeify(list);
                    self.trees.push((b, t));
                }
            }
        }
        if self.len > self.buckets.len() * 3 / 4 {
            self.grow();
        }
        true
    }

    fn grow(&mut self) {
        let old = std::mem::take(&mut self.buckets);
        let n = old.len();
        let mut trees = std::mem::take(&mut self.trees);
        self.buckets = vec![Vec::new(); n * 2];
        for (i, list) in old.into_iter().enumerate() {
            for p in list {
                let b = self.bucket(p);
                self.buckets[b].push(p);
            }
            // `TreeNode.split`
            let Some(t) = trees.iter().position(|t| t.0 == i) else {
                continue;
            };
            let whole = trees.swap_remove(t).1;
            if self.buckets[i].is_empty() || self.buckets[i + n].is_empty() {
                let b = if self.buckets[i].is_empty() { i + n } else { i };
                if self.buckets[b].len() > 6 {
                    self.trees.push((b, whole));
                }
                continue;
            }
            for b in [i, i + n] {
                if self.buckets[b].len() > 6 {
                    let t = treeify(&mut self.buckets[b]);
                    self.trees.push((b, t));
                }
            }
        }
        self.first = 0;
    }

    /// `iterator().next()` followed by `remove()`.
    pub fn pop_first(&mut self) -> Option<BlockPos> {
        if self.len == 0 {
            return None;
        }
        while self.buckets[self.first].is_empty() {
            self.first += 1;
        }
        self.len -= 1;
        let p = self.buckets[self.first].remove(0);
        if let Some(t) = self.trees.iter().position(|t| t.0 == self.first) {
            self.trees[t].1.remove(p);
            if self.buckets[self.first].is_empty() {
                self.trees.swap_remove(t);
            }
        }
        Some(p)
    }

    /// Elements in `HashSet` iteration order.
    pub fn iter(&self) -> impl Iterator<Item = &BlockPos> {
        self.buckets.iter().flatten()
    }

    pub fn iter_order(&self) -> Vec<BlockPos> {
        self.iter().copied().collect()
    }
}

/// `TreeNode.moveRootToFront`.
fn root_to_front(list: &mut [BlockPos], t: &Tree) {
    let root = t.nodes[t.root].pos;
    if let Some(at) = list.iter().position(|q| *q == root) {
        list[..=at].rotate_right(1);
    }
}

/// `TreeNode.treeify` in list order.
fn treeify(list: &mut [BlockPos]) -> Tree {
    let mut t = Tree {
        nodes: Vec::with_capacity(list.len() + 4),
        root: NIL,
    };
    for p in list.iter() {
        t.insert(*p);
    }
    root_to_front(list, &t);
    t
}

const NIL: usize = usize::MAX;

struct Node {
    pos: BlockPos,
    hash: i32,
    parent: usize,
    kids: [usize; 2],
    red: bool,
}

/// Red-black tree of one `HashMap` bin. Its shape decides the bin's iteration order.
struct Tree {
    nodes: Vec<Node>,
    root: usize,
}

impl Tree {
    fn red(&self, n: usize) -> bool {
        n != NIL && self.nodes[n].red
    }

    fn side(&self, n: usize) -> usize {
        (self.nodes[self.nodes[n].parent].kids[1] == n) as usize
    }

    /// `rotateLeft` (0) or `rotateRight` (1).
    fn rotate(&mut self, n: usize, dir: usize) {
        if n == NIL || self.nodes[n].kids[1 - dir] == NIL {
            return;
        }
        let up = self.nodes[n].kids[1 - dir];
        let inner = self.nodes[up].kids[dir];
        self.nodes[n].kids[1 - dir] = inner;
        if inner != NIL {
            self.nodes[inner].parent = n;
        }
        let pp = self.nodes[n].parent;
        self.nodes[up].parent = pp;
        if pp == NIL {
            self.root = up;
            self.nodes[up].red = false;
        } else {
            let s = self.side(n);
            self.nodes[pp].kids[s] = up;
        }
        self.nodes[up].kids[dir] = n;
        self.nodes[n].parent = up;
    }

    /// Insert and return the tree parent.
    fn insert(&mut self, pos: BlockPos) -> Option<BlockPos> {
        let hash = pos_hash(pos) as i32;
        let x = self.nodes.len();
        self.nodes.push(Node {
            pos,
            hash,
            parent: NIL,
            kids: [NIL; 2],
            red: true,
        });
        if self.root == NIL {
            self.nodes[x].red = false;
            self.root = x;
            return None;
        }
        let mut p = self.root;
        loop {
            let dir = (self.nodes[p].hash < hash) as usize;
            let next = self.nodes[p].kids[dir];
            if next == NIL {
                self.nodes[p].kids[dir] = x;
                self.nodes[x].parent = p;
                break;
            }
            p = next;
        }
        let parent = self.nodes[p].pos;
        self.balance_insertion(x);
        Some(parent)
    }

    fn balance_insertion(&mut self, mut x: usize) {
        loop {
            let xp = self.nodes[x].parent;
            if xp == NIL {
                self.nodes[x].red = false;
                return;
            }
            let xpp = self.nodes[xp].parent;
            if !self.nodes[xp].red || xpp == NIL {
                return;
            }
            let side = self.side(xp);
            let uncle = self.nodes[xpp].kids[1 - side];
            if self.red(uncle) {
                self.nodes[uncle].red = false;
                self.nodes[xp].red = false;
                self.nodes[xpp].red = true;
                x = xpp;
                continue;
            }
            if self.side(x) != side {
                x = xp;
                self.rotate(x, side);
            }
            let xp = self.nodes[x].parent;
            if xp != NIL {
                self.nodes[xp].red = false;
                let xpp = self.nodes[xp].parent;
                if xpp != NIL {
                    self.nodes[xpp].red = true;
                    self.rotate(xpp, 1 - side);
                }
            }
        }
    }

    /// `removeTreeNode` without moving the root (iterator removal).
    fn remove(&mut self, pos: BlockPos) {
        let Some(p) = self.nodes.iter().position(|n| n.pos == pos) else {
            return;
        };
        let [pl, pr] = self.nodes[p].kids;
        if pl != NIL && pr != NIL {
            // Swap places with the successor, colours included.
            let mut s = pr;
            while self.nodes[s].kids[0] != NIL {
                s = self.nodes[s].kids[0];
            }
            let red = self.nodes[s].red;
            self.nodes[s].red = self.nodes[p].red;
            self.nodes[p].red = red;
            let (sr, pp) = (self.nodes[s].kids[1], self.nodes[p].parent);
            let pside = if pp == NIL { 0 } else { self.side(p) };
            if s == pr {
                self.nodes[p].parent = s;
                self.nodes[s].kids[1] = p;
            } else {
                let sp = self.nodes[s].parent;
                let sside = self.side(s);
                self.nodes[p].parent = sp;
                self.nodes[sp].kids[sside] = p;
                self.nodes[s].kids[1] = pr;
                self.nodes[pr].parent = s;
            }
            self.nodes[p].kids = [NIL, sr];
            if sr != NIL {
                self.nodes[sr].parent = p;
            }
            self.nodes[s].kids[0] = pl;
            self.nodes[pl].parent = s;
            self.nodes[s].parent = pp;
            if pp == NIL {
                self.root = s;
            } else {
                self.nodes[pp].kids[pside] = s;
            }
        }
        let [l, r] = self.nodes[p].kids;
        let kid = if l != NIL { l } else { r };
        if kid != NIL {
            let pp = self.nodes[p].parent;
            if pp == NIL {
                self.root = kid;
                self.nodes[kid].red = false;
            } else {
                let side = self.side(p);
                self.nodes[pp].kids[side] = kid;
            }
            self.nodes[kid].parent = pp;
        }
        if !self.nodes[p].red {
            self.balance_deletion(if kid != NIL { kid } else { p });
        }
        if kid == NIL {
            let pp = self.nodes[p].parent;
            if pp == NIL {
                self.root = NIL;
            } else {
                let side = self.side(p);
                self.nodes[pp].kids[side] = NIL;
            }
        }
        // Drop the node, keeping the arena dense.
        let last = self.nodes.len() - 1;
        self.nodes.swap_remove(p);
        if p != last {
            let (pp, kids) = (self.nodes[p].parent, self.nodes[p].kids);
            if pp == NIL {
                self.root = p;
            } else {
                let side = (self.nodes[pp].kids[1] == last) as usize;
                self.nodes[pp].kids[side] = p;
            }
            for k in kids.into_iter().filter(|k| *k != NIL) {
                self.nodes[k].parent = p;
            }
        }
    }

    fn balance_deletion(&mut self, mut x: usize) {
        loop {
            if x == NIL || x == self.root {
                if x != NIL {
                    self.nodes[x].red = false;
                }
                return;
            }
            if self.nodes[x].red {
                self.nodes[x].red = false;
                return;
            }
            let mut xp = self.nodes[x].parent;
            let side = self.side(x);
            let mut w = self.nodes[xp].kids[1 - side];
            if self.red(w) {
                self.nodes[w].red = false;
                self.nodes[xp].red = true;
                self.rotate(xp, side);
                xp = self.nodes[x].parent;
                w = if xp == NIL {
                    NIL
                } else {
                    self.nodes[xp].kids[1 - side]
                };
            }
            if w == NIL {
                x = xp;
                continue;
            }
            let (near, far) = (self.nodes[w].kids[side], self.nodes[w].kids[1 - side]);
            if !self.red(near) && !self.red(far) {
                self.nodes[w].red = true;
                x = xp;
                continue;
            }
            if !self.red(far) {
                if near != NIL {
                    self.nodes[near].red = false;
                }
                self.nodes[w].red = true;
                self.rotate(w, 1 - side);
                xp = self.nodes[x].parent;
                w = if xp == NIL {
                    NIL
                } else {
                    self.nodes[xp].kids[1 - side]
                };
            }
            if w != NIL {
                self.nodes[w].red = xp != NIL && self.nodes[xp].red;
                let far = self.nodes[w].kids[1 - side];
                if far != NIL {
                    self.nodes[far].red = false;
                }
            }
            if xp != NIL {
                self.nodes[xp].red = false;
                self.rotate(xp, side);
            }
            x = self.root;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_every_element() {
        let mut set = PosSet::default();
        let mut all = std::collections::BTreeSet::new();
        // Positions chosen to collide in the low hash bits.
        for i in 0..60 {
            let p = BlockPos::new(i * 7 % 60 * 1024, 0, 0);
            assert_eq!(set.insert(p), all.insert((p.x, p.y, p.z)));
        }
        assert!(!set.trees.is_empty());
        assert_eq!(set.iter_order().len(), all.len());
        while let Some(p) = set.pop_first() {
            assert!(all.remove(&(p.x, p.y, p.z)));
        }
        assert!(all.is_empty());
    }
}
