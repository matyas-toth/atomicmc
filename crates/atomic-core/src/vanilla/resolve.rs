//! Parts of a text that depend on the game: `nbt`, `selector` and `score` (`ComponentUtils.updateForEntity`).
//! Clients show nothing for them, so what they stand for is put in their place before a text is sent.

use super::args::Source;
use super::nbt::{Compound, Tag, compact, parse_snbt, text_tag, to_snbt};
use super::nbt_path::NbtPath;
use super::scoreboard::{Format, holder_name};
use super::selector::EntityView;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::ItemStack;
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;
use serde_json::Value;

/// `ComponentUtils.MAX_COMPONENT_DEPTH` or so: deeper ones stay as they are.
const DEEPEST: u32 = 100;

/// `ItemLore.MAX_LINES`
const MOST_LINES: usize = 256;
/// `WrittenBookContent.PAGE_LENGTH`
const LONGEST_PAGE: usize = 32767;

/// Kinds of contents, in the order they are looked for.
const KINDS: [&str; 6] = ["text", "translate", "keybind", "score", "selector", "nbt"];
/// What belongs to the contents and not to the style.
const OF_CONTENTS: [&str; 16] = [
    "type",
    "text",
    "translate",
    "fallback",
    "with",
    "keybind",
    "score",
    "selector",
    "separator",
    "nbt",
    "interpret",
    "source",
    "entity",
    "block",
    "storage",
    "extra",
];

/// Whether there is anything in a text to fill in. Most have nothing.
pub(super) fn depends(t: &Tag) -> bool {
    match t {
        Tag::List(l) => l.iter().any(depends),
        Tag::Compound(c) => c.0.iter().any(|(k, v)| matches!(k.as_str(), "score" | "selector" | "nbt") || depends(v)),
        _ => false,
    }
}

fn lit(s: impl Into<String>) -> Tag {
    Tag::String(s.into())
}

/// A component with all its fields. The first of a list is the parent of the others.
pub(super) fn whole(t: Tag) -> Compound {
    match t {
        Tag::Compound(c) => c,
        Tag::List(l) => {
            let mut l = l.into_iter();
            let mut first = whole(l.next().unwrap_or_else(|| lit("")));
            add(&mut first, l);
            first
        }
        t => {
            let mut c = Compound::new();
            c.put("text", if let Tag::String(_) = t { t } else { lit(compact(&t)) });
            c
        }
    }
}

/// `MutableComponent.append`
fn add(c: &mut Compound, more: impl IntoIterator<Item = Tag>) {
    let mut more: Vec<Tag> = more.into_iter().collect();
    if let Some(Tag::List(l)) = c.get_mut("extra") {
        l.append(&mut more);
    } else if !more.is_empty() {
        c.put("extra", Tag::List(more));
    }
}

/// Everything behind the first, with something between each two.
fn joined(l: Vec<Tag>, between: &Tag) -> Tag {
    let mut l = l.into_iter();
    let Some(first) = l.next() else { return lit("") };
    let rest: Vec<Tag> = l.flat_map(|t| [between.clone(), t]).collect();
    if rest.is_empty() {
        return first;
    }
    let mut first = whole(first);
    add(&mut first, rest);
    Tag::Compound(first)
}

/// A text the way it is stored: what is nothing but words is a string.
fn stored(t: Tag) -> Tag {
    match t {
        Tag::List(l) => stored(Tag::Compound(whole(Tag::List(l)))),
        Tag::Compound(mut c) => {
            if let (1, Some(Tag::String(s))) = (c.0.len(), c.get("text")) {
                return lit(s.clone());
            }
            for k in ["extra", "with"] {
                if let Some(Tag::List(l)) = c.get_mut(k) {
                    *l = std::mem::take(l).into_iter().map(stored).collect();
                }
            }
            Tag::Compound(c)
        }
        t => t,
    }
}

