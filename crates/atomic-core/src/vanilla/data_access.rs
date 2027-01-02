//! `/data`: `DataAccessor`s of entities, blocks and command storage, and what is done through them.

use super::args::{parse_block_pos, Source};
use super::cmd_entity::Want;
use super::nbt::{merge_into, parse_snbt, parse_snbt_compound, pretty, Compound, Tag};
use super::nbt_path::NbtPath;
use super::selector::{EntityKind, EntityView};
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;

/// Where data lives.
pub enum Place {
    Entity(Box<EntityView>),
    Block(Dimension, BlockPos),
    Storage(String),
}

fn err(key: &str, args: &[&str]) -> Text {
    Text::tr(key, args.iter().map(|a| Text::lit(*a)).collect())
}

fn unknown() -> Text {
    err("command.unknown.command", &[])
}

/// `NbtAccounter`-free `getAsText`: only plain values have one.
fn as_text(t: &Tag) -> Result<String, Text> {
    match t {
        Tag::String(s) => Ok(s.clone()),
        Tag::List(_) | Tag::Compound(_) | Tag::ByteArray(_) | Tag::IntArray(_) | Tag::LongArray(_) => {
            Err(err("commands.data.modify.expected_value", &[&pretty(t)]))
        }
        t => Ok(pretty(t)),
    }
}

fn substring(s: &str, from: i32, to: Option<i32>) -> Result<String, Text> {
    let c: Vec<char> = s.chars().collect();
    let at = |i: i32| if i >= 0 { i } else { c.len() as i32 + i };
    let (a, b) = (at(from), to.map_or(c.len() as i32, at));
    if a < 0 || b > c.len() as i32 || a > b {
        return Err(err("commands.data.modify.invalid_substring", &[&a.to_string(), &b.to_string()]));
    }
    Ok(c[a as usize..b as usize].iter().collect())
}

impl Place {
    fn key(&self, what: &str) -> String {
        let kind = match self {
            Place::Entity(_) => "entity",
            Place::Block(..) => "block",
            Place::Storage(_) => "storage",
        };
        format!("commands.data.{kind}.{what}")
    }

    fn name(&self) -> Vec<Text> {
        match self {
            Place::Entity(e) => vec![e.display_name()],
            Place::Block(_, p) => [p.x, p.y, p.z].iter().map(|v| Text::lit(v.to_string())).collect(),
            Place::Storage(s) => vec![Text::lit(s.clone())],
        }
    }

    pub fn load(&self, g: &TenantInner) -> Tag {
        Tag::Compound(match self {
            Place::Entity(e) => g.entity_nbt(e, false),
            Place::Block(d, p) => super::entity_nbt::be_nbt(g, *d, *p).unwrap_or_default(),
            Place::Storage(s) => g.state.storage.iter().find(|x| x.0 == *s).map(|x| x.1.clone()).unwrap_or_default(),
        })
    }
}

impl TenantRuntime {
    /// The place named at the start of `a`, and how many words that took.
    pub(crate) fn data_place(&self, g: &TenantInner, src: &Source, a: &[&str]) -> Result<(Place, usize), Text> {
        match a {
            ["entity", tok, ..] => {
                let e = self.targets(g, src, tok, Want::SingleEntity)?;
                Ok((Place::Entity(Box::new(e.into_iter().next().ok_or_else(unknown)?)), 2))
            }
            ["block", x, y, z, ..] => {
                let (x, y, z) = parse_block_pos(&[x, y, z], src).ok_or_else(unknown)?;
                let p = BlockPos::new(x, y, z);
                super::entity_nbt::be_nbt(g, src.dim, p).ok_or_else(|| err("commands.data.block.invalid", &[]))?;
                Ok((Place::Block(src.dim, p), 4))
            }
            ["storage", id, ..] => Ok((Place::Storage(super::brigadier::shown_id(id)), 2)),
            _ => Err(unknown()),
        }
    }

