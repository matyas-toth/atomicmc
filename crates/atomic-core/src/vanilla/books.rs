//! Books that players write and sign, and how many pages a book has.

use super::components::canonical;
use super::nbt::{to_snbt, Compound, Tag};
use super::traits;
use crate::tenant::{TenantInner, TenantRuntime};
use atomic_protocol::items::{item_name, ItemStack};
use atomic_protocol::text::Text;
use atomic_protocol::types::BlockPos;
use atomic_world::Dimension;
use std::time::{Duration, Instant};

const WRITABLE: &str = "writable_book_content";
const WRITTEN: &str = "written_book_content";
/// `item-validation.book-size` of Paper
const PAGE_MAX: f64 = 2560.0;
const TOTAL_MULTIPLIER: f64 = 0.98;
/// Paper allows one edit in 20 ticks.
const BETWEEN_EDITS: Duration = Duration::from_secs(1);

fn page_list(pages: Vec<String>) -> Tag {
    Tag::List(pages.into_iter().map(Tag::String).collect())
}

fn set_content(s: &mut ItemStack, kind: &str, fields: Vec<(&str, Tag)>) {
    let mut c = Compound::new();
    for (k, v) in fields {
        c.put(k, v);
    }
    s.set_component(kind, &to_snbt(&canonical(kind, Tag::Compound(c))));
}

/// `updateBookContents`
fn write(s: &mut ItemStack, pages: Vec<String>) {
    if pages.is_empty() {
        // The same as a new book.
        s.remove_component(WRITABLE);
    } else {
        set_content(s, WRITABLE, vec![("pages", page_list(pages))]);
    }
}

/// `signBook`
fn sign(s: &mut ItemStack, pages: Vec<String>, title: String, author: &str) {
    let Some(id) = atomic_data::item_id_by_name("written_book") else { return };
    s.item_id = id as i32;
    s.remove_component(WRITABLE);
    let (title, author) = (Tag::String(title), Tag::String(author.to_string()));
    set_content(s, WRITTEN, vec![("title", title), ("author", author), ("pages", page_list(pages)), ("resolved", Tag::Byte(1))]);
}

/// Books from before their pages were components. Who signed them was not kept.
pub(crate) fn recover(s: &mut ItemStack) {
    let Some(x) = s.extra().filter(|x| !x.book_pages.is_empty() || !x.container_items.is_empty()) else { return };
    if x.container_items.iter().any(|i| i.item.extra().is_some_and(|x| !x.book_pages.is_empty())) {
        s.modify_extra(|x| x.container_items.iter_mut().for_each(|i| recover(&mut i.item)));
    }
    if x.book_pages.is_empty() {
        return;
    }
    let pages = x.book_pages.clone();
    s.modify_extra(|x| x.book_pages.clear());
    match item_name(s.item_id) {
        "writable_book" if !traits::has(s, WRITABLE) || traits::get(s, WRITABLE).is_some_and(|c| pages_of(&c) == 0) => write(s, pages),
        "written_book" if s.component(WRITTEN).is_none() => {
            // The title was the name of the item.
            let title = x.custom_name.as_deref().unwrap_or("").chars().take(32).collect();
            s.set_custom_name(None);
            sign(s, pages, title, "");
        }
        _ => {}
    }
}

fn pages_of(content: &Tag) -> usize {
    match content.as_compound().and_then(|c| c.get("pages")) {
        Some(Tag::List(l)) => l.len(),
        _ => 0,
    }
}

/// `LecternBlockEntity.getPageCount`
fn page_count(s: &ItemStack) -> i32 {
    [WRITTEN, WRITABLE].iter().find_map(|k| traits::get(s, k)).map_or(0, |c| pages_of(&c) as i32)
}

/// Whether Paper takes a book of this size from a player.
fn fits(pages: &[String]) -> bool {
    let (mut total, mut allowed) = (0, PAGE_MAX as i64);
    for p in pages {
        total += p.len() as i64;
        let chars = p.encode_utf16().count();
        allowed = (allowed as f64 + PAGE_MAX * (chars as f64 / 255.0).clamp(0.1, 1.0) * TOTAL_MULTIPLIER) as i64;
        let wide = p.encode_utf16().filter(|c| *c > 127).count() as i64;
        if wide > 1 {
            allowed -= wide;
        }
    }
    total <= allowed
}