/// `ListOperation.apply`: `new` put into `old` the way a loot function says.
pub(super) fn lines_with(old: Vec<Tag>, new: Vec<Tag>, f: &Value, most: usize) -> Vec<Tag> {
    let n = |k: &str| f[k].as_u64().map(|v| v as usize);
    let (from, gone) = match f["mode"].as_str() {
        Some("append") => (old.len(), 0),
        Some("insert") => (n("offset").unwrap_or(0), 0),
        Some("replace_section") => (n("offset").unwrap_or(0), n("size").unwrap_or(new.len())),
        _ => return new,
    };
    let kept = old.len().saturating_sub(gone.min(old.len().saturating_sub(from)));
    if from > old.len() || kept + new.len() > most {
        return old;
    }
    let mut out = old;
    let to = (from + gone).min(out.len());
    out.splice(from..to, new);
    out
}

/// What a text is resolved for.
pub(super) struct For<'a> {
    pub g: &'a TenantInner,
    pub src: &'a Source,
    /// Who reads it, and is meant by the `*` of a score.
    pub reader: Option<i32>,
}

impl TenantRuntime {
    /// A text that is kept, such as the name of a team, as it is at this moment.
    pub(super) fn text_now(&self, g: &TenantInner, src: &Source, t: Tag) -> Result<Tag, Text> {
        if depends(&t) { self.resolve_text(&For { g, src, reader: src.entity }, &t) } else { Ok(t) }
    }

    /// A text that is stored with what it stands for at this moment. It stays as it is when that is not possible.
    fn stored_text(&self, to: &For, t: &Tag) -> Tag {
        if depends(t) { self.resolve_text(to, t).map_or_else(|_| t.clone(), stored) } else { t.clone() }
    }

    /// What blocks resolve their texts as.
    fn block_source(dim: Dimension, pos: BlockPos, entity: Option<i32>) -> Source {
        let pos = (pos.x as f64 + 0.5, pos.y as f64 + 0.5, pos.z as f64 + 0.5);
        Source { entity, dim, pos, rot: (0.0, 0.0), eye_height: 0.0, eyes: false }
    }

    /// `SignBlockEntity.loadLines`, for both sides
    pub(super) fn sign_now(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, sign: &mut Compound) {
        let src = Self::block_source(dim, pos, None);
        for side in ["front_text", "back_text"] {
            let Some(Tag::Compound(side)) = sign.get_mut(side) else { continue };
            for k in ["messages", "filtered_messages"] {
                if let Some(Tag::List(l)) = side.get_mut(k) {
                    l.iter_mut().for_each(|t| *t = self.stored_text(&For { g, src: &src, reader: None }, t));
                }
            }
        }
    }

    /// `LecternBlockEntity.resolveBook`
    pub(super) fn book_on_lectern(&self, g: &TenantInner, dim: Dimension, pos: BlockPos, by: Option<i32>, book: &mut ItemStack) {
        self.book_now(g, &Self::block_source(dim, pos, by), book);
    }

    /// `WrittenBookContent.resolveForItem`: whether the book changed. Like on Paper, this has to be allowed first.
    pub(super) fn book_now(&self, g: &TenantInner, src: &Source, book: &mut ItemStack) -> bool {
        const BOOK: &str = "written_book_content";
        if !g.home.as_ref().is_some_and(|home| home.instance().resolve_selectors_in_books) {
            return false;
        }
        let Some(Ok(Tag::Compound(mut c))) = book.component(BOOK).map(|c| parse_snbt(&c)) else { return false };
        if c.get("resolved").and_then(Tag::as_f64).is_some_and(|v| v != 0.0) {
            return false;
        }
        let to = For { g, src, reader: src.entity };
        let page = |t: &Tag| {
            let t = self.stored_text(&to, t);
            (super::cmd_execute::json(&t).to_string().chars().count() <= LONGEST_PAGE).then_some(t)
        };
        if let Some(Tag::List(l)) = c.get("pages") {
            let pages = l.iter().map(|p| match p {
                Tag::Compound(p) if p.get("raw").is_some() => {
                    let mut p = p.clone();
                    for (_, t) in &mut p.0 {
                        *t = page(t)?;
                    }
                    Some(Tag::Compound(p))
                }
                p => page(p),
            });
            // One page that gets too long leaves the book as it is.
            if let Some(pages) = pages.collect::<Option<Vec<_>>>() {
                c.put("pages", Tag::List(pages));
            }
        }
        c.put("resolved", Tag::Byte(1));
        book.set_component(BOOK, &to_snbt(&Tag::Compound(c)));
        true
    }

