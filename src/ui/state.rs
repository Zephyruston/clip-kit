//! Pure UI state machine for the clipboard panel.
//!
//! This module has no GPUI dependency so navigation, filtering, two-step
//! clear, write-back debounce and toast state can be unit tested directly.

use std::collections::BTreeSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use crate::selection::{
    FilterState, KindFilter, filter_indices_cached, index_of_id, lower_search_texts,
};
use crate::store::{ItemKind, ItemView};

pub const CLEAR_CONFIRM_WINDOW: Duration = Duration::from_secs(3);
pub const TOAST_DURATION: Duration = Duration::from_secs(2);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
pub const BLUR_CLOSE_DELAY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub kind: ToastKind,
    pub text: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteInFlight {
    pub write_id: u64,
    pub item_id: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearClickOutcome {
    Armed { deadline: Instant },
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PendingReload {
    Pin {
        target_id: i64,
        keep_id: i64,
        pinned: bool,
    },
    DeleteSelected {
        target_id: i64,
        old_index: usize,
    },
    DeleteOther {
        target_id: i64,
        keep_id: i64,
    },
    DeleteBatch {
        target_ids: Vec<i64>,
        keep_id: Option<i64>,
        old_index: usize,
    },
    Clear {
        kind: Option<ItemKind>,
    },
}

/// Panel view state. Fields mirror the specification; all user-visible strings
/// are fixed messages and never contain clipboard text or query strings.
#[derive(Debug)]
pub struct PanelUiState {
    pub items: Vec<ItemView>,
    pub filter: FilterState,
    pub filtered_indices: Vec<usize>,
    pub confirm_clear_until: Option<Instant>,
    pub toast: Option<Toast>,
    pub ext_online: bool,
    pub write_in_flight: Option<WriteInFlight>,
    multi_selected: BTreeSet<i64>,
    multi_anchor: Option<i64>,
    toast_seq: u64,
    pending_reload: Option<PendingReload>,
    lowered_texts: Option<Vec<String>>,
}

impl Default for PanelUiState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl PanelUiState {
    pub fn new(ext_online: bool) -> Self {
        Self {
            items: Vec::new(),
            filter: FilterState::new(),
            filtered_indices: Vec::new(),
            confirm_clear_until: None,
            toast: None,
            ext_online,
            write_in_flight: None,
            multi_selected: BTreeSet::new(),
            multi_anchor: None,
            toast_seq: 0,
            pending_reload: None,
            lowered_texts: None,
        }
    }

    /// Reset per-open state: query, filter, selection, confirm, toast, write-back.
    pub fn reset_for_open(&mut self) {
        self.items.clear();
        self.filtered_indices.clear();
        self.filter.reset();
        self.confirm_clear_until = None;
        self.toast = None;
        self.write_in_flight = None;
        self.multi_selected.clear();
        self.multi_anchor = None;
        self.pending_reload = None;
        self.lowered_texts = None;
    }

    pub fn set_ext_online(&mut self, online: bool) {
        self.ext_online = online;
    }

    fn recompute_filtered(&mut self) {
        if !self.filter.query.trim().is_empty() && self.lowered_texts.is_none() {
            self.lowered_texts = Some(lower_search_texts(&self.items));
        }
        let filtered = filter_indices_cached(
            &self.items,
            self.lowered_texts.as_deref(),
            &self.filter.query,
            self.filter.kind,
        );
        self.filtered_indices = filtered;
        self.filter.clamp(self.filtered_indices.len());
    }

    pub fn filtered_len(&self) -> usize {
        self.filtered_indices.len()
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if query != self.filter.query {
            self.clear_multi_selection();
            self.confirm_clear_until = None;
        }
        self.filter.set_query(query);
        self.recompute_filtered();
    }

    pub fn set_kind(&mut self, kind: KindFilter) {
        if kind != self.filter.kind {
            self.clear_multi_selection();
            self.confirm_clear_until = None;
        }
        self.filter.set_kind(kind);
        self.recompute_filtered();
    }

    pub fn multi_count(&self) -> usize {
        self.multi_selected.len()
    }

    pub fn is_multi_selected(&self, id: i64) -> bool {
        self.multi_selected.contains(&id)
    }

    pub fn has_multi_selection(&self) -> bool {
        !self.multi_selected.is_empty()
    }

    pub fn clear_multi_selection(&mut self) -> bool {
        let had_selection = !self.multi_selected.is_empty();
        self.multi_selected.clear();
        self.multi_anchor = None;
        had_selection
    }

    /// Ctrl+click toggles `id` in the multi-selection and moves the active row
    /// to `filtered_index` without activating write-back.
    pub fn ctrl_click_multi(&mut self, id: i64, filtered_index: usize) -> bool {
        let Some(item) = self
            .filtered_indices
            .get(filtered_index)
            .and_then(|index| self.items.get(*index))
        else {
            return false;
        };
        if item.id != id {
            return false;
        }
        if !self.multi_selected.remove(&id) {
            self.multi_selected.insert(id);
        }
        self.multi_anchor = Some(id);
        self.filter.selected = filtered_index;
        true
    }

    /// Shift+click selects the inclusive range from the last ctrl-click anchor
    /// (or the active row) to `filtered_index`, replacing the multi-selection.
    pub fn shift_click_multi(&mut self, filtered_index: usize) -> bool {
        if filtered_index >= self.filtered_indices.len() {
            return false;
        }
        let anchor_index = self
            .multi_anchor
            .and_then(|id| self.filtered_index_of_id(id))
            .or_else(|| {
                self.selected_id()
                    .and_then(|id| self.filtered_index_of_id(id))
            })
            .unwrap_or(filtered_index);
        let (start, end) = if anchor_index <= filtered_index {
            (anchor_index, filtered_index)
        } else {
            (filtered_index, anchor_index)
        };
        self.multi_selected.clear();
        for index in start..=end {
            if let Some(item) = self
                .filtered_indices
                .get(index)
                .and_then(|item_index| self.items.get(*item_index))
            {
                self.multi_selected.insert(item.id);
            }
        }
        self.filter.selected = filtered_index;
        true
    }

    /// Begin deleting all multi-selected visible rows; returns the target ids
    /// in filtered order and records the selection intent for the reload.
    pub fn begin_delete_multi(&mut self) -> Option<Vec<i64>> {
        if self.pending_reload.is_some() || self.multi_selected.is_empty() {
            return None;
        }
        let mut target_ids = Vec::new();
        let mut old_index = None;
        for (filtered_index, &item_index) in self.filtered_indices.iter().enumerate() {
            let Some(item) = self.items.get(item_index) else {
                continue;
            };
            if self.multi_selected.contains(&item.id) {
                if old_index.is_none() {
                    old_index = Some(filtered_index);
                }
                target_ids.push(item.id);
            }
        }
        if target_ids.is_empty() {
            return None;
        }
        let old_index = old_index.unwrap_or(0);
        let keep_id = self
            .selected_id()
            .filter(|id| !self.multi_selected.contains(id));
        self.pending_reload = Some(PendingReload::DeleteBatch {
            target_ids: target_ids.clone(),
            keep_id,
            old_index,
        });
        self.multi_selected.clear();
        self.multi_anchor = None;
        Some(target_ids)
    }

    pub fn move_up(&mut self) {
        self.filter.move_up(self.filtered_indices.len());
    }

    pub fn move_down(&mut self) {
        self.filter.move_down(self.filtered_indices.len());
    }

    pub fn home(&mut self) {
        self.filter.home(self.filtered_indices.len());
    }

    pub fn end(&mut self) {
        self.filter.end(self.filtered_indices.len());
    }

    pub fn page_up(&mut self) {
        self.filter.page_up(self.filtered_indices.len());
    }

    pub fn page_down(&mut self) {
        self.filter.page_down(self.filtered_indices.len());
    }

    pub fn selected_item(&self) -> Option<&ItemView> {
        let index = *self.filtered_indices.get(self.filter.selected)?;
        self.items.get(index)
    }

    pub fn selected_id(&self) -> Option<i64> {
        self.selected_item().map(|item| item.id)
    }

    pub fn item_by_id(&self, id: i64) -> Option<&ItemView> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Position of `id` inside the current filtered list, if visible.
    pub fn filtered_index_of_id(&self, id: i64) -> Option<usize> {
        self.filtered_indices
            .iter()
            .position(|&index| self.items.get(index).is_some_and(|item| item.id == id))
    }

    /// Alt+1..Alt+9 quick select. Returns the selected item id when valid.
    pub fn quick_select(&mut self, digit: usize) -> Option<i64> {
        let len = self.filtered_indices.len();
        let index = self.filter.quick_select(digit, len)?;
        let item_index = *self.filtered_indices.get(index)?;
        self.items.get(item_index).map(|item| item.id)
    }

    pub(crate) fn set_toast(&mut self, kind: ToastKind, text: impl Into<String>, now: Instant) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toast = Some(Toast {
            kind,
            text: text.into(),
            expires_at: now + TOAST_DURATION,
        });
    }

    pub fn toast_seq(&self) -> u64 {
        self.toast_seq
    }

    pub fn expire_toast(&mut self, seq: u64, now: Instant) -> bool {
        if self.toast_seq != seq {
            return false;
        }
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| now >= toast.expires_at)
        {
            self.toast = None;
            return true;
        }
        false
    }

    fn pending_matches(&self, pending: &PendingReload) -> bool {
        match pending {
            PendingReload::Pin {
                target_id, pinned, ..
            } => self
                .item_by_id(*target_id)
                .is_some_and(|item| item.pinned == *pinned),
            PendingReload::DeleteSelected { target_id, .. }
            | PendingReload::DeleteOther { target_id, .. } => self.item_by_id(*target_id).is_none(),
            PendingReload::DeleteBatch { target_ids, .. } => target_ids
                .iter()
                .all(|target_id| self.item_by_id(*target_id).is_none()),
            PendingReload::Clear { kind } => !self
                .items
                .iter()
                .any(|item| !item.pinned && kind.is_none_or(|kind| item.kind == kind)),
        }
    }

    fn restore_selection(&mut self, keep_id: Option<i64>, fallback_index: usize) {
        let len = self.filtered_indices.len();
        if let Some(id) = keep_id
            && let Some(position) = index_of_id(&self.items, &self.filtered_indices, id)
        {
            self.filter.selected = position;
        } else {
            self.filter.selected = fallback_index.min(len.saturating_sub(1));
        }
        self.filter.clamp(len);
    }

    /// Replace the item list (after `ListLoaded`) and apply any pending
    /// selection/toast intent produced by pin/delete/clear. A stale list that
    /// does not yet reflect the pending operation keeps the intent pending.
    pub fn set_items(&mut self, items: Vec<ItemView>, now: Instant) {
        let previous_selected_id = self.selected_id();
        let previous_selected = self.filter.selected;
        self.items = items;
        self.lowered_texts = None;
        self.recompute_filtered();
        let len = self.filtered_indices.len();
        self.filter.clamp(len);
        self.multi_selected
            .retain(|id| self.items.iter().any(|item| item.id == *id));
        if let Some(anchor) = self.multi_anchor
            && self.item_by_id(anchor).is_none()
        {
            self.multi_anchor = None;
        }

        let Some(pending) = self.pending_reload.take() else {
            self.restore_selection(previous_selected_id, previous_selected);
            return;
        };
        if !self.pending_matches(&pending) {
            self.pending_reload = Some(pending);
            self.restore_selection(previous_selected_id, previous_selected);
            return;
        }
        match pending {
            PendingReload::Pin {
                keep_id, pinned, ..
            } => {
                self.restore_selection(Some(keep_id), previous_selected);
                let message = if pinned {
                    "已置顶"
                } else {
                    "已取消置顶"
                };
                self.set_toast(ToastKind::Success, message, now);
            }
            PendingReload::DeleteSelected { old_index, .. } => {
                self.filter.after_delete(old_index, len);
                self.set_toast(ToastKind::Success, "已删除", now);
            }
            PendingReload::DeleteOther { keep_id, .. } => {
                self.restore_selection(Some(keep_id), previous_selected);
                self.set_toast(ToastKind::Success, "已删除", now);
            }
            PendingReload::DeleteBatch {
                target_ids,
                keep_id,
                old_index,
            } => {
                if let Some(keep_id) = keep_id {
                    self.restore_selection(Some(keep_id), old_index);
                } else {
                    self.filter.after_delete(old_index, len);
                }
                let message = if target_ids.len() > 1 {
                    format!("已删除 {} 项", target_ids.len())
                } else {
                    "已删除".to_owned()
                };
                self.set_toast(ToastKind::Success, message, now);
            }
            PendingReload::Clear { kind } => {
                self.filter.selected = 0;
                self.filter.clamp(len);
                let message = match kind {
                    None => "已清空全部未置顶项",
                    Some(ItemKind::Text) => "已清空文本项",
                    Some(ItemKind::Image) => "已清空图片项",
                };
                self.set_toast(ToastKind::Success, message, now);
            }
        }
    }

    /// Prepare a pin toggle for `target_id`; selection remains on the currently
    /// selected item (or the target when nothing is selected).
    pub fn has_pending_reload(&self) -> bool {
        self.pending_reload.is_some()
    }

    pub fn toggle_pin_target(&mut self, target_id: i64) -> Option<(i64, bool)> {
        if self.pending_reload.is_some() {
            return None;
        }
        let target = self.item_by_id(target_id)?;
        let pinned = !target.pinned;
        let keep_id = self.selected_id().unwrap_or(target_id);
        self.pending_reload = Some(PendingReload::Pin {
            target_id,
            keep_id,
            pinned,
        });
        Some((target_id, pinned))
    }

    pub fn toggle_pin_selected(&mut self) -> Option<(i64, bool)> {
        let target_id = self.selected_id()?;
        self.toggle_pin_target(target_id)
    }

    /// Prepare deleting `target_id`. Deleting the selected row uses the
    /// `min(old_index, len - 1)` selection rule; deleting another row keeps the
    /// selected id.
    pub fn delete_item(&mut self, target_id: i64) -> Option<i64> {
        if self.pending_reload.is_some() {
            return None;
        }
        self.item_by_id(target_id)?;
        self.multi_selected.remove(&target_id);
        if self.multi_anchor == Some(target_id) {
            self.multi_anchor = None;
        }
        if self.selected_id() == Some(target_id) {
            let old_index = self.filter.selected;
            self.pending_reload = Some(PendingReload::DeleteSelected {
                target_id,
                old_index,
            });
        } else if let Some(keep_id) = self.selected_id() {
            self.pending_reload = Some(PendingReload::DeleteOther { target_id, keep_id });
        } else {
            self.pending_reload = Some(PendingReload::DeleteSelected {
                target_id,
                old_index: 0,
            });
        }
        Some(target_id)
    }

    pub fn delete_selected(&mut self) -> Option<i64> {
        let target_id = self.selected_id()?;
        self.delete_item(target_id)
    }

    pub fn confirm_clear_active(&self, now: Instant) -> bool {
        self.confirm_clear_until
            .is_some_and(|deadline| now < deadline)
    }

    pub fn click_clear(&mut self, now: Instant) -> ClearClickOutcome {
        if self.confirm_clear_active(now) {
            self.confirm_clear_until = None;
            self.pending_reload = Some(PendingReload::Clear {
                kind: self.filter.kind.item_kind(),
            });
            ClearClickOutcome::Confirm
        } else {
            let deadline = now + CLEAR_CONFIRM_WINDOW;
            self.confirm_clear_until = Some(deadline);
            ClearClickOutcome::Armed { deadline }
        }
    }

    pub fn expire_confirm_clear(&mut self, now: Instant, deadline: Instant) -> bool {
        if self.confirm_clear_until == Some(deadline) && now >= deadline {
            self.confirm_clear_until = None;
            return true;
        }
        false
    }

    pub fn abort_pending(&mut self, now: Instant, message: &'static str) {
        self.pending_reload = None;
        self.set_toast(ToastKind::Error, message, now);
    }

    /// Handle a worker `OperationFailed` event without exposing raw error text.
    pub fn operation_failed(&mut self, op: &str, now: Instant) {
        match op {
            "pin" => {
                if matches!(self.pending_reload, Some(PendingReload::Pin { .. })) {
                    self.pending_reload = None;
                }
                self.set_toast(ToastKind::Error, "置顶失败", now);
            }
            "delete" => {
                if matches!(
                    self.pending_reload,
                    Some(
                        PendingReload::DeleteSelected { .. }
                            | PendingReload::DeleteOther { .. }
                            | PendingReload::DeleteBatch { .. }
                    )
                ) {
                    self.pending_reload = None;
                }
                self.set_toast(ToastKind::Error, "删除失败", now);
            }
            "clear_unpinned" => {
                if matches!(self.pending_reload, Some(PendingReload::Clear { .. })) {
                    self.pending_reload = None;
                }
                self.set_toast(ToastKind::Error, "清空失败", now);
            }
            "load_list" => self.set_toast(ToastKind::Error, "加载失败", now),
            _ => self.set_toast(ToastKind::Error, "操作失败", now),
        }
    }

    pub fn begin_write(&mut self, item_id: i64, write_id: u64) -> bool {
        if self.write_in_flight.is_some() || write_id == 0 {
            return false;
        }
        self.write_in_flight = Some(WriteInFlight { write_id, item_id });
        true
    }

    pub fn write_matches(&self, item_id: i64, write_id: u64) -> bool {
        self.write_in_flight == Some(WriteInFlight { write_id, item_id })
    }

    pub fn write_succeeded(&mut self, write_id: u64, now: Instant) -> bool {
        if self
            .write_in_flight
            .is_some_and(|write| write.write_id == write_id)
        {
            self.write_in_flight = None;
            self.set_toast(ToastKind::Success, "✓ 已复制", now);
            true
        } else {
            false
        }
    }

    pub fn write_failed(&mut self, write_id: u64, reason: &'static str, now: Instant) -> bool {
        if self
            .write_in_flight
            .is_some_and(|write| write.write_id == write_id)
        {
            self.write_in_flight = None;
            self.set_toast(ToastKind::Error, format!("写回失败：{reason}"), now);
            true
        } else {
            false
        }
    }
}