impl TenantRuntime {
    /// `handleEditBook`
    pub fn handle_edit_book(&self, eid: i32, slot: i32, pages: Vec<String>, title: Option<String>) {
        let g = &mut *self.inner.lock();
        let Some(p) = g.players.get_mut(&eid) else { return };
        if !fits(&pages) {
            tracing::warn!(instance = self.whereabouts(), "{} tried to send a book too large ({} pages)", p.username, pages.len());
            return self.disconnect_player(p, &Text::lit("Book too large!"));
        }
        if p.last_book.is_some_and(|t| t.elapsed() < BETWEEN_EDITS) {
            return self.disconnect_player(p, &Text::lit("Book edited too quickly!"));
        }
        p.last_book = Some(Instant::now());
        let at = match slot {
            0..=8 => 36 + slot as usize,
            40 => 45,
            _ => return,
        };
        let s = &mut p.inventory.slots[at];
        if s.is_empty() || item_name(s.item_id) != "writable_book" || !traits::has(s, WRITABLE) {
            return;
        }
        match title {
            Some(title) => sign(s, pages, title, &p.username),
            None => write(s, pages),
        }
        g.survival_dirty = true;
    }

    /// The book on a lectern with its number of pages, and the page it is open at.
    pub(super) fn lectern_at(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> (i32, i32) {
        let page = g.block_entity_extra.get(&(dim, pos)).and_then(|e| e.get("Page")).and_then(Tag::as_f64);
        (page_count(&self.be_item(g, dim, pos, "Book")), page.unwrap_or(0.0) as i32)
    }

    /// `LecternBlockEntity.getRedstoneSignal` with a book on it
    pub(super) fn lectern_signal(&self, g: &TenantInner, dim: Dimension, pos: BlockPos) -> u8 {
        let (pages, page) = self.lectern_at(g, dim, pos);
        let read = if pages > 1 { page as f32 / (pages as f32 - 1.0) } else { 1.0 };
        (read * 14.0).floor() as u8 + 1
    }

    /// `LecternBlockEntity.setBook`: a book is opened at its first page, and without one there is none.
    pub(super) fn set_lectern_book(&self, g: &mut TenantInner, dim: Dimension, pos: BlockPos, book: ItemStack) {
        self.be_set_item(g, dim, pos, "Book", book);
        let e = g.block_entity_extra.entry((dim, pos)).or_default();
        if book.is_empty() {
            e.remove("Page");
        } else {
            e.put("Page", Tag::Int(0));
        }
    }
}

/// `LecternBlockEntity.loadAdditional`: the page is one the book has.
pub(super) fn load_lectern(nbt: &mut Compound) {
    match nbt.get("Book").and_then(Tag::as_compound).and_then(super::cmd_data::item_from_nbt).filter(|b| !b.is_empty()) {
        Some(book) => {
            let page = nbt.get("Page").and_then(Tag::as_f64).unwrap_or(0.0) as i32;
            nbt.put("Page", Tag::Int(clamp_page(page, page_count(&book))));
        }
        None => {
            nbt.remove("Page");
        }
    }
}

/// A book without pages is at page -1, as in vanilla.
pub(super) fn clamp_page(page: i32, pages: i32) -> i32 {
    page.max(0).min(pages - 1)
}

#[cfg(test)]
mod tests {
    use super::super::nbt::parse_snbt;
    use super::*;

    fn stack(name: &str) -> ItemStack {
        ItemStack::new(atomic_data::item_id_by_name(name).unwrap() as i32, 1)
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pages_saved_the_old_way_come_back() {
        let old = |name: &str, title: Option<&str>| {
            let mut s = stack(name);
            s.set_custom_name(title.map(str::to_string));
            s.modify_extra(|x| x.book_pages = strings(&["a \"b\"", "c"]));
            s
        };
        let mut s = old("written_book", Some("Diary"));
        recover(&mut s);
        let Ok(Tag::Compound(c)) = parse_snbt(&s.component(WRITTEN).unwrap()) else { panic!() };
        assert_eq!(to_snbt(c.get("title").unwrap()), to_snbt(&parse_snbt("{raw:Diary}").unwrap()));
        assert_eq!((page_count(&s), s.custom_name(), s.extra().unwrap().book_pages.len()), (2, None, 0));

        let mut s = stack("shulker_box");
        let item = old("writable_book", None);
        s.modify_extra(|x| x.container_items.push(atomic_protocol::items::Inside { slot: 3, item }));
        recover(&mut s);
        assert_eq!(page_count(&s.extra().unwrap().container_items[0].item), 2);
    }

    #[test]
    fn books_of_usual_size_fit() {
        assert!(fits(&[]) && fits(&["a".repeat(1024)]));
        assert!(fits(&vec!["é".repeat(255); 100]));
        assert!(!fits(&vec!["\u{20ac}".repeat(1024); 100]));
    }
}
