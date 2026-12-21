//! Search/filter and keyboard selection state machine shared with the UI.

use std::fmt;

use crate::store::{Item, ItemKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KindFilter {
    #[default]
    All,
    Text,
    Image,
}

impl KindFilter {
    pub fn matches(self, item: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Text => item.kind == ItemKind::Text,
            Self::Image => item.kind == ItemKind::Image,
        }
    }

    pub fn item_kind(self) -> Option<ItemKind> {
        match self {
            Self::All => None,
            Self::Text => Some(ItemKind::Text),
            Self::Image => Some(ItemKind::Image),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct FilterState {
    pub query: String,
    pub kind: KindFilter,
    pub selected: usize,
}

impl fmt::Debug for FilterState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilterState")
            .field("query_len", &self.query.chars().count())
            .field("kind", &self.kind)
            .field("selected", &self.selected)
            .finish()
    }
}

impl Default for FilterState {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterState {
    pub const PAGE_STEP: usize = 8;

    pub fn new() -> Self {
        Self {
            query: String::new(),
            kind: KindFilter::All,
            selected: 0,
        }
    }

    pub fn reset(&mut self) {
        self.query.clear();
        self.kind = KindFilter::All;
        self.selected = 0;
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if query != self.query {
            self.query = query;
            self.selected = 0;
        }
    }

    pub fn set_kind(&mut self, kind: KindFilter) {
        if kind != self.kind {
            self.kind = kind;
            self.selected = 0;
        }
    }

    pub fn clamp(&mut self, len: usize) {
        self.selected = self.selected.min(len.saturating_sub(1));
    }

    pub fn move_up(&mut self, len: usize) {
        self.clamp(len);
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn move_down(&mut self, len: usize) {
        self.clamp(len);
        if len > 0 {
            self.selected = (self.selected + 1).min(len - 1);
        }
    }

    pub fn home(&mut self, len: usize) {
        self.selected = 0;
        self.clamp(len);
    }

    pub fn end(&mut self, len: usize) {
        self.selected = len.saturating_sub(1);
    }

    pub fn page_up(&mut self, len: usize) {
        self.clamp(len);
        self.selected = self.selected.saturating_sub(Self::PAGE_STEP);
    }

    pub fn page_down(&mut self, len: usize) {
        self.clamp(len);
        if len > 0 {
            self.selected = (self.selected + Self::PAGE_STEP).min(len - 1);
        }
    }

    /// Alt+1..Alt+9 quick select. Returns the resulting selected index when valid.
    pub fn quick_select(&mut self, digit: usize, len: usize) -> Option<usize> {
        if !(1..=9).contains(&digit) || digit > len {
            return None;
        }
        self.selected = digit - 1;
        Some(self.selected)
    }

    /// Selection after deleting the entry at `removed_index`.
    pub fn after_delete(&mut self, removed_index: usize, new_len: usize) {
        self.selected = removed_index.min(new_len.saturating_sub(1));
        self.clamp(new_len);
    }

    pub fn selected_index(&self, len: usize) -> Option<usize> {
        if len == 0 {
            None
        } else {
            Some(self.selected.min(len - 1))
        }
    }
}

/// Finds the position of `id` inside a filtered index list (used to keep selection after pin).
pub fn index_of_id(items: &[Item], filtered: &[usize], id: i64) -> Option<usize> {
    filtered
        .iter()
        .position(|&index| items.get(index).is_some_and(|item| item.id == id))
}

/// Precompute lowercase search text for each item once per list load.
pub fn lower_search_texts(items: &[Item]) -> Vec<String> {
    items.iter().map(|item| item.text.to_lowercase()).collect()
}

/// Returns indices into `items` matching the query and kind filter, preserving order.
pub fn filter_indices(items: &[Item], query: &str, kind: KindFilter) -> Vec<usize> {
    filter_indices_cached(items, None, query, kind)
}

/// Like [`filter_indices`], but reuses precomputed lowercase text when available.
pub fn filter_indices_cached(
    items: &[Item],
    lowered: Option<&[String]>,
    query: &str,
    kind: KindFilter,
) -> Vec<usize> {
    let normalized = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(index, item)| {
            kind.matches(item) && matches_item_cached(item, *index, lowered, &normalized)
        })
        .map(|(index, _)| index)
        .collect()
}

fn matches_item_cached(
    item: &Item,
    index: usize,
    lowered: Option<&[String]>,
    query_lower: &str,
) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if item.kind == ItemKind::Image
        && format!("{}×{}", item.width, item.height).contains(query_lower)
    {
        return true;
    }
    match lowered.and_then(|texts| texts.get(index)) {
        Some(text) => text.contains(query_lower),
        None => item.text.to_lowercase().contains(query_lower),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_item(id: i64, text: &str) -> Item {
        Item {
            id,
            kind: ItemKind::Text,
            text: text.to_owned(),
            image_path: String::new(),
            thumb_path: String::new(),
            width: 0,
            height: 0,
            size: text.len() as u64,
            created_at_ms: id,
            pinned: false,
        }
    }

    fn image_item(id: i64, width: u32, height: u32) -> Item {
        Item {
            id,
            kind: ItemKind::Image,
            text: String::new(),
            image_path: format!("images/{id}.png"),
            thumb_path: format!("images/{id}.thumb.png"),
            width,
            height,
            size: 100,
            created_at_ms: id,
            pinned: false,
        }
    }

    #[test]
    fn filter_matches_text_case_insensitively_and_unicode() {
        let items = vec![
            text_item(1, "Hello 中文 123"),
            text_item(2, "world"),
            image_item(3, 800, 600),
        ];
        assert_eq!(filter_indices(&items, "", KindFilter::All), vec![0, 1, 2]);
        assert_eq!(filter_indices(&items, "HELLO", KindFilter::All), vec![0]);
        assert_eq!(filter_indices(&items, " 中文 ", KindFilter::All), vec![0]);
        assert_eq!(filter_indices(&items, "800×600", KindFilter::All), vec![2]);
        assert_eq!(
            filter_indices(&items, "800x600", KindFilter::All),
            Vec::<usize>::new()
        );
        assert_eq!(filter_indices(&items, "", KindFilter::Image), vec![2]);
        assert_eq!(filter_indices(&items, "", KindFilter::Text), vec![0, 1]);
        assert_eq!(
            filter_indices(&items, "zzz", KindFilter::All),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn cached_filter_matches_uncached_results() {
        let items = vec![
            text_item(1, "Hello 中文 123"),
            text_item(2, "world"),
            image_item(3, 800, 600),
        ];
        let lowered = lower_search_texts(&items);
        for query in ["", "HELLO", " 中文 ", "800×600", "world", "zzz"] {
            for kind in [KindFilter::All, KindFilter::Text, KindFilter::Image] {
                assert_eq!(
                    filter_indices_cached(&items, Some(&lowered), query, kind),
                    filter_indices(&items, query, kind),
                    "query={query:?} kind={kind:?}"
                );
            }
        }
    }

    #[test]
    fn navigation_clamps_and_pages() {
        let mut state = FilterState::new();
        state.move_up(5);
        assert_eq!(state.selected, 0);
        state.move_down(5);
        assert_eq!(state.selected, 1);
        state.end(5);
        assert_eq!(state.selected, 4);
        state.move_down(5);
        assert_eq!(state.selected, 4);
        state.home(5);
        assert_eq!(state.selected, 0);
        state.page_down(20);
        assert_eq!(state.selected, 8);
        state.page_down(20);
        assert_eq!(state.selected, 16);
        state.page_up(20);
        assert_eq!(state.selected, 8);
        state.clamp(0);
        assert_eq!(state.selected, 0);
        assert_eq!(state.selected_index(0), None);
        state.page_down(0);
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn query_and_kind_changes_reset_selection() {
        let mut state = FilterState::new();
        state.selected = 3;
        state.set_query("abc");
        assert_eq!((state.selected, state.query.as_str()), (0, "abc"));
        state.selected = 2;
        state.set_query("abc");
        assert_eq!(state.selected, 2);
        state.set_kind(KindFilter::Image);
        assert_eq!(state.selected, 0);
        state.selected = 1;
        state.set_kind(KindFilter::Image);
        assert_eq!(state.selected, 1);
        state.reset();
        assert_eq!(state, FilterState::new());
    }

    #[test]
    fn quick_select_and_after_delete() {
        let mut state = FilterState::new();
        assert_eq!(state.quick_select(3, 5), Some(2));
        assert_eq!(state.quick_select(0, 5), None);
        assert_eq!(state.quick_select(6, 5), None);
        assert_eq!(state.quick_select(10, 20), None);
        state.selected = 4;
        state.after_delete(4, 4);
        assert_eq!(state.selected, 3);
        state.after_delete(0, 0);
        assert_eq!(state.selected, 0);
    }
    #[test]
    fn state_debug_redacts_query() {
        let mut state = FilterState::new();
        state.set_query("SECRET_QUERY_TEXT");
        let rendered = format!("{state:?}");
        assert!(!rendered.contains("SECRET_QUERY_TEXT"));
        assert!(rendered.contains("query_len: 17"));
    }

    #[test]
    fn index_of_id_finds_filtered_position() {
        let items = vec![text_item(10, "a"), image_item(20, 2, 2), text_item(30, "b")];
        let filtered = vec![0, 2];
        assert_eq!(index_of_id(&items, &filtered, 30), Some(1));
        assert_eq!(index_of_id(&items, &filtered, 20), None);
        assert_eq!(index_of_id(&items, &[99], 10), None);
    }
}