/// Compact content tag shown in the high-density panel rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    Text,
    Image,
    Url,
    Mail,
    Cmd,
    Code,
}

impl ContentType {
    pub fn tag(self) -> &'static str {
        match self {
            Self::Text => "TXT",
            Self::Image => "IMG",
            Self::Url => "URL",
            Self::Mail => "MAIL",
            Self::Cmd => "CMD",
            Self::Code => "CODE",
        }
    }
}

const CMD_WORDS: &[&str] = &[
    "git", "cargo", "make", "npm", "pnpm", "rg", "fd", "jq", "cd", "ls", "docker", "node", "dnf",
    "brew", "apt", "cp", "mv", "mkdir", "echo", "curl", "wget", "ssh",
];

const CODE_PREFIXES: &[&str] = &[
    "let", "const", "fn", "func", "def", "class", "import", "export",
];

fn starts_with_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    text.as_bytes()
        .get(..prefix.len())
        .is_some_and(|bytes| bytes.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn at_word_boundary(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
}

fn is_email_address(text: &str) -> bool {
    if !text.is_ascii() {
        return false;
    }
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || domain.contains('@')
        || !local
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'+' | b'-'))
    {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

fn is_command(text: &str) -> bool {
    if text.starts_with("#!/") {
        return true;
    }
    if CMD_WORDS
        .iter()
        .any(|word| text.starts_with(word) && at_word_boundary(&text[word.len()..]))
    {
        return true;
    }
    ["python", "pip"].into_iter().any(|base| {
        let Some(rest) = text.strip_prefix(base) else {
            return false;
        };
        let rest = match rest.as_bytes().first() {
            Some(byte) if byte.is_ascii_digit() => &rest[1..],
            _ => rest,
        };
        at_word_boundary(rest)
    })
}

fn contains_word_colon_value(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for (index, &ch) in chars.iter().enumerate() {
        if ch != ':' || index == 0 {
            continue;
        }
        let previous = chars[index - 1];
        if !(previous.is_ascii_alphanumeric() || previous == '_') {
            continue;
        }
        let mut next = index + 1;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        if next < chars.len() {
            return true;
        }
    }
    false
}

fn looks_like_multiline_code(text: &str) -> bool {
    if text.contains("=>") || contains_word_colon_value(text) {
        return true;
    }
    text.split('\n').any(|line| {
        line.trim_end().ends_with(';')
            || line.trim_start().starts_with("fn")
            || line.trim_start().starts_with("let")
            || line.trim_start().starts_with("const")
            || line.trim_start().starts_with('#')
    })
}

/// Lightweight content-type inference used for the row type tag.
///
/// Mirrors the classification rules of the design prototype (`docs/design/
/// ui-candidates/shared/engine.js`) so the GPUI panel labels items identically.
pub fn classify_text(text: &str) -> ContentType {
    if starts_with_ignore_ascii_case(text, "http://")
        || starts_with_ignore_ascii_case(text, "https://")
    {
        return ContentType::Url;
    }
    if is_email_address(text) {
        return ContentType::Mail;
    }
    if is_command(text) {
        return ContentType::Cmd;
    }
    if text.contains('\n') && looks_like_multiline_code(text) {
        return ContentType::Code;
    }
    if CODE_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix) && at_word_boundary(&text[prefix.len()..]))
        || matches!(
            text.chars().last(),
            Some('{' | '}' | '(' | ')' | ';' | '=' | '>')
        )
    {
        return ContentType::Code;
    }
    ContentType::Text
}