    /// `SetNameFunction` and `SetLoreFunction`, whose texts are resolved for an entity when they name one
    pub(super) fn set_texts(&self, g: &TenantInner, this: Option<i32>, s: &mut ItemStack, f: &Value) {
        let e = this.filter(|_| f["entity"] == "this").and_then(|e| g.entity_view(e));
        let src = e.as_ref().map(Self::entity_source);
        let now = |v: &Value| {
            let t = parse_snbt(&v.to_string()).unwrap_or_else(|_| lit(""));
            match &src {
                Some(src) => self.stored_text(&For { g, src, reader: src.entity }, &t),
                None => t,
            }
        };
        if f["function"] == "set_name" {
            let key = if f["target"] == "item_name" { "item_name" } else { "custom_name" };
            return s.set_component(key, &to_snbt(&now(&f["name"])));
        }
        let old = match s.component("lore").map(|l| parse_snbt(&l)) {
            Some(Ok(Tag::List(l))) => l,
            _ => Vec::new(),
        };
        let new = f["lore"].as_array().into_iter().flatten().map(now).collect();
        s.set_component("lore", &to_snbt(&Tag::List(lines_with(old, new, f, MOST_LINES))));
    }

    /// `Entity.createCommandSourceStackForNameResolution`
    fn entity_source(e: &EntityView) -> Source {
        Source { entity: Some(e.eid), dim: e.dim, pos: e.pos, rot: (0.0, 0.0), eye_height: 0.0, eyes: false }
    }

    /// `Display.TextDisplay.readAdditionalSaveData`: none when there is nothing to fill in, and an error when that fails.
    pub(super) fn display_now(&self, g: &TenantInner, e: &EntityView, pos: [f64; 3], t: Option<&Tag>) -> Option<Result<Tag, Text>> {
        let t = t.filter(|t| depends(t))?;
        let src = Source { pos: pos.into(), ..Self::entity_source(e) };
        Some(self.resolve_text(&For { g, src: &src, reader: src.entity }, t).map(stored))
    }

    /// `ComponentUtils.updateForEntity`
    pub(super) fn resolve_text(&self, to: &For, t: &Tag) -> Result<Tag, Text> {
        self.resolve_at(to, t, 0)
    }