    /// `DataAccessor.setData`
    pub(crate) fn store_data(&self, g: &mut TenantInner, at: &Place, nbt: Compound) -> Result<(), Text> {
        match at {
            Place::Entity(e) => {
                if e.kind == EntityKind::Player {
                    return Err(err("commands.data.entity.invalid", &[]));
                }
                g.touch(e.dim.world);
                if let Some(m) = g.mobs.iter_mut().find(|m| m.entity_id == e.eid) {
                    super::entity_state::load_mob(m, &nbt);
                } else {
                    self.reload_thing(g, e, &nbt);
                }
            }
            Place::Block(d, p) => {
                self.set_block_entity(g, *d, *p, &nbt);
                g.block_changed(*d, *p);
            }
            Place::Storage(s) => {
                g.state.storage.retain(|x| x.0 != *s);
                g.state.storage.push((s.clone(), nbt));
                g.survival_dirty = true;
            }
        }
        Ok(())
    }

    /// Entities other than mobs are read anew and take the place of what they were.
    fn reload_thing(&self, g: &mut TenantInner, e: &EntityView, nbt: &Compound) {
        let list = |k: &str| match nbt.get(k) {
            Some(Tag::List(l)) if l.len() == 3 => Some([0, 1, 2].map(|i| l[i].as_f64().unwrap_or(0.0))),
            _ => None,
        };
        let at = list("Pos").unwrap_or([e.pos.0, e.pos.1, e.pos.2]);
        // Entity.load does not read passengers: those it has stay where they are.
        let mut nbt = nbt.clone();
        nbt.remove("Passengers");
        if let Some(now) = self.display_now(g, e, at, nbt.get("text")).filter(|_| e.type_name == "text_display") {
            let old = || g.extra_nbt(e.eid).and_then(|x| x.get("text")).cloned();
            nbt.put("text", now.ok().or_else(old).unwrap_or_else(|| Tag::String(String::new())));
        }
        let Some(new) = self.load_entity_quietly(g, e.type_name, uuid::Uuid::new_v4(), e.dim, at, &nbt) else { return };
        let x = g.extras.remove(&new);
        g.extras.remove(&e.eid);
        if let Some(x) = x {
            g.extras.insert(e.eid, x);
        }
        macro_rules! swap {
            ($($l:ident),*) => {$(
                if let Some(i) = g.$l.iter().position(|x| x.entity_id == new) {
                    let mut x = g.$l.remove(i);
                    (x.entity_id, x.uuid) = (e.eid, e.uuid);
                    if let Some(old) = g.$l.iter_mut().find(|x| x.entity_id == e.eid) {
                        *old = x;
                    }
                }
            )*};
        }
        swap!(dropped_items, xp_orbs, falling_blocks, primed_tnts, arrows, vehicles, generic_entities);
        g.set_first(e.eid);
    }

    /// The values after `value`, `from ...` or `string ...`.
    fn data_source(&self, g: &TenantInner, src: &Source, a: &[&str]) -> Result<Vec<Tag>, Text> {
        match a {
            ["value", v] => Ok(vec![parse_snbt(v).map_err(|_| unknown())?]),
            [how @ ("from" | "string"), rest @ ..] => {
                let (at, n) = self.data_place(g, src, rest)?;
                let root = at.load(g);
                let rest = &rest[n..];
                let found: Vec<Tag> = match rest.first() {
                    None => vec![root],
                    Some(p) => NbtPath::parse(p).ok_or_else(unknown)?.get(&root)?.into_iter().map(|t| t.into_owned()).collect(),
                };
                if *how == "from" {
                    return Ok(found);
                }
                let n = |i: usize| rest.get(i).and_then(|v| v.parse::<i32>().ok());
                found.iter().map(|t| Ok(Tag::String(substring(&as_text(t)?, n(1).unwrap_or(0), n(2))?))).collect()
            }
            _ => Err(unknown()),
        }
    }