/// Case-insensitive (Unicode lowercase) match byte ranges in `text`.
pub fn highlight_ranges(text: &str, query: &str) -> Vec<Range<usize>> {
    let query_chars: Vec<char> = query.trim().to_lowercase().chars().collect();
    if query_chars.is_empty() {
        return Vec::new();
    }
    let mut lowered_chars: Vec<char> = Vec::with_capacity(text.chars().count());
    let mut original_ranges: Vec<(usize, usize)> = Vec::with_capacity(text.chars().count());
    for (byte_index, ch) in text.char_indices() {
        let end = byte_index + ch.len_utf8();
        for lowered in ch.to_lowercase() {
            lowered_chars.push(lowered);
            original_ranges.push((byte_index, end));
        }
    }
    let mut ranges = Vec::new();
    let query_len = query_chars.len();
    let mut index = 0;
    while index + query_len <= lowered_chars.len() {
        if lowered_chars[index..index + query_len] == query_chars[..] {
            let start = original_ranges[index].0;
            let end = original_ranges[index + query_len - 1].1;
            ranges.push(start..end);
            index += query_len;
        } else {
            index += 1;
        }
    }
    ranges
}

/// Compact age label used in row metadata (`now`, `5m`, `3h`, `2d`, `1w`).
pub fn compact_time(created_at_ms: i64, now_ms: i64) -> String {
    let delta_ms = now_ms.saturating_sub(created_at_ms);
    if delta_ms < 0 {
        return "now".to_owned();
    }
    let seconds = delta_ms / 1000;
    if seconds < 60 {
        "now".to_owned()
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else if seconds < 7 * 86_400 {
        format!("{}d", seconds / 86_400)
    } else {
        format!("{}w", seconds / (7 * 86_400))
    }
}

/// Byte size without the separating space (`512B`, `2.4KB`).
pub fn compact_bytes(bytes: u64) -> String {
    format_bytes(bytes).replace(' ', "")
}

/// Relative time label used in item metadata.
pub fn relative_time(created_at_ms: i64, now_ms: i64) -> String {
    let delta_ms = now_ms.saturating_sub(created_at_ms);
    if delta_ms < 0 {
        return "刚刚".to_owned();
    }
    let seconds = delta_ms / 1000;
    if seconds < 60 {
        "刚刚".to_owned()
    } else if seconds < 3600 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 86_400 {
        format!("{} 小时前", seconds / 3600)
    } else if seconds < 172_800 {
        "昨天".to_owned()
    } else {
        format!("{} 天前", seconds / 86_400)
    }
}

/// Line count for a text history item.
pub fn text_line_count(text: &str) -> usize {
    text.lines().count().max(1)
}

const PREVIEW_CHARS: usize = 120;
/// Approximate width in monospace columns of the row preview cell; text wider
/// than this is visually ellipsized even when shorter than `PREVIEW_CHARS`.
const ROW_PREVIEW_COLUMNS: usize = 30;
/// Upper bounds for the text hover preview excerpt.
const HOVER_PREVIEW_MAX_CHARS: usize = 1200;
const HOVER_PREVIEW_MAX_LINES: usize = 32;

fn display_columns(ch: char) -> usize {
    match ch {
        '\t' => 4,
        ch if ch.is_control() => 0,
        ch if ch.is_ascii() => 1,
        _ => 2,
    }
}

/// Single-line, bounded preview of a potentially very large text item.
pub fn text_preview(text: &str) -> String {
    let mut out = String::new();
    let mut truncated = false;
    let mut previous_space = false;
    for (index, ch) in text.chars().enumerate() {
        if index >= PREVIEW_CHARS {
            truncated = true;
            break;
        }
        if ch.is_whitespace() {
            if !previous_space && !out.is_empty() {
                out.push(' ');
                previous_space = true;
            }
        } else {
            out.push(ch);
            previous_space = false;
        }
    }
    let mut result = out.trim_end().to_owned();
    if truncated {
        result.push('…');
    }
    result
}

/// Whether the single-line row preview hides part of `text`. Multiline or
/// wide text can be hovered to open the expanded text preview card.
pub fn text_needs_hover_preview(text: &str) -> bool {
    if text_line_count(text) > 1 {
        return true;
    }
    text_preview(text)
        .chars()
        .map(display_columns)
        .sum::<usize>()
        > ROW_PREVIEW_COLUMNS
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHoverExcerpt {
    pub text: String,
    pub truncated: bool,
}

/// Bounded excerpt rendered in the hover preview card, preserving line breaks.
pub fn text_hover_excerpt(text: &str) -> TextHoverExcerpt {
    let mut out = String::new();
    let mut lines = 1usize;
    let mut truncated = false;
    for (chars, ch) in text.chars().enumerate() {
        if chars >= HOVER_PREVIEW_MAX_CHARS || (ch == '\n' && lines >= HOVER_PREVIEW_MAX_LINES) {
            truncated = true;
            break;
        }
        out.push(ch);
        if ch == '\n' {
            lines += 1;
        }
    }
    TextHoverExcerpt {
        text: out.trim_end().to_owned(),
        truncated,
    }
}

/// Approximate wrapped line count at `columns` monospace columns per line.
pub fn text_wrap_line_count(text: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    let mut total = 0usize;
    for line in text.split('\n') {
        let mut used = 0usize;
        let mut lines = 1usize;
        for ch in line.chars() {
            let width = display_columns(ch).max(1);
            if used > 0 && used + width > columns {
                lines += 1;
                used = 0;
            }
            used += width;
        }
        total += lines;
    }
    total.max(1)
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / MB)
    }
}