    fn resolve_at(&self, to: &For, t: &Tag, depth: u32) -> Result<Tag, Text> {
        if depth > DEEPEST {
            return Ok(t.clone());
        }
        let all = |l: &[Tag]| l.iter().map(|t| self.resolve_at(to, t, depth + 1)).collect::<Result<Vec<_>, _>>();
        let c = match t {
            Tag::List(l) => return Ok(Tag::List(all(l)?)),
            Tag::Compound(c) => c,
            t => return Ok(t.clone()),
        };
        let named = c.get("type").and_then(Tag::as_str).map(|k| if k == "translatable" { "translate" } else { k });
        let kind = named.or_else(|| KINDS.into_iter().find(|k| c.get(k).is_some())).unwrap_or("text");
        let mut out = match kind {
            "score" | "selector" | "nbt" => {
                let of = |k: &str| c.get(k).and_then(Tag::as_str);
                let between = c.get("separator").map(|s| self.resolve_at(to, s, depth + 1)).transpose()?;
                let mut out = whole(match kind {
                    "score" => self.score_text(to, c.get("score").and_then(Tag::as_compound))?,
                    "selector" => self.selector_text(to, of("selector").unwrap_or(""), between),
                    _ => self.nbt_text(to, c, between, depth)?,
                });
                // Its own style wins over that of what it stands for.
                for (k, v) in c.0.iter().filter(|(k, _)| !OF_CONTENTS.contains(&k.as_str())) {
                    out.put(k.clone(), v.clone());
                }
                out
            }
            _ => {
                let mut out = c.clone();
                out.remove("extra");
                if let Some(Tag::List(with)) = out.get_mut("with") {
                    *with = all(with)?;
                }
                out
            }
        };
        if let Some(Tag::List(l)) = c.get("extra") {
            add(&mut out, all(l)?);
        }
        if let Some(Tag::Compound(hover)) = out.get_mut("hover_event") {
            if hover.get("action").and_then(Tag::as_str) == Some("show_text") {
                if let Some(v) = hover.get_mut("value") {
                    *v = self.resolve_at(to, v, depth + 1)?;
                }
            }
        }
        Ok(Tag::Compound(out))
    }

    /// `SelectorContents.resolve`
    fn selector_text(&self, to: &For, selector: &str, between: Option<Tag>) -> Tag {
        let between = between.unwrap_or_else(|| text_tag(&Text::lit(", ").color("gray")));
        let found = self.entities_for(to.g, to.src, selector).unwrap_or_default();
        let mut names = found.iter().map(|e| text_tag(&e.display_name()));
        let first = names.next().unwrap_or_else(|| lit(""));
        if found.len() < 2 {
            return first;
        }
        let mut all = whole(lit(""));
        add(&mut all, std::iter::once(first).chain(names.flat_map(|n| [between.clone(), n])));
        Tag::Compound(all)
    }

    /// `ScoreContents.resolve`
    fn score_text(&self, to: &For, c: Option<&Compound>) -> Result<Tag, Text> {
        let of = |k: &str| c.and_then(|c| c.get(k)).and_then(Tag::as_str).unwrap_or("");
        let (name, objective) = (of("name"), of("objective"));
        let found = if name == "*" { Vec::new() } else { self.entities_for(to.g, to.src, name).unwrap_or_default() };
        let who = match &found[..] {
            [] => match to.reader.filter(|_| name == "*").and_then(|e| to.g.entity_view(e)) {
                Some(e) => holder_name(&e),
                None => name.to_string(),
            },
            [e] => holder_name(e),
            _ => return Err(Text::tr("argument.entity.toomany", vec![])),
        };
        let board = &to.g.scoreboard;
        let Some((o, s)) = board.objective(objective).zip(board.score(&who, objective)) else { return Ok(lit("")) };
        Ok(match s.format.as_ref().or(o.format.as_ref()) {
            None => lit(s.value.to_string()),
            Some(Format::Blank) => lit(""),
            Some(Format::Fixed(t)) => text_tag(&t.text()),
            Some(Format::Styled(style)) => {
                let mut c = whole(lit(s.value.to_string()));
                if let Ok(Tag::Compound(style)) = parse_snbt(style) {
                    for (k, v) in style.0 {
                        c.put(k, v);
                    }
                }
                Tag::Compound(c)
            }
        })
    }

