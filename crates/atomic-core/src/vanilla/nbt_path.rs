//! `NbtPathArgument.NbtPath`: finding, creating, setting and removing tags along a path.

use super::nbt::{merge_into, parse_path, path_get, Compound, PathNode, Tag};
use atomic_protocol::text::Text;
use std::borrow::Cow;

pub struct NbtPath {
    nodes: Vec<PathNode>,
    text: String,
    /// Where each node ends in the text
    ends: Vec<usize>,
}

fn err(key: &str, args: &[&str]) -> Text {
    Text::tr(key, args.iter().map(|a| Text::lit(*a)).collect())
}

fn list_index(i: i32, n: usize) -> Option<usize> {
    let i = if i < 0 { n as i32 + i } else { i };
    (i >= 0 && (i as usize) < n).then_some(i as usize)
}

fn matches(m: &Compound, t: &Tag) -> bool {
    Tag::Compound(m.clone()).matches_partial(t)
}

/// `createPreferredParentTag`: what has to be there for a node to go on from.
fn parent_of(n: &PathNode) -> Tag {
    match n {
        PathNode::Key(_) | PathNode::MatchKey(..) => Tag::Compound(Compound::new()),
        _ => Tag::List(Vec::new()),
    }
}

/// Every tag at the end of `path`, made where it is missing.
fn each(t: &mut Tag, path: &[PathNode], leaf: &Tag, f: &mut dyn FnMut(&mut Tag)) {
    let Some((node, rest)) = path.split_first() else { return f(t) };
    let made = || rest.first().map_or_else(|| leaf.clone(), parent_of);
    match (node, t) {
        (PathNode::Key(k), Tag::Compound(c)) => {
            if c.get(k).is_none() {
                c.put(k.clone(), made());
            }
            if let Some(v) = c.get_mut(k) {
                each(v, rest, leaf, f);
            }
        }
        (PathNode::MatchKey(k, m), Tag::Compound(c)) => {
            if c.get(k).is_none() {
                c.put(k.clone(), Tag::Compound(m.clone()));
            }
            if let Some(v) = c.get_mut(k).filter(|v| matches(m, v)) {
                each(v, rest, leaf, f);
            }
        }
        (PathNode::Index(i), t) => {
            t.with_elements(|l| {
                if let Some(i) = list_index(*i, l.len()) {
                    each(&mut l[i], rest, leaf, f);
                }
            });
        }
        (PathNode::AllElements, t) => {
            let made = Some(made()).filter(|m| t.takes(m));
            t.with_elements(|l| {
                if l.is_empty() {
                    l.extend(made);
                }
                l.iter_mut().for_each(|v| each(v, rest, leaf, f));
            });
        }
        (PathNode::MatchElement(m), Tag::List(l)) => {
            if !l.iter().any(|v| matches(m, v)) {
                l.push(Tag::Compound(m.clone()));
            }
            l.iter_mut().filter(|v| matches(m, v)).for_each(|v| each(v, rest, leaf, f));
        }
        _ => {}
    }
}

/// Tags that are there already.
fn existing(t: &mut Tag, path: &[PathNode], f: &mut dyn FnMut(&mut Tag)) {
    let Some((node, rest)) = path.split_first() else { return f(t) };
    match (node, t) {
        (PathNode::Key(k), Tag::Compound(c)) => {
            if let Some(v) = c.get_mut(k) {
                existing(v, rest, f);
            }
        }
        (PathNode::MatchKey(k, m), Tag::Compound(c)) => {
            if let Some(v) = c.get_mut(k).filter(|v| matches(m, v)) {
                existing(v, rest, f);
            }
        }
        (PathNode::Index(i), Tag::List(l)) => {
            if let Some(i) = list_index(*i, l.len()) {
                existing(&mut l[i], rest, f);
            }
        }
        (PathNode::AllElements, Tag::List(l)) => l.iter_mut().for_each(|v| existing(v, rest, f)),
        (PathNode::MatchElement(m), Tag::List(l)) => l.iter_mut().filter(|v| matches(m, v)).for_each(|v| existing(v, rest, f)),
        _ => {}
    }
}