    pub(crate) fn cmd_data(&self, g: &mut TenantInner, src_eid: i32, src: &Source, a: &[&str]) -> Result<(), Text> {
        let (op, rest) = a.split_first().ok_or_else(unknown)?;
        let (at, n) = self.data_place(g, src, rest)?;
        let rest = &rest[n..];
        let root = at.load(g);
        if *op == "get" {
            let (msg, n) = self.data_get(&at, &root, rest)?;
            g.result = Some(n);
            self.cmd_success(g, src_eid, msg, false);
            return Ok(());
        }
        let unchanged = || err("commands.data.merge.failed", &[]);
        let mut new = root.clone();
        let mut n = 1;
        match (*op, rest) {
            ("merge", [v]) => {
                let c = parse_snbt_compound(v).map_err(|_| unknown())?;
                new = root.copied();
                if let Tag::Compound(r) = &mut new {
                    merge_into(r, &c);
                }
                if new == root {
                    return Err(unchanged());
                }
            }
            ("remove", [p]) => n = NbtPath::parse(p).ok_or_else(unknown)?.remove(&mut new),
            ("modify", [p, how, rest @ ..]) => {
                let p = NbtPath::parse(p).ok_or_else(unknown)?;
                let (i, rest) = match (*how, rest) {
                    ("insert", [i, rest @ ..]) => (i.parse::<i32>().map_err(|_| unknown())?, rest),
                    ("prepend", r) => (0, r),
                    (_, r) => (-1, r),
                };
                let v = self.data_source(g, src, rest)?;
                n = match *how {
                    "insert" | "prepend" | "append" => p.insert(&mut new, i, &v)?,
                    "set" => v.last().map_or(0, |v| p.set(&mut new, v)),
                    "merge" => p.merge(&mut new, &v)?,
                    _ => return Err(unknown()),
                };
            }
            _ => return Err(unknown()),
        }
        if n == 0 {
            return Err(unchanged());
        }
        let Tag::Compound(new) = new else { return Err(unknown()) };
        self.store_data(g, &at, new)?;
        g.result = Some(n as i32);
        self.cmd_success(g, src_eid, Text::tr(at.key("modified"), at.name()), true);
        Ok(())
    }

    /// `/data get`: what it says, and its number.
    fn data_get(&self, at: &Place, root: &Tag, rest: &[&str]) -> Result<(Text, i32), Text> {
        let query = |t: &Tag| {
            let mut l = at.name();
            l.push(super::nbt::pretty_text(t));
            Text::tr(at.key("query"), l)
        };
        let Some(p) = rest.first() else { return Ok((query(root), 1)) };
        let p = NbtPath::parse(p).ok_or_else(unknown)?;
        let found = p.get(root)?;
        let [t] = &found[..] else { return Err(err("commands.data.get.multiple", &[])) };
        let Some(scale) = rest.get(1) else {
            let n = match &**t {
                Tag::List(l) => l.len() as i32,
                Tag::ByteArray(l) => l.len() as i32,
                Tag::IntArray(l) => l.len() as i32,
                Tag::LongArray(l) => l.len() as i32,
                Tag::Compound(c) => c.len() as i32,
                Tag::String(s) => s.encode_utf16().count() as i32,
                t => t.as_f64().unwrap_or(0.0).floor() as i32,
            };
            return Ok((query(t), n));
        };
        let scale: f64 = scale.parse().map_err(|_| unknown())?;
        let v = t.as_f64().ok_or_else(|| err("commands.data.get.invalid", &[p.text()]))?;
        let n = (v * scale).floor() as i32;
        let mut l = vec![Text::lit(p.text())];
        l.extend(at.name());
        l.extend([Text::lit(format!("{scale:.2}")), Text::lit(n.to_string())]);
        Ok((Text::tr(at.key("get"), l), n))
    }
}