    /// `NbtContents.resolve`
    fn nbt_text(&self, to: &For, c: &Compound, between: Option<Tag>, depth: u32) -> Result<Tag, Text> {
        let of = |k: &str| c.get(k).and_then(Tag::as_str);
        let Some(path) = of("nbt").and_then(NbtPath::parse) else { return Ok(lit("")) };
        let source = of("source").or_else(|| ["entity", "block", "storage"].into_iter().find(|k| c.get(k).is_some()));
        let data: Vec<Tag> = match source.and_then(|s| Some((s, of(s)?))) {
            Some(("entity", who)) => {
                let found = self.entities_for(to.g, to.src, who).unwrap_or_default();
                found.iter().map(|e| Tag::Compound(to.g.entity_nbt(e, false))).collect()
            }
            Some((kind, place)) => {
                let words: Vec<&str> = std::iter::once(kind).chain(place.split_whitespace()).collect();
                self.data_place(to.g, to.src, &words).map(|(at, _)| at.load(to.g)).into_iter().collect()
            }
            None => Vec::new(),
        };
        let found = data.iter().flat_map(|root| path.get(root).unwrap_or_default());
        if matches!(c.get("interpret"), Some(Tag::Byte(1))) {
            let shown = |t: &Tag| match t {
                Tag::String(_) | Tag::Compound(_) | Tag::List(_) => Some(self.resolve_at(to, t, depth + 1)),
                _ => None,
            };
            let l = found.filter_map(|t| shown(&t)).collect::<Result<Vec<_>, _>>()?;
            return Ok(joined(l, &between.unwrap_or_else(|| lit(", "))));
        }
        let words = found.map(|t| t.as_str().map_or_else(|| compact(&t), str::to_string));
        Ok(match between {
            Some(between) => joined(words.map(Tag::String).collect(), &between),
            None => lit(words.collect::<Vec<_>>().join(", ")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(s: &str) -> Tag {
        parse_snbt(s).unwrap()
    }

    #[test]
    fn only_some_texts_depend_on_the_game() {
        assert!(!depends(&tag("[\"a\",{text:\"selector\",extra:[\"nbt\"]}]")));
        assert!(depends(&tag("[\"a\",{text:\"\",extra:[{selector:\"@s\"}]}]")));
        assert!(depends(&tag("{text:\"\",hover_event:{action:\"show_text\",value:{nbt:\"a\",storage:\"b\"}}}")));
    }

    #[test]
    fn the_first_of_a_list_is_the_parent() {
        let list = |s: &str| Tag::Compound(whole(tag(s)));
        assert_eq!(list("[{text:\"a\",color:\"red\"},\"b\"]"), tag("{text:\"a\",color:\"red\",extra:[\"b\"]}"));
        assert_eq!(list("[[\"a\",\"b\"],\"c\"]"), tag("{text:\"a\",extra:[\"b\",\"c\"]}"));
        assert_eq!(list("[]"), tag("{text:\"\"}"));
        assert_eq!(joined(vec![lit("a"), lit("b")], &lit("-")), tag("{text:\"a\",extra:[\"-\",\"b\"]}"));
        assert_eq!(joined(vec![lit("a")], &lit("-")), lit("a"));
    }

    #[test]
    fn only_words_are_stored_as_a_string() {
        assert_eq!(stored(tag("[{text:\"a\"},{text:\"b\"},{text:\"c\",bold:1b}]")), tag("{text:\"a\",extra:[\"b\",{text:\"c\",bold:1b}]}"));
        assert_eq!(stored(tag("{text:\"a\"}")), lit("a"));
    }

    #[test]
    fn lines_go_where_the_function_says() {
        let words = |s: &str| s.chars().map(|c| lit(c.to_string())).collect::<Vec<_>>();
        let with = |f: &str| lines_with(words("abc"), words("xy"), &serde_json::from_str(f).unwrap(), MOST_LINES);
        assert_eq!(with(r#"{"mode":"replace_all"}"#), words("xy"));
        assert_eq!(with(r#"{"mode":"append"}"#), words("abcxy"));
        assert_eq!(with(r#"{"mode":"insert"}"#), words("xyabc"));
        assert_eq!(with(r#"{"mode":"insert","offset":4}"#), words("abc"));
        assert_eq!(with(r#"{"mode":"replace_section","offset":1}"#), words("axy"));
        assert_eq!(with(r#"{"mode":"replace_section","offset":1,"size":1}"#), words("axyc"));
        assert_eq!(with(r#"{"mode":"replace_section","offset":2,"size":9}"#), words("abxy"));
    }
}