impl NbtPath {
    pub fn parse(s: &str) -> Option<Self> {
        Some(NbtPath { nodes: parse_path(s).ok()?, text: s.into(), ends: super::brigadier::path_ends(s) })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// All tags it leads to; an error naming the first part that leads nowhere.
    pub fn get<'a>(&self, root: &'a Tag) -> Result<Vec<Cow<'a, Tag>>, Text> {
        let found = path_get(root, &self.nodes);
        if !found.is_empty() {
            return Ok(found);
        }
        let n = (1..=self.nodes.len()).find(|n| path_get(root, &self.nodes[..*n]).is_empty()).unwrap_or(self.nodes.len());
        let end = self.ends.get(n - 1).copied().unwrap_or(self.text.len());
        Err(err("arguments.nbtpath.nothing_found", &[&self.text[..end]]))
    }

    pub fn count(&self, root: &Tag) -> usize {
        path_get(root, &self.nodes).len()
    }

    /// `NbtPath.set`: how many tags are different now.
    pub fn set(&self, root: &mut Tag, v: &Tag) -> usize {
        let Some((last, before)) = self.nodes.split_last() else { return 0 };
        let mut n = 0;
        let mut replace = |t: &mut Tag| {
            if t != v {
                *t = v.copied();
                n += 1;
            }
        };
        each(root, before, &parent_of(last), &mut |t| match (last, t) {
            (PathNode::Key(k), Tag::Compound(c)) => match c.get_mut(k) {
                Some(t) => replace(t),
                None => {
                    let mut new = Tag::Byte(0);
                    if new == *v {
                        new = Tag::Byte(1);
                    }
                    replace(&mut new);
                    c.put(k.clone(), new);
                }
            },
            (PathNode::MatchKey(k, m), Tag::Compound(c)) => {
                if let Some(t) = c.get_mut(k).filter(|t| matches(m, t)) {
                    replace(t);
                }
            }
            (PathNode::Index(i), t) if t.takes(v) => {
                t.with_elements(|l| {
                    if let Some(i) = list_index(*i, l.len()) {
                        replace(&mut l[i]);
                    }
                });
            }
            (PathNode::AllElements, t @ (Tag::ByteArray(_) | Tag::IntArray(_) | Tag::LongArray(_))) if t.takes(v) => {
                t.with_elements(|l| {
                    if l.is_empty() {
                        l.push(if v.as_f64() == Some(0.0) { Tag::Byte(1) } else { Tag::Byte(0) });
                    }
                    l.iter_mut().for_each(&mut replace);
                });
            }
            (PathNode::AllElements, Tag::List(l)) if !l.is_empty() => l.iter_mut().for_each(&mut replace),
            (PathNode::MatchElement(m), Tag::List(l)) if !l.is_empty() => l.iter_mut().filter(|t| matches(m, t)).for_each(&mut replace),
            (PathNode::AllElements | PathNode::MatchElement(_), Tag::List(l)) => {
                let mut new = Tag::List(vec![v.copied()]);
                replace(&mut new);
                l.push(new);
            }
            _ => {}
        });
        n
    }

    /// `NbtPath.insert`: how many lists grew.
    pub fn insert(&self, root: &mut Tag, at: i32, values: &[Tag]) -> Result<usize, Text> {
        let mut n = 0;
        let mut wrong = None;
        each(root, &self.nodes, &Tag::List(Vec::new()), &mut |t| {
            let shown = super::nbt::pretty(t);
            // Arrays only take numbers.
            let values: Vec<Tag> = values.iter().filter(|v| t.takes(v)).map(Tag::copied).collect();
            let r = t.with_elements(|l| {
                let from = if at < 0 { l.len() as i32 + at + 1 } else { at };
                if from < 0 || from as usize > l.len() {
                    return Some(from);
                }
                n += !values.is_empty() as usize;
                l.splice(from as usize..from as usize, values);
                None
            });
            match r {
                Some(None) => {}
                Some(Some(from)) => {
                    wrong.get_or_insert(err("commands.data.modify.invalid_index", &[&from.to_string()]));
                }
                None => {
                    wrong.get_or_insert(err("commands.data.modify.expected_list", &[&shown]));
                }
            }
        });
        wrong.map_or(Ok(n), Err)
    }

    /// `data modify ... merge`
    pub fn merge(&self, root: &mut Tag, values: &[Tag]) -> Result<usize, Text> {
        let mut all = Compound::new();
        for v in values {
            let Tag::Compound(c) = v else { return Err(err("commands.data.modify.expected_object", &[&super::nbt::pretty(v)])) };
            merge_into(&mut all, c);
        }
        let mut n = 0;
        let mut wrong = None;
        each(root, &self.nodes, &Tag::Compound(Compound::new()), &mut |t| {
            let Tag::Compound(c) = t else {
                wrong.get_or_insert(err("commands.data.modify.expected_object", &[&super::nbt::pretty(t)]));
                return;
            };
            let old = c.clone();
            merge_into(c, &all);
            n += (*c != old) as usize;
        });
        wrong.map_or(Ok(n), Err)
    }

    /// `NbtPath.remove`: how many tags are gone.
    pub fn remove(&self, root: &mut Tag) -> usize {
        let Some((last, before)) = self.nodes.split_last() else { return 0 };
        let mut n = 0;
        existing(root, before, &mut |t| match (last, t) {
            (PathNode::Key(k), Tag::Compound(c)) => n += c.remove(k).is_some() as usize,
            (PathNode::MatchKey(k, m), Tag::Compound(c)) if c.get(k).is_some_and(|t| matches(m, t)) => {
                c.remove(k);
                n += 1;
            }
            (PathNode::Index(i), t) => {
                t.with_elements(|l| {
                    if let Some(i) = list_index(*i, l.len()) {
                        l.remove(i);
                        n += 1;
                    }
                });
            }
            (PathNode::AllElements, t) => n += t.with_elements(|l| std::mem::take(l).len()).unwrap_or(0),
            (PathNode::MatchElement(m), Tag::List(l)) => {
                let old = l.len();
                l.retain(|t| !matches(m, t));
                n += old - l.len();
            }
            _ => {}
        });
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vanilla::nbt::{parse_snbt, pretty};

    fn run(root: &str, f: impl FnOnce(&mut Tag)) -> String {
        let mut t = parse_snbt(root).unwrap();
        f(&mut t);
        pretty(&t)
    }

    #[test]
    fn missing_parents_are_made() {
        let p = NbtPath::parse("x.y.z").unwrap();
        assert_eq!(run("{}", |t| assert_eq!(p.set(t, &Tag::Int(1)), 1)), "{x: {y: {z: 1}}}");
        let p = NbtPath::parse("l[].n").unwrap();
        assert_eq!(run("{l:[{n:1},{n:8}]}", |t| assert_eq!(p.set(t, &Tag::Int(8)), 1)), "{l: [{n: 8}, {n: 8}]}");
    }

    #[test]
    fn lists_grow_and_shrink() {
        let p = NbtPath::parse("c").unwrap();
        assert_eq!(run("{c:[1,2]}", |t| assert_eq!(p.insert(t, 1, &[Tag::Int(9)]), Ok(1))), "{c: [1, 9, 2]}");
        let p = NbtPath::parse("c[]").unwrap();
        assert_eq!(run("{c:[1,2]}", |t| assert_eq!(p.remove(t), 2)), "{c: []}");
        let p = NbtPath::parse("l[{n:9}].m").unwrap();
        assert_eq!(p.get(&parse_snbt("{l:[{n:1}]}").unwrap()).unwrap_err().to_plain(), "arguments.nbtpath.nothing_found(l[{n:9}])");
    }
}