pub fn image_format_label(image_path: &str) -> &'static str {
    if image_path.ends_with(".jpg") || image_path.ends_with(".jpeg") {
        "JPEG"
    } else if image_path.ends_with(".png") {
        "PNG"
    } else {
        "图片"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Item, ItemKind};

    fn text_item(id: i64, text: &str, pinned: bool) -> Item {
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
            pinned,
        }
    }

    fn image_item(id: i64, width: u32, height: u32, pinned: bool) -> Item {
        Item {
            id,
            kind: ItemKind::Image,
            text: String::new(),
            image_path: format!("images/{id}.png"),
            thumb_path: format!("images/{id}.thumb.png"),
            width,
            height,
            size: 1024,
            created_at_ms: id,
            pinned,
        }
    }

    #[test]
    fn filter_kind_and_navigation_state() {
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(3, "Hello 中文", false),
                text_item(2, "world", false),
                image_item(1, 800, 600, false),
            ],
            Instant::now(),
        );
        assert_eq!(state.filtered_len(), 3);
        state.set_query("hello");
        assert_eq!(state.filtered_len(), 1);
        assert_eq!(state.selected_item().map(|item| item.id), Some(3));
        state.set_query("");
        assert_eq!(state.filtered_len(), 3);
        state.set_kind(KindFilter::Image);
        assert_eq!(state.filtered_len(), 1);
        assert_eq!(state.selected_id(), Some(1));
        state.set_kind(KindFilter::All);
        state.end();
        assert_eq!(state.filter.selected, 2);
        state.page_up();
        assert_eq!(state.filter.selected, 0);
        state.page_down();
        assert_eq!(state.filter.selected, 2);
        state.home();
        state.move_up();
        assert_eq!(state.filter.selected, 0);
        state.move_down();
        assert_eq!(state.filter.selected, 1);
    }

    #[test]
    fn quick_select_respects_filtered_bounds() {
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(3, "a", false),
                text_item(2, "b", false),
                image_item(1, 10, 20, false),
            ],
            Instant::now(),
        );
        assert_eq!(state.quick_select(2), Some(2));
        assert_eq!(state.filter.selected, 1);
        assert_eq!(state.quick_select(4), None);
        assert_eq!(state.quick_select(0), None);
        state.set_query("b");
        assert_eq!(state.quick_select(1), Some(2));
    }

    #[test]
    fn delete_keeps_adjacent_selection_and_shows_toast() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(3, "c", false),
                text_item(2, "b", false),
                text_item(1, "a", false),
            ],
            now,
        );
        state.move_down();
        assert_eq!(state.selected_id(), Some(2));
        assert_eq!(state.delete_selected(), Some(2));
        state.set_items(
            vec![text_item(3, "c", false), text_item(1, "a", false)],
            now,
        );
        assert_eq!(state.selected_id(), Some(1));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已删除")
        );

        // Deleting the last row clamps to the new last row.
        state.move_down();
        assert_eq!(state.selected_id(), Some(1));
        assert_eq!(state.delete_selected(), Some(1));
        state.set_items(vec![text_item(3, "c", false)], now);
        assert_eq!(state.selected_id(), Some(3));
        assert_eq!(state.filter.selected, 0);

        // Deleting a non-selected row keeps the selected id.
        state.set_items(
            vec![
                text_item(5, "e", false),
                text_item(4, "d", false),
                text_item(3, "c", false),
            ],
            now,
        );
        state.home();
        state.move_down();
        assert_eq!(state.selected_id(), Some(4));
        assert_eq!(state.delete_item(5), Some(5));
        state.set_items(
            vec![text_item(4, "d", false), text_item(3, "c", false)],
            now,
        );
        assert_eq!(state.selected_id(), Some(4));
    }

    #[test]
    fn pin_keeps_selected_id_across_reorder() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(3, "c", false),
                text_item(2, "b", false),
                image_item(1, 10, 20, false),
            ],
            now,
        );
        state.move_down();
        assert_eq!(state.selected_id(), Some(2));
        assert_eq!(state.toggle_pin_selected(), Some((2, true)));
        state.set_items(
            vec![
                text_item(2, "b", true),
                text_item(3, "c", false),
                image_item(1, 10, 20, false),
            ],
            now,
        );
        assert_eq!(state.selected_id(), Some(2));
        assert_eq!(state.selected_item().map(|item| item.pinned), Some(true));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已置顶")
        );

        // Pinning a non-selected row via its star keeps the current selection.
        state.move_down();
        assert_eq!(state.selected_id(), Some(3));
        assert_eq!(state.toggle_pin_target(1), Some((1, true)));
        state.set_items(
            vec![
                text_item(2, "b", true),
                image_item(1, 10, 20, true),
                text_item(3, "c", false),
            ],
            now,
        );
        assert_eq!(state.selected_id(), Some(3));
    }

    #[test]
    fn clear_requires_second_click_and_times_out_after_three_seconds() {
        let t0 = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(vec![text_item(2, "b", false), text_item(1, "a", false)], t0);

        assert!(matches!(
            state.click_clear(t0),
            ClearClickOutcome::Armed { .. }
        ));
        assert!(state.confirm_clear_active(t0 + Duration::from_secs(2)));
        // Expiry restores the unarmed state and re-arms on the next click.
        let deadline = state.confirm_clear_until.expect("armed deadline");
        assert!(!state.expire_confirm_clear(t0 + Duration::from_secs(2), deadline));
        assert!(state.expire_confirm_clear(t0 + Duration::from_secs(3), deadline));
        assert!(!state.confirm_clear_active(t0 + Duration::from_secs(3)));
        assert!(matches!(
            state.click_clear(t0 + Duration::from_secs(3)),
            ClearClickOutcome::Armed { .. }
        ));
        assert!(matches!(
            state.click_clear(t0 + Duration::from_secs(4)),
            ClearClickOutcome::Confirm
        ));
        state.set_items(vec![text_item(2, "b", true)], t0);
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已清空全部未置顶项")
        );
        assert_eq!(state.selected_id(), Some(2));
    }

    #[test]
    fn write_in_flight_debounces_and_reports_failures_without_content() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(vec![text_item(7, "SECRET_MARKER_STATE", false)], now);
        assert!(state.begin_write(7, 1));
        assert!(!state.begin_write(7, 2), "second write must be ignored");
        assert!(state.write_matches(7, 1));
        assert!(!state.write_matches(7, 2));
        assert!(!state.write_failed(99, "超时", now));
        assert!(state.write_failed(1, "扩展未连接", now));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("写回失败：扩展未连接")
        );
        assert!(state.write_in_flight.is_none());
        let rendered = format!("{state:?}");
        assert!(!rendered.contains("SECRET_MARKER_STATE"));

        assert!(state.begin_write(7, 3));
        assert!(state.write_succeeded(3, now));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("✓ 已复制")
        );
        assert!(state.write_in_flight.is_none());
    }

    #[test]
    fn operation_failed_maps_to_fixed_messages_and_clears_pending() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(vec![text_item(5, "a", false)], now);
        state.toggle_pin_selected();
        state.operation_failed("pin", now);
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("置顶失败")
        );
        state.begin_write(5, 11);
        assert!(!state.write_failed(99, "内容不可用", now));
        assert!(state.write_in_flight.is_some());
        assert!(state.write_failed(11, "内容不可用", now));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("写回失败：内容不可用")
        );
        assert!(state.write_in_flight.is_none());
        state.operation_failed("load_list", now);
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("加载失败")
        );
    }

    #[test]
    fn toast_expires_and_reset_clears_session_state() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(vec![text_item(1, "a", false)], now);
        state.begin_write(1, 1);
        state.write_succeeded(1, now);
        let seq = state.toast_seq();
        assert!(!state.expire_toast(seq, now + Duration::from_millis(100)));
        assert!(state.expire_toast(seq, now + TOAST_DURATION));
        assert!(state.toast.is_none());

        state.set_query("abc");
        state.click_clear(now);
        state.set_ext_online(false);
        state.reset_for_open();
        assert!(state.items.is_empty());
        assert!(state.filtered_indices.is_empty());
        assert!(state.filter.query.is_empty());
        assert_eq!(state.filter.kind, KindFilter::All);
        assert_eq!(state.filter.selected, 0);
        assert!(state.confirm_clear_until.is_none());
        assert!(state.toast.is_none());
        assert!(state.write_in_flight.is_none());
        assert!(!state.ext_online);
    }

    #[test]
    fn set_items_preserves_selection_by_id_on_plain_reload() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![text_item(3, "c", false), text_item(2, "b", false)],
            now,
        );
        state.move_down();
        assert_eq!(state.selected_id(), Some(2));
        state.set_items(
            vec![
                text_item(4, "d", false),
                text_item(3, "c", false),
                text_item(2, "b", false),
            ],
            now,
        );
        assert_eq!(state.selected_id(), Some(2));
        assert_eq!(state.filter.selected, 2);
    }

    #[test]
    fn stale_list_does_not_consume_pending_operation() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![text_item(2, "b", false), text_item(1, "a", false)],
            now,
        );
        assert_eq!(state.toggle_pin_selected(), Some((2, true)));
        // Old snapshot before pin completes: keep pending intent, no toast.
        state.set_items(
            vec![text_item(2, "b", false), text_item(1, "a", false)],
            now,
        );
        assert!(state.has_pending_reload());
        assert!(state.toast.is_none());
        // Fresh snapshot reflects pin: intent applied and toast shown.
        state.set_items(vec![text_item(2, "b", true), text_item(1, "a", false)], now);
        assert!(!state.has_pending_reload());
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已置顶")
        );

        // Delete pending intent survives a stale list containing the item.
        assert_eq!(state.delete_selected(), Some(2));
        state.set_items(vec![text_item(2, "b", true), text_item(1, "a", false)], now);
        assert!(state.has_pending_reload());
        state.set_items(vec![text_item(1, "a", false)], now);
        assert!(!state.has_pending_reload());
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已删除")
        );

        // Clear pending intent waits until no unpinned items remain.
        state.click_clear(now);
        assert!(matches!(state.click_clear(now), ClearClickOutcome::Confirm));
        state.set_items(vec![text_item(3, "c", true), text_item(4, "d", false)], now);
        assert!(state.has_pending_reload());
        state.set_items(vec![text_item(3, "c", true)], now);
        assert!(!state.has_pending_reload());
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已清空全部未置顶项")
        );
    }

    #[test]
    fn filtered_index_of_id_only_finds_visible_items() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(2, "hello 中文", false),
                text_item(1, "world", false),
            ],
            now,
        );
        assert_eq!(state.filtered_index_of_id(2), Some(0));
        assert_eq!(state.filtered_index_of_id(1), Some(1));
        state.set_query("hello");
        assert_eq!(state.filtered_index_of_id(2), Some(0));
        assert_eq!(state.filtered_index_of_id(1), None);
        assert_eq!(state.filtered_index_of_id(999), None);
    }

    #[test]
    fn query_filter_reuses_lowercase_cache_across_updates() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(2, "Hello 中文", false),
                text_item(1, "world", false),
            ],
            now,
        );
        state.set_query("hello");
        assert_eq!(state.filtered_len(), 1);
        state.set_query("WORLD");
        assert_eq!(state.filtered_len(), 1);
        state.set_query("中文");
        assert_eq!(state.filtered_len(), 1);
        assert_eq!(state.selected_id(), Some(2));
    }

    #[test]
    fn scoped_clear_tracks_active_filter_and_keeps_pinned_items() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                image_item(4, 10, 10, true),
                image_item(3, 10, 10, false),
                text_item(2, "pinned", true),
                text_item(1, "plain", false),
            ],
            now,
        );
        state.set_kind(KindFilter::Text);
        assert!(matches!(
            state.click_clear(now),
            ClearClickOutcome::Armed { .. }
        ));
        assert!(matches!(state.click_clear(now), ClearClickOutcome::Confirm));
        // A stale list that still has unpinned text keeps the intent pending.
        state.set_items(
            vec![
                image_item(4, 10, 10, true),
                image_item(3, 10, 10, false),
                text_item(2, "pinned", true),
                text_item(1, "plain", false),
            ],
            now,
        );
        assert!(state.has_pending_reload());
        state.set_items(
            vec![
                image_item(4, 10, 10, true),
                image_item(3, 10, 10, false),
                text_item(2, "pinned", true),
            ],
            now,
        );
        assert!(!state.has_pending_reload());
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已清空文本项")
        );

        // Switching filters clears any armed confirmation.
        state.set_kind(KindFilter::Image);
        assert!(matches!(
            state.click_clear(now),
            ClearClickOutcome::Armed { .. }
        ));
        state.set_kind(KindFilter::All);
        assert!(state.confirm_clear_until.is_none());
        state.set_kind(KindFilter::Image);
        assert!(matches!(
            state.click_clear(now),
            ClearClickOutcome::Armed { .. }
        ));
        assert!(matches!(state.click_clear(now), ClearClickOutcome::Confirm));
        state.set_items(
            vec![image_item(4, 10, 10, true), text_item(2, "pinned", true)],
            now,
        );
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已清空图片项")
        );
        assert_eq!(state.selected_id(), Some(4));
    }

    #[test]
    fn multi_select_tracks_ctrl_shift_ranges_and_batch_delete() {
        let now = Instant::now();
        let mut state = PanelUiState::new(true);
        state.set_items(
            vec![
                text_item(5, "e", false),
                text_item(4, "d", false),
                text_item(3, "c", false),
            ],
            now,
        );
        assert!(state.ctrl_click_multi(5, 0));
        assert_eq!(state.selected_id(), Some(5));
        assert_eq!(state.multi_count(), 1);
        assert!(state.is_multi_selected(5));
        assert!(state.ctrl_click_multi(3, 2));
        assert_eq!(state.selected_id(), Some(3));
        assert_eq!(state.multi_count(), 2);
        assert!(state.ctrl_click_multi(5, 0));
        assert!(!state.is_multi_selected(5));
        assert_eq!(state.multi_count(), 1);
        assert!(!state.ctrl_click_multi(5, 9));

        // Shift+click selects the range from the ctrl-click anchor.
        assert!(state.shift_click_multi(1));
        assert_eq!(state.multi_count(), 2);
        assert!(state.is_multi_selected(5));
        assert!(state.is_multi_selected(4));
        assert!(state.shift_click_multi(2));
        assert_eq!(state.multi_count(), 3);
        assert!(state.is_multi_selected(3));

        state.clear_multi_selection();
        state.set_items(
            vec![
                text_item(5, "e", false),
                text_item(4, "d", false),
                image_item(3, 10, 10, false),
            ],
            now,
        );
        assert!(state.ctrl_click_multi(5, 0));
        assert!(state.ctrl_click_multi(3, 2));
        // Move the active row to an item outside the multi-selection.
        state.home();
        state.move_down();
        assert_eq!(state.selected_id(), Some(4));
        assert_eq!(state.begin_delete_multi(), Some(vec![5, 3]));
        assert_eq!(state.multi_count(), 0);
        assert!(state.has_pending_reload());
        // A stale list keeps the batch deletion pending.
        state.set_items(
            vec![
                text_item(5, "e", false),
                text_item(4, "d", false),
                image_item(3, 10, 10, false),
            ],
            now,
        );
        assert!(state.has_pending_reload());
        state.set_items(vec![text_item(4, "d", false)], now);
        assert!(!state.has_pending_reload());
        assert_eq!(state.selected_id(), Some(4));
        assert_eq!(
            state.toast.as_ref().map(|t| t.text.as_str()),
            Some("已删除 2 项")
        );

        // Filter/query changes cancel any pending multi-selection.
        state.set_items(
            vec![text_item(5, "e", false), image_item(3, 10, 10, false)],
            now,
        );
        assert!(state.ctrl_click_multi(5, 0));
        state.set_kind(KindFilter::Text);
        assert_eq!(state.multi_count(), 0);
        assert!(state.ctrl_click_multi(5, 0));
        state.set_query("e");
        assert_eq!(state.multi_count(), 0);
    }

    #[test]
    fn formatting_helpers_are_bounded_and_readable() {
        assert_eq!(relative_time(1_000, 1_500), "刚刚");
        assert_eq!(relative_time(0, 120_000), "2 分钟前");
        assert_eq!(relative_time(0, 3_600_000), "1 小时前");
        assert_eq!(relative_time(0, 90_000_000), "昨天");
        assert_eq!(relative_time(0, 259_200_000), "3 天前");
        assert_eq!(relative_time(10_000, 0), "刚刚");

        assert_eq!(text_line_count("one\ntwo\n"), 2);
        assert_eq!(text_line_count("one"), 1);
        let huge = format!("hello\n{}", "x".repeat(10_000));
        let preview = text_preview(&huge);
        assert!(preview.chars().count() <= PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
        assert!(!preview.contains('\n'));

        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(image_format_label("images/a.png"), "PNG");
        assert_eq!(image_format_label("images/a.jpg"), "JPEG");

        assert!(!text_needs_hover_preview("hello"));
        assert!(!text_needs_hover_preview(&"x".repeat(30)));
        assert!(text_needs_hover_preview(&"x".repeat(31)));
        assert!(text_needs_hover_preview(&"中".repeat(16)));
        assert!(text_needs_hover_preview("line one\nline two"));
        let short = text_hover_excerpt("line one\nline two");
        assert!(!short.truncated);
        assert_eq!(short.text, "line one\nline two");
        let huge = format!("{}\n tail", "x".repeat(2_000));
        let excerpt = text_hover_excerpt(&huge);
        assert!(excerpt.truncated);
        assert!(excerpt.text.chars().count() <= HOVER_PREVIEW_MAX_CHARS);
        let many_lines = "a\n".repeat(100);
        let excerpt = text_hover_excerpt(&many_lines);
        assert!(excerpt.truncated);
        assert_eq!(excerpt.text.lines().count(), HOVER_PREVIEW_MAX_LINES);
        assert_eq!(text_wrap_line_count("abcdef", 4), 2);
        assert_eq!(text_wrap_line_count("你好世界", 4), 2);
        assert_eq!(text_wrap_line_count("a\n\nb", 10), 3);
    }

    #[test]
    fn content_type_classification_matches_prototype_rules() {
        assert_eq!(
            classify_text("https://docs.gnome.org/hig/overview/design-principles.html"),
            ContentType::Url
        );
        assert_eq!(classify_text("HTTP://example.com/x"), ContentType::Url);
        assert_eq!(classify_text("hello@example.com"), ContentType::Mail);
        assert_eq!(classify_text("hello@example.com\n"), ContentType::Text);
        assert_eq!(classify_text("hello@localhost"), ContentType::Text);
        assert_eq!(
            classify_text("make verify && make security"),
            ContentType::Cmd
        );
        assert_eq!(
            classify_text("git stash push -m \"wip: ui candidates\""),
            ContentType::Cmd
        );
        assert_eq!(
            classify_text("cargo build --release && ./target/release/clip-kit toggle"),
            ContentType::Cmd
        );
        assert_eq!(classify_text("python3 -m http.server"), ContentType::Cmd);
        assert_eq!(classify_text("pipeline --version"), ContentType::Text);
        assert_eq!(
            classify_text("#!/usr/bin/env bash\nset -euo pipefail"),
            ContentType::Cmd
        );
        assert_eq!(
            classify_text("let items = list.filter(it => it.kind === \"text\");"),
            ContentType::Code
        );
        assert_eq!(
            classify_text("fn relative_time(delta_ms: i64) -> String {\n    \"x\".to_owned()\n}"),
            ContentType::Code
        );
        assert_eq!(
            classify_text("---\ntitle: 剪贴板 UI 候选\ntags: [gpui, gnome, wayland]\n---"),
            ContentType::Code
        );
        assert_eq!(
            classify_text("生日快乐！🎉 周六聚餐别忘了。"),
            ContentType::Text
        );
        assert_eq!(
            classify_text("3f2b9c1e-8a4d-4e6f-9b0a-1c2d3e4f5a6b"),
            ContentType::Text
        );
        assert_eq!(classify_text("#3584e4"), ContentType::Text);
        assert_eq!(classify_text("The quick brown fox."), ContentType::Text);
        assert_eq!(classify_text("value()"), ContentType::Code);
        assert_eq!(ContentType::Image.tag(), "IMG");
        assert_eq!(ContentType::Cmd.tag(), "CMD");
    }

    #[test]
    fn compact_metadata_and_highlight_ranges_are_bounded() {
        assert_eq!(compact_bytes(512), "512B");
        assert_eq!(compact_bytes(2048), "2.0KB");
        assert_eq!(compact_bytes(3 * 1024 * 1024), "3.0MB");

        assert_eq!(compact_time(1_000, 500), "now");
        assert_eq!(compact_time(0, 59_000), "now");
        assert_eq!(compact_time(0, 120_000), "2m");
        assert_eq!(compact_time(0, 3_600_000), "1h");
        assert_eq!(compact_time(0, 86_400_000), "1d");
        assert_eq!(compact_time(0, 7 * 86_400_000), "1w");

        assert!(highlight_ranges("Hello 中文 world", "").is_empty());
        assert!(highlight_ranges("Hello 中文 world", "   ").is_empty());
        let text = "Hello 中文 hello";
        let ranges = highlight_ranges(text, "HELLO");
        assert_eq!(ranges, vec![0..5, 13..18]);
        assert_eq!(&text[ranges[0].clone()], "Hello");
        assert_eq!(&text[ranges[1].clone()], "hello");
        let ranges = highlight_ranges("你好世界你好", "你好");
        assert_eq!(ranges, vec![0..6, 12..18]);
        // Lowercase expansion maps back to the original string boundary.
        let text = "İx";
        let ranges = highlight_ranges(text, "i");
        assert!(!ranges.is_empty());
        assert!(ranges.iter().all(|range| text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)));
    }
}
