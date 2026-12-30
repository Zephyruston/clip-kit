//! GPUI panel view: window content, rendering, keyboard/mouse actions,
//! hover previews and write-back coordination.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Entity,
    FocusHandle, Focusable, Font, FontWeight, HighlightStyle, KeyDownEvent, ListAlignment,
    ListState, Modifiers, ModifiersChangedEvent, ObjectFit, Render, SharedString, StyledText,
    Subscription, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowDecorations,
    WindowKind, WindowOptions, actions, div, img, list, prelude::*, px, relative, rgb, rgba, size,
    svg,
};

use crate::bridge::{APP_ID, AutoPasteConfig};
use crate::selection::KindFilter;
use crate::store::{ItemKind, ItemView, MAX_ITEMS};
use crate::ui::icons::{CLOSE_SVG, STAR_FILLED_SVG, STAR_OUTLINE_SVG, WARNING_SVG};
use crate::ui::images::{ImageEntry, ImageLoader};
use crate::ui::input::{self, SearchInput, SearchInputChanged};
use crate::ui::runtime::{ConfigError, ExtensionHandle, WriteFailure, next_write_id};
use crate::ui::state::{
    BLUR_CLOSE_DELAY, CLEAR_CONFIRM_WINDOW, ClearClickOutcome, ContentType, PanelUiState,
    TOAST_DURATION, TextHoverExcerpt, ToastKind, WRITE_TIMEOUT, classify_text, compact_bytes,
    compact_time, format_bytes, highlight_ranges, image_format_label, text_hover_excerpt,
    text_line_count, text_needs_hover_preview, text_preview, text_wrap_line_count,
};
use crate::worker::CoreCommand;

pub const WINDOW_TITLE: &str = "clip-kit";

const ROW_HEIGHT: f32 = 30.;

const C_BG: u32 = 0x0f1115;
const C_BAR: u32 = 0x161a21;
const C_FG: u32 = 0xc8d0dc;
const C_DIM: u32 = 0x7d8797;
const C_FAINT: u32 = 0x4b5566;
const C_BORDER: u32 = 0x1f2530;
const C_HAIR: u32 = 0x171c25;
const C_OUTER_BORDER: u32 = 0x262d3a;
const C_ACCENT: u32 = 0xffb86c;
const C_ACCENT_FG: u32 = 0x16130c;
const C_PIN: u32 = 0xffd43b;
const C_DANGER: u32 = 0xff7a85;
const C_SUCCESS: u32 = 0x9ece6a;
const C_TYPE_TEXT: u32 = 0x7aa2f7;
const C_TYPE_IMAGE: u32 = 0xbb9af7;
const C_TYPE_URL: u32 = 0x7dcfff;
const C_TYPE_CODE: u32 = 0x9ece6a;
const C_TYPE_CMD: u32 = 0xe0af68;
const C_TYPE_MAIL: u32 = 0xf7768e;

fn type_color(content_type: ContentType) -> gpui::Rgba {
    match content_type {
        ContentType::Text => rgb(C_TYPE_TEXT),
        ContentType::Image => rgb(C_TYPE_IMAGE),
        ContentType::Url => rgb(C_TYPE_URL),
        ContentType::Mail => rgb(C_TYPE_MAIL),
        ContentType::Cmd => rgb(C_TYPE_CMD),
        ContentType::Code => rgb(C_TYPE_CODE),
    }
}

/// Resolve the dense terminal-style font stack from installed system fonts,
/// falling back to GPUI's default UI font when no monospace family is found.
fn resolve_panel_font(available: &[String]) -> Font {
    let has = |name: &str| available.iter().any(|font| font == name);
    let Some(primary) = [
        "JetBrains Mono",
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Adwaita Mono",
    ]
    .into_iter()
    .find(|name| has(name)) else {
        return gpui::font(".SystemUIFont");
    };
    let fallbacks: Vec<String> = [
        "Noto Sans Mono CJK SC",
        "Noto Sans CJK SC",
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "Noto Sans",
        "DejaVu Sans",
        "Noto Color Emoji",
    ]
    .into_iter()
    .filter(|name| *name != primary && has(name))
    .map(str::to_owned)
    .collect();
    let mut font = gpui::font(primary);
    if !fallbacks.is_empty() {
        font.fallbacks = Some(gpui::FontFallbacks::from_fonts(fallbacks));
    }
    font
}

actions!(
    panel,
    [
        MoveUp,
        MoveDown,
        MovePageUp,
        MovePageDown,
        ActivateSelected,
        DeleteSelected,
        TogglePin,
        ClosePanel,
        QuickSelect1,
        QuickSelect2,
        QuickSelect3,
        QuickSelect4,
        QuickSelect5,
        QuickSelect6,
        QuickSelect7,
        QuickSelect8,
        QuickSelect9,
    ]
);

#[derive(Clone)]
pub struct PanelDeps {
    pub worker_tx: Sender<CoreCommand>,
    pub images: ImageLoader,
    pub ext_online: bool,
    pub extension: ExtensionHandle,
    pub write_ids: Arc<AtomicU64>,
}

pub fn panel_window_options(cx: &mut App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(480.), px(620.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some(APP_ID.to_owned()),
        kind: WindowKind::Normal,
        is_resizable: false,
        focus: true,
        ..Default::default()
    }
}

struct RowMeta {
    preview: String,
    line_count: usize,
    content_type: ContentType,
    compact_size: String,
    hover_preview: bool,
}

struct RowData {
    id: i64,
    kind: ItemKind,
    preview: String,
    line_count: usize,
    content_type: ContentType,
    compact_size: String,
    hover_preview: bool,
    pinned: bool,
    width: u32,
    height: u32,
    created_at_ms: i64,
    format_label: &'static str,
}

fn item_has_hover_preview(item: &ItemView) -> bool {
    match item.kind {
        ItemKind::Image => true,
        ItemKind::Text => text_needs_hover_preview(&item.text),
    }
}

pub struct PanelView {
    state: PanelUiState,
    input: Entity<SearchInput>,
    input_focus: FocusHandle,
    focus_handle: FocusHandle,
    list_state: ListState,
    worker_tx: Sender<CoreCommand>,
    images: ImageLoader,
    extension: ExtensionHandle,
    write_ids: Arc<AtomicU64>,
    font: Font,
    hovered_preview: Option<i64>,
    pending_quick_select: Option<i64>,
    was_active: bool,
    blur_generation: u64,
    clear_arm_generation: u64,
    list_reseed_pending: bool,
    row_meta: RefCell<HashMap<i64, RowMeta>>,
    row_render_count: Rc<Cell<usize>>,
    row_render_nanos: Rc<Cell<u64>>,
    settings_open: bool,
    settings_loading: bool,
    settings_loaded: bool,
    settings_saving: bool,
    settings_auto_paste: bool,
    settings_error: Option<String>,
    settings_request_seq: u64,
    settings_load_request: Option<u64>,
    settings_save_request: Option<u64>,
    settings_default_accelerator: String,
    settings_bindings: Vec<SettingsBinding>,
    settings_new_class_input: Entity<SearchInput>,
    settings_new_accelerator: String,
    settings_capture: Option<SettingsCapture>,
    _activation: Subscription,
    _focus_sub: Subscription,
    _input_sub: Subscription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SettingsBinding {
    wm_class: String,
    accelerator: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsCapture {
    Default,
    Binding(usize),
    New,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ShortcutCapture {
    Captured(String),
    Pending,
    Cancel,
    Message(&'static str),
}

fn parse_settings_bindings(entries: &[String]) -> Vec<SettingsBinding> {
    entries
        .iter()
        .map(|raw| {
            let line = raw.trim();
            match line.split_once('|') {
                Some((wm_class, accelerator)) => SettingsBinding {
                    wm_class: wm_class.trim().to_owned(),
                    accelerator: accelerator.trim().to_owned(),
                },
                None => SettingsBinding {
                    wm_class: line.to_owned(),
                    accelerator: String::new(),
                },
            }
        })
        .filter(|binding| !binding.wm_class.is_empty() || !binding.accelerator.is_empty())
        .collect()
}

fn serialize_settings_bindings(bindings: &[SettingsBinding]) -> Vec<String> {
    bindings
        .iter()
        .map(|binding| format!("{}|{}", binding.wm_class.trim(), binding.accelerator.trim()))
        .collect()
}

/// Render an accelerator such as `<Shift><Control>v` as `Shift+Ctrl+V`.
fn friendly_accelerator(accelerator: &str) -> String {
    let text = accelerator.trim();
    if text.is_empty() {
        return String::new();
    }
    let mut rest = text;
    let mut parts: Vec<String> = Vec::new();
    while rest.starts_with('<') {
        let Some(end) = rest.find('>') else {
            return text.to_owned();
        };
        let name = rest[1..end].to_ascii_lowercase();
        rest = &rest[end + 1..];
        match name.as_str() {
            "control" | "ctrl" | "primary" => parts.push("Ctrl".to_owned()),
            "shift" => parts.push("Shift".to_owned()),
            "alt" | "mod1" => parts.push("Alt".to_owned()),
            "super" | "meta" => parts.push("Super".to_owned()),
            "insert" if rest.is_empty() => {
                parts.push("Insert".to_owned());
                return parts.join("+");
            }
            _ => return text.to_owned(),
        }
    }
    if rest.is_empty() {
        return text.to_owned();
    }
    if rest.eq_ignore_ascii_case("insert") {
        parts.push("Insert".to_owned());
    } else if rest.len() == 1 && rest.as_bytes()[0].is_ascii_alphanumeric() {
        parts.push(rest.to_ascii_uppercase());
    } else {
        return text.to_owned();
    }
    parts.join("+")
}

fn shortcut_from_key(key: &str, modifiers: Modifiers) -> ShortcutCapture {
    let lower = key.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "control" | "ctrl" | "shift" | "alt" | "meta" | "super" | "platform" | "function" | "fn"
    ) {
        return ShortcutCapture::Pending;
    }
    if lower == "escape" {
        return ShortcutCapture::Cancel;
    }
    if !modifiers.modified() {
        return ShortcutCapture::Message("快捷键需包含修饰键（Ctrl/Shift/Alt/Super）");
    }
    let key_token = if lower == "insert" {
        "<Insert>".to_owned()
    } else if lower.len() == 1 && lower.as_bytes()[0].is_ascii_alphanumeric() {
        lower
    } else {
        return ShortcutCapture::Message("仅支持字母、数字或 Insert");
    };
    let mut accelerator = String::new();
    if modifiers.shift {
        accelerator.push_str("<Shift>");
    }
    if modifiers.control {
        accelerator.push_str("<Control>");
    }
    if modifiers.alt {
        accelerator.push_str("<Alt>");
    }
    if modifiers.platform {
        accelerator.push_str("<Super>");
    }
    accelerator.push_str(&key_token);
    ShortcutCapture::Captured(accelerator)
}

impl PanelView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, deps: PanelDeps) -> Self {
        window.set_window_title(WINDOW_TITLE);
        let input = cx.new(|cx| SearchInput::new(cx, "搜索剪贴板…"));
        let input_focus = input.read(cx).handle();
        let settings_new_class_input = cx.new(|cx| SearchInput::new(cx, "应用 WM_CLASS，如 kitty"));
        let focus_handle = cx.focus_handle();
        let mut state = PanelUiState::new(deps.ext_online);
        state.reset_for_open();
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.on_activation_changed(window, cx);
        });
        let focus_sub = cx.on_focus(&input_focus, window, |_this, _window, _cx| {
            tracing::debug!(event = "search_input_focused");
        });
        let input_sub = cx.subscribe(&input, |this, input, _event: &SearchInputChanged, cx| {
            let query = input.read(cx).content().to_owned();
            this.on_query_changed(query, cx);
        });
        let font = resolve_panel_font(&cx.text_system().all_font_names());
        let list_state =
            ListState::new(0, ListAlignment::Top, px(0.)).with_uniform_item_height(px(ROW_HEIGHT));
        let view = Self {
            state,
            input,
            input_focus: input_focus.clone(),
            focus_handle,
            list_state,
            worker_tx: deps.worker_tx,
            images: deps.images,
            extension: deps.extension,
            write_ids: deps.write_ids,
            font,
            hovered_preview: None,
            pending_quick_select: None,
            was_active: false,
            blur_generation: 0,
            clear_arm_generation: 0,
            list_reseed_pending: false,
            row_meta: RefCell::new(HashMap::new()),
            row_render_count: Rc::new(Cell::new(0)),
            row_render_nanos: Rc::new(Cell::new(0)),
            settings_open: false,
            settings_loading: false,
            settings_loaded: false,
            settings_saving: false,
            settings_auto_paste: true,
            settings_error: None,
            settings_request_seq: 0,
            settings_load_request: None,
            settings_save_request: None,
            settings_default_accelerator: String::new(),
            settings_bindings: Vec::new(),
            settings_new_class_input,
            settings_new_accelerator: String::new(),
            settings_capture: None,
            _activation: activation,
            _focus_sub: focus_sub,
            _input_sub: input_sub,
        };
        window.focus(&input_focus, cx);
        view
    }

    pub fn start_initial_load(&mut self, cx: &mut Context<Self>) {
        if self
            .worker_tx
            .send(CoreCommand::LoadList { limit: MAX_ITEMS })
            .is_err()
        {
            let now = Instant::now();
            self.state.operation_failed("load_list", now);
            self.schedule_toast_expiry(cx);
            cx.notify();
        }
    }

    fn row_data_for(&self, item: &ItemView) -> RowData {
        let meta = {
            let mut cache = self.row_meta.borrow_mut();
            cache.entry(item.id).or_insert_with(|| RowMeta {
                preview: text_preview(&item.text),
                line_count: text_line_count(&item.text),
                content_type: if item.kind == ItemKind::Image {
                    ContentType::Image
                } else {
                    classify_text(&item.text)
                },
                compact_size: compact_bytes(item.size),
                hover_preview: item_has_hover_preview(item),
            });
            let meta = cache.get(&item.id);
            RowMeta {
                preview: meta.map(|meta| meta.preview.clone()).unwrap_or_default(),
                line_count: meta.map(|meta| meta.line_count).unwrap_or(1),
                content_type: meta
                    .map(|meta| meta.content_type)
                    .unwrap_or(ContentType::Text),
                compact_size: meta
                    .map(|meta| meta.compact_size.clone())
                    .unwrap_or_default(),
                hover_preview: meta.is_some_and(|meta| meta.hover_preview),
            }
        };
        RowData {
            id: item.id,
            kind: item.kind,
            preview: meta.preview,
            line_count: meta.line_count,
            content_type: meta.content_type,
            compact_size: meta.compact_size,
            hover_preview: meta.hover_preview,
            pinned: item.pinned,
            width: item.width,
            height: item.height,
            created_at_ms: item.created_at_ms,
            format_label: image_format_label(&item.image_path),
        }
    }

    fn on_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        let started = Instant::now();
        self.pending_quick_select = None;
        self.state.set_query(query);
        self.hovered_preview = None;
        self.reset_list();
        tracing::debug!(
            event = "ui_filter",
            items = self.state.items.len(),
            matched = self.state.filtered_len(),
            duration_us = started.elapsed().as_micros()
        );
        cx.notify();
    }

    fn on_activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        tracing::debug!(event = "panel_activation", active);
        if active {
            self.was_active = true;
            self.blur_generation = self.blur_generation.wrapping_add(1);
            cx.notify();
        } else if self.was_active {
            self.blur_generation = self.blur_generation.wrapping_add(1);
            let generation = self.blur_generation;
            let timer = cx.background_executor().timer(BLUR_CLOSE_DELAY);
            cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |view, window, _cx| {
                    if view.blur_generation == generation && !window.is_window_active() {
                        window.remove_window();
                    }
                });
            })
            .detach();
        }
    }

    fn reset_list(&mut self) {
        let len = self.state.filtered_len();
        self.list_state
            .reset_with_uniform_height(len, px(ROW_HEIGHT));
        self.list_reseed_pending = true;
        self.scroll_selected_into_view();
    }

    /// GPUI invalidates cached item size hints when the list width first
    /// becomes known. Re-apply the uniform row-height hints after that first
    /// layout while preserving the logical scroll position, so wheel scrolling
    /// and off-screen rows use the real total height.
    fn apply_pending_list_reseed(&mut self) {
        if !self.list_reseed_pending {
            return;
        }
        if self.list_state.viewport_bounds().size.height.as_f32() <= 0.0 {
            return;
        }
        let len = self.state.filtered_len();
        let current = self.list_state.logical_scroll_top();
        let current_top = current.item_ix as f32 * ROW_HEIGHT + current.offset_in_item.as_f32();
        self.list_state
            .reset_with_uniform_height(len, px(ROW_HEIGHT));
        if len > 0 {
            let item_ix = ((current_top / ROW_HEIGHT).floor() as usize).min(len - 1);
            let offset = (current_top - item_ix as f32 * ROW_HEIGHT).max(0.0);
            self.list_state.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(offset),
            });
            self.scroll_selected_into_view();
        }
        self.list_reseed_pending = false;
    }

    fn scroll_selected_into_view(&self) {
        let len = self.state.filtered_len();
        if len == 0 {
            return;
        }
        let selected = self.state.filter.selected.min(len - 1);
        let viewport_height = self.list_state.viewport_bounds().size.height.as_f32();
        if viewport_height <= 0.0 {
            return;
        }
        // GPUI drops uniform size hints when the list width first becomes known,
        // so unmeasured off-screen rows report zero height and
        // `scroll_to_reveal_item` cannot reach them. Every panel row is exactly
        // `ROW_HEIGHT` tall, so compute the scroll anchor from the index instead.
        let current = self.list_state.logical_scroll_top();
        let current_top = current.item_ix as f32 * ROW_HEIGHT + current.offset_in_item.as_f32();
        let selected_top = selected as f32 * ROW_HEIGHT;
        let selected_bottom = selected_top + ROW_HEIGHT;
        let desired_top = if selected_top < current_top {
            selected_top
        } else if selected_bottom > current_top + viewport_height {
            (selected_bottom - viewport_height).max(0.0)
        } else {
            current_top
        };
        if (desired_top - current_top).abs() <= 0.01 {
            return;
        }
        let item_ix = ((desired_top / ROW_HEIGHT).floor() as usize).min(len - 1);
        let offset = (desired_top - item_ix as f32 * ROW_HEIGHT).max(0.0);
        self.list_state.scroll_to(gpui::ListOffset {
            item_ix,
            offset_in_item: px(offset),
        });
    }

    fn schedule_toast_expiry(&mut self, cx: &mut Context<Self>) {
        if self.state.toast.is_none() {
            return;
        }
        let seq = self.state.toast_seq();
        let timer = cx.background_executor().timer(TOAST_DURATION);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |view, cx| {
                if view.state.expire_toast(seq, Instant::now()) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn schedule_confirm_clear_expiry(&mut self, deadline: Instant, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(CLEAR_CONFIRM_WINDOW);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |view, cx| {
                if view.state.expire_confirm_clear(Instant::now(), deadline) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn on_items_loaded(&mut self, items: Vec<ItemView>, cx: &mut Context<Self>) {
        let started = Instant::now();
        let now = Instant::now();
        let live_ids: HashSet<i64> = items.iter().map(|item| item.id).collect();
        self.row_meta
            .borrow_mut()
            .retain(|id, _| live_ids.contains(id));
        self.state.set_items(items, now);
        if let Some(id) = self.hovered_preview
            && !self
                .state
                .item_by_id(id)
                .is_some_and(item_has_hover_preview)
        {
            self.hovered_preview = None;
        }
        self.reset_list();
        if self.state.toast.is_some() {
            self.schedule_toast_expiry(cx);
        }
        tracing::debug!(
            event = "ui_list_loaded",
            items = self.state.items.len(),
            matched = self.state.filtered_len(),
            duration_us = started.elapsed().as_micros()
        );
        cx.notify();
    }

    pub fn on_operation_failed(&mut self, op: &str, cx: &mut Context<Self>) {
        self.state.operation_failed(op, Instant::now());
        self.schedule_toast_expiry(cx);
        cx.notify();
    }

    pub fn on_ext_status(&mut self, online: bool, cx: &mut Context<Self>) {
        self.state.set_ext_online(online);
        if self.settings_open {
            if online && !self.settings_loaded && !self.settings_loading && !self.settings_saving {
                self.request_settings_load(cx);
            } else if !online {
                self.settings_request_seq = self.settings_request_seq.wrapping_add(1);
                self.settings_load_request = None;
                self.settings_save_request = None;
                self.settings_loading = false;
                self.settings_loaded = false;
                self.settings_saving = false;
                self.settings_error = None;
                self.settings_capture = None;
            }
        }
        cx.notify();
    }

    fn request_settings_load(&mut self, cx: &mut Context<Self>) {
        self.settings_request_seq = self.settings_request_seq.wrapping_add(1);
        let request_id = self.settings_request_seq;
        self.settings_load_request = None;
        self.settings_save_request = None;
        self.settings_loaded = false;
        self.settings_error = None;
        if !self.state.ext_online {
            self.settings_loading = false;
            cx.notify();
            return;
        }
        self.settings_loading = true;
        if self.extension.load_auto_paste_config(request_id) {
            self.settings_load_request = Some(request_id);
        } else {
            self.settings_loading = false;
            self.settings_error = Some(ConfigError::ReadFailed.reason().to_owned());
        }
        cx.notify();
    }

    fn on_open_settings_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open {
            return;
        }
        self.pending_quick_select = None;
        self.settings_open = true;
        self.settings_saving = false;
        self.settings_capture = None;
        self.settings_new_accelerator.clear();
        self.settings_default_accelerator.clear();
        self.settings_bindings.clear();
        self.settings_new_class_input
            .update(cx, |input, cx| input.set_text("", cx));
        window.focus(&self.focus_handle, cx);
        self.request_settings_load(cx);
    }

    fn on_retry_settings_click(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_open || self.settings_loading || self.settings_saving {
            return;
        }
        self.request_settings_load(cx);
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_open {
            return;
        }
        self.settings_open = false;
        self.settings_request_seq = self.settings_request_seq.wrapping_add(1);
        self.settings_load_request = None;
        self.settings_save_request = None;
        self.settings_loading = false;
        self.settings_loaded = false;
        self.settings_saving = false;
        self.settings_error = None;
        self.settings_capture = None;
        self.settings_new_accelerator.clear();
        window.focus(&self.input_focus, cx);
        cx.notify();
    }

    fn on_settings_cancel_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_settings(window, cx);
    }

    fn on_settings_toggle_click(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_loaded || self.settings_saving || !self.state.ext_online {
            return;
        }
        self.settings_auto_paste = !self.settings_auto_paste;
        cx.notify();
    }

    fn begin_settings_capture(
        &mut self,
        target: SettingsCapture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_loaded || self.settings_saving || !self.state.ext_online {
            return;
        }
        self.settings_capture = Some(target);
        self.settings_error = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn on_default_shortcut_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_settings_capture(SettingsCapture::Default, window, cx);
    }

    fn on_new_shortcut_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_settings_capture(SettingsCapture::New, window, cx);
    }

    fn begin_binding_capture(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.settings_bindings.len() {
            return;
        }
        self.begin_settings_capture(SettingsCapture::Binding(index), window, cx);
    }

    fn on_shortcut_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.settings_capture else {
            return;
        };
        if !self.focus_handle.is_focused(window) {
            // Focus moved into another field (e.g. the WM_CLASS input):
            // leave capture mode and let the event edit that field.
            self.settings_capture = None;
            cx.notify();
            return;
        }
        cx.stop_propagation();
        match shortcut_from_key(&event.keystroke.key, event.keystroke.modifiers) {
            ShortcutCapture::Pending => {}
            ShortcutCapture::Cancel => {
                self.settings_capture = None;
                self.settings_error = None;
                cx.notify();
            }
            ShortcutCapture::Captured(accelerator) => {
                match target {
                    SettingsCapture::Default => {
                        self.settings_default_accelerator = accelerator;
                    }
                    SettingsCapture::Binding(index) => {
                        if let Some(binding) = self.settings_bindings.get_mut(index) {
                            binding.accelerator = accelerator;
                        }
                    }
                    SettingsCapture::New => {
                        self.settings_new_accelerator = accelerator;
                    }
                }
                self.settings_capture = None;
                self.settings_error = None;
                cx.notify();
            }
            ShortcutCapture::Message(message) => {
                self.settings_error = Some(message.to_owned());
                cx.notify();
            }
        }
    }

    fn remove_settings_binding(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.settings_bindings.len() {
            return;
        }
        self.settings_bindings.remove(index);
        self.settings_capture = None;
        self.settings_error = None;
        cx.notify();
    }

    fn on_add_binding_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_open || !self.settings_loaded || self.settings_saving {
            return;
        }
        let wm_class = self
            .settings_new_class_input
            .read(cx)
            .content()
            .trim()
            .to_owned();
        if wm_class.is_empty() {
            self.settings_error = Some("请输入应用 WM_CLASS".to_owned());
            cx.notify();
            return;
        }
        if wm_class.len() > 128
            || wm_class.chars().any(|ch| {
                let code = ch as u32;
                code < 0x20 || code == 0x7f || ch == ';' || ch == '|'
            })
        {
            self.settings_error = Some("WM_CLASS 格式无效".to_owned());
            cx.notify();
            return;
        }
        if self.settings_new_accelerator.is_empty() {
            self.settings_error = Some("请先录制快捷键".to_owned());
            cx.notify();
            return;
        }
        if self
            .settings_bindings
            .iter()
            .any(|binding| binding.wm_class.eq_ignore_ascii_case(&wm_class))
        {
            self.settings_error = Some("该应用已存在".to_owned());
            cx.notify();
            return;
        }
        self.settings_bindings.push(SettingsBinding {
            wm_class,
            accelerator: std::mem::take(&mut self.settings_new_accelerator),
        });
        self.settings_new_class_input
            .update(cx, |input, cx| input.set_text("", cx));
        self.settings_capture = None;
        self.settings_error = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn on_settings_save_click(
        &mut self,
        _: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_open
            || !self.settings_loaded
            || self.settings_saving
            || !self.state.ext_online
        {
            return;
        }
        if self.settings_capture.is_some() {
            self.settings_error = Some("请先完成或取消快捷键录制".to_owned());
            cx.notify();
            return;
        }
        let config = AutoPasteConfig {
            auto_paste: self.settings_auto_paste,
            default_paste_keybinding: self.settings_default_accelerator.trim().to_owned(),
            paste_keybindings: serialize_settings_bindings(&self.settings_bindings),
        };
        self.settings_saving = true;
        self.settings_error = None;
        self.settings_request_seq = self.settings_request_seq.wrapping_add(1);
        let request_id = self.settings_request_seq;
        self.settings_save_request = None;
        if self.extension.save_auto_paste_config(request_id, config) {
            self.settings_save_request = Some(request_id);
        } else {
            self.settings_saving = false;
            self.settings_error = Some(ConfigError::WriteFailed.reason().to_owned());
        }
        cx.notify();
    }

    pub fn on_config_loaded(
        &mut self,
        request_id: u64,
        result: Result<AutoPasteConfig, ConfigError>,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_open
            || !self.settings_loading
            || self.settings_load_request != Some(request_id)
        {
            return;
        }
        self.settings_load_request = None;
        self.settings_loading = false;
        match result {
            Ok(config) => {
                self.settings_auto_paste = config.auto_paste;
                self.settings_default_accelerator =
                    config.default_paste_keybinding.trim().to_owned();
                self.settings_bindings = parse_settings_bindings(&config.paste_keybindings);
                self.settings_new_accelerator.clear();
                self.settings_new_class_input
                    .update(cx, |input, cx| input.set_text("", cx));
                self.settings_capture = None;
                self.settings_loaded = true;
                self.settings_error = None;
            }
            Err(error) => {
                self.settings_loaded = false;
                self.settings_capture = None;
                self.settings_error = Some(error.reason().to_owned());
            }
        }
        cx.notify();
    }

    pub fn on_config_saved(
        &mut self,
        request_id: u64,
        result: Result<(), ConfigError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_open
            || !self.settings_saving
            || self.settings_save_request != Some(request_id)
        {
            return;
        }
        self.settings_save_request = None;
        self.settings_saving = false;
        match result {
            Ok(()) => {
                self.settings_open = false;
                self.settings_request_seq = self.settings_request_seq.wrapping_add(1);
                self.settings_loaded = false;
                self.settings_error = None;
                self.settings_capture = None;
                self.settings_new_accelerator.clear();
                self.state
                    .set_toast(ToastKind::Success, "配置已保存", Instant::now());
                self.schedule_toast_expiry(cx);
                window.focus(&self.input_focus, cx);
            }
            Err(error) => {
                self.settings_error = Some(error.reason().to_owned());
            }
        }
        cx.notify();
    }

    pub fn prepare_write_dispatch(
        &mut self,
        id: i64,
        write_id: u64,
        content: crate::content::Content,
    ) -> Option<(crate::content::Content, u64)> {
        if self.state.write_matches(id, write_id) {
            Some((content, write_id))
        } else {
            let _ = self.worker_tx.send(CoreCommand::CancelWrite { write_id });
            None
        }
    }

    pub fn on_write_dispatch_failed(&mut self, write_id: u64, cx: &mut Context<Self>) {
        let _ = self.worker_tx.send(CoreCommand::CancelWrite { write_id });
        if self.state.write_failed(
            write_id,
            WriteFailure::ExtensionOffline.reason(),
            Instant::now(),
        ) {
            self.schedule_toast_expiry(cx);
            cx.notify();
        }
    }

    pub fn on_write_result(
        &mut self,
        write_id: u64,
        result: Result<(), WriteFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        match result {
            Ok(()) => {
                if self.state.write_succeeded(write_id, now) {
                    cx.notify();
                    let timer = cx.background_executor().timer(Duration::from_millis(160));
                    cx.spawn_in(window, async move |this, cx| {
                        timer.await;
                        let _ = this.update_in(cx, |_view, window, _cx| {
                            window.remove_window();
                        });
                    })
                    .detach();
                }
            }
            Err(failure) => {
                if self.state.write_failed(write_id, failure.reason(), now) {
                    self.schedule_toast_expiry(cx);
                    cx.notify();
                }
            }
        }
    }

    fn allocate_write_id(&mut self) -> u64 {
        next_write_id(&self.write_ids)
    }

    fn start_write_back(&mut self, item_id: i64, cx: &mut Context<Self>) {
        self.pending_quick_select = None;
        if self.state.write_in_flight.is_some() || self.state.item_by_id(item_id).is_none() {
            return;
        }
        let write_id = self.allocate_write_id();
        if !self.state.begin_write(item_id, write_id) {
            return;
        }
        if self
            .worker_tx
            .send(CoreCommand::GetContent {
                id: item_id,
                write_id,
            })
            .is_err()
        {
            if self
                .state
                .write_failed(write_id, "服务不可用", Instant::now())
            {
                self.schedule_toast_expiry(cx);
                cx.notify();
            }
            return;
        }
        let timer = cx.background_executor().timer(WRITE_TIMEOUT);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |view, cx| view.on_write_timeout(write_id, cx));
        })
        .detach();
        cx.notify();
    }

    fn on_write_timeout(&mut self, write_id: u64, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.state.write_failed(write_id, "超时", now) {
            // Let the extension worker decide whether the guard can be removed:
            // an in-flight D-Bus call may still complete the clipboard write.
            self.extension.cancel(write_id);
            self.schedule_toast_expiry(cx);
            cx.notify();
        }
    }

    pub fn on_content_write_failed(&mut self, write_id: u64, cx: &mut Context<Self>) {
        if self
            .state
            .write_failed(write_id, WriteFailure::Unavailable.reason(), Instant::now())
        {
            self.schedule_toast_expiry(cx);
            cx.notify();
        }
    }

    fn activate_row(&mut self, filtered_index: usize, item_id: i64, cx: &mut Context<Self>) {
        if filtered_index < self.state.filtered_len() {
            self.state.filter.selected = filtered_index;
            self.scroll_selected_into_view();
        }
        self.start_write_back(item_id, cx);
        cx.notify();
    }

    fn handle_row_click(
        &mut self,
        filtered_index: usize,
        item_id: i64,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open {
            return;
        }
        if modifiers.shift {
            if self.state.shift_click_multi(filtered_index) {
                cx.notify();
            }
            return;
        }
        if modifiers.control {
            if self.state.ctrl_click_multi(item_id, filtered_index) {
                cx.notify();
            }
            return;
        }
        self.state.clear_multi_selection();
        self.activate_row(filtered_index, item_id, cx);
    }

    /// Activate or multi-select an item by id using its current filtered
    /// position. Used when the hover preview overlay covers an image row.
    fn handle_item_click_by_id(
        &mut self,
        item_id: i64,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if let Some(filtered_index) = self.state.filtered_index_of_id(item_id) {
            self.handle_row_click(filtered_index, item_id, modifiers, cx);
        }
    }

    fn toggle_pin_at(&mut self, target_id: i64, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        let Some((id, pinned)) = self.state.toggle_pin_target(target_id) else {
            return;
        };
        if self
            .worker_tx
            .send(CoreCommand::Pin { id, pinned })
            .is_err()
        {
            let now = Instant::now();
            self.state.abort_pending(now, "置顶失败");
            self.schedule_toast_expiry(cx);
        }
        cx.notify();
    }

    fn delete_item_at(&mut self, target_id: i64, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        let Some(id) = self.state.delete_item(target_id) else {
            return;
        };
        if self.worker_tx.send(CoreCommand::Delete { id }).is_err() {
            let now = Instant::now();
            self.state.abort_pending(now, "删除失败");
            self.schedule_toast_expiry(cx);
        }
        cx.notify();
    }

    fn delete_multi_selected(&mut self, cx: &mut Context<Self>) {
        let Some(ids) = self.state.begin_delete_multi() else {
            return;
        };
        if self
            .worker_tx
            .send(CoreCommand::DeleteMany { ids })
            .is_err()
        {
            let now = Instant::now();
            self.state.abort_pending(now, "删除失败");
            self.schedule_toast_expiry(cx);
        }
        cx.notify();
    }

    fn set_hovered_preview(&mut self, item_id: i64, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.hovered_preview == Some(item_id) {
                self.hovered_preview = None;
                self.images.cancel_preview(item_id);
                cx.notify();
            }
            return;
        }
        let Some((kind, image_path)) = self.state.item_by_id(item_id).and_then(|item| {
            item_has_hover_preview(item).then(|| (item.kind, item.image_path.clone()))
        }) else {
            return;
        };
        if kind == ItemKind::Image {
            let _ = self.images.preview_or_request(item_id, &image_path);
        }
        if self.hovered_preview != Some(item_id) {
            self.hovered_preview = Some(item_id);
            cx.notify();
        }
    }

    fn set_kind_and_focus(
        &mut self,
        kind: KindFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = Instant::now();
        self.pending_quick_select = None;
        self.state.set_kind(kind);
        self.hovered_preview = None;
        self.reset_list();
        window.focus(&self.input_focus, cx);
        tracing::debug!(
            event = "ui_filter",
            kind = ?kind,
            items = self.state.items.len(),
            matched = self.state.filtered_len(),
            duration_us = started.elapsed().as_micros()
        );
        cx.notify();
    }

    fn close_panel(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        self.pending_quick_select = None;
        window.remove_window();
    }

    fn on_close_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.close_panel(window, cx);
    }

    fn on_filter_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
        kind: KindFilter,
    ) {
        if self.settings_open {
            return;
        }
        self.set_kind_and_focus(kind, window, cx);
    }

    fn on_clear_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.state.has_pending_reload() {
            return;
        }
        let now = Instant::now();
        match self.state.click_clear(now) {
            ClearClickOutcome::Armed { deadline } => {
                self.clear_arm_generation = self.clear_arm_generation.wrapping_add(1);
                self.schedule_confirm_clear_expiry(deadline, cx);
                window.focus(&self.input_focus, cx);
                cx.notify();
            }
            ClearClickOutcome::Confirm => {
                window.focus(&self.input_focus, cx);
                let kind = self.state.filter.kind.item_kind();
                if self
                    .worker_tx
                    .send(CoreCommand::ClearUnpinned { kind })
                    .is_err()
                {
                    self.state.abort_pending(now, "清空失败");
                    self.schedule_toast_expiry(cx);
                }
                cx.notify();
            }
        }
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.move_up();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.move_down();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn move_home(&mut self, _: &input::Home, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.home();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn move_end(&mut self, _: &input::End, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.end();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn page_up(&mut self, _: &MovePageUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.page_up();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn page_down(&mut self, _: &MovePageDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.state.page_down();
        self.scroll_selected_into_view();
        cx.notify();
    }

    fn activate_selected(
        &mut self,
        _: &ActivateSelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open {
            return;
        }
        if let Some(id) = self.state.selected_id() {
            self.start_write_back(id, cx);
        }
    }

    fn delete_selected(
        &mut self,
        _: &DeleteSelected,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open {
            return;
        }
        if self.state.multi_count() > 0 {
            self.delete_multi_selected(cx);
        } else if let Some(id) = self.state.selected_id() {
            self.delete_item_at(id, cx);
        }
    }

    fn toggle_pin_selected(&mut self, _: &TogglePin, _window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        if let Some(id) = self.state.selected_id() {
            self.toggle_pin_at(id, cx);
        }
    }

    fn close_action(&mut self, _: &ClosePanel, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_quick_select = None;
        if self.settings_capture.is_some() {
            self.settings_capture = None;
            self.settings_error = None;
            cx.notify();
            return;
        }
        if self.settings_open {
            self.close_settings(window, cx);
            return;
        }
        if self.state.clear_multi_selection() {
            cx.notify();
        } else {
            self.close_panel(window, cx);
        }
    }

    fn quick_select(&mut self, digit: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        if let Some(id) = self.state.quick_select(digit) {
            if window.modifiers().modified() {
                // Wait until the physical modifier (usually Alt for quick
                // select) is released before writing back, so auto-paste
                // cannot inject Ctrl+V while Alt is still held.
                self.pending_quick_select = Some(id);
            } else {
                self.pending_quick_select = None;
                self.start_write_back(id, cx);
            }
            cx.notify();
        }
    }

    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.modifiers.modified() {
            return;
        }
        if let Some(id) = self.pending_quick_select.take() {
            self.start_write_back(id, cx);
            cx.notify();
        }
    }

    fn quick_select_1(&mut self, _: &QuickSelect1, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(1, window, cx);
    }
    fn quick_select_2(&mut self, _: &QuickSelect2, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(2, window, cx);
    }
    fn quick_select_3(&mut self, _: &QuickSelect3, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(3, window, cx);
    }
    fn quick_select_4(&mut self, _: &QuickSelect4, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(4, window, cx);
    }
    fn quick_select_5(&mut self, _: &QuickSelect5, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(5, window, cx);
    }
    fn quick_select_6(&mut self, _: &QuickSelect6, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(6, window, cx);
    }
    fn quick_select_7(&mut self, _: &QuickSelect7, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(7, window, cx);
    }
    fn quick_select_8(&mut self, _: &QuickSelect8, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(8, window, cx);
    }
    fn quick_select_9(&mut self, _: &QuickSelect9, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_select(9, window, cx);
    }
}

impl Drop for PanelView {
    fn drop(&mut self) {
        if let Some(write) = self.state.write_in_flight.take() {
            // The extension worker cancels the WriteGuard if the task was not
            // dispatched or failed; a successful in-flight write keeps it armed.
            self.extension.cancel(write.write_id);
        }
    }
}

impl Focusable for PanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn stop_and_update(
    weak: &WeakEntity<PanelView>,
    cx: &mut App,
    update: impl FnOnce(&mut PanelView, &mut Context<PanelView>),
) {
    cx.stop_propagation();
    if let Some(entity) = weak.upgrade() {
        entity.update(cx, |view, cx| update(view, cx));
    }
}

#[derive(Clone, Copy)]
struct RowSelection {
    selected: bool,
    multi: bool,
}

fn render_row(
    weak: WeakEntity<PanelView>,
    filtered_index: usize,
    item: RowData,
    selection: RowSelection,
    thumbnail: Option<ImageEntry>,
    now_ms: i64,
    query: &str,
) -> AnyElement {
    let RowSelection {
        selected,
        multi: multi_selected,
    } = selection;
    let is_image = item.kind == ItemKind::Image;
    let item_id = item.id;
    let group_name = SharedString::from(format!("row-group-{item_id}"));
    let primary_color = if selected {
        rgb(C_ACCENT_FG)
    } else {
        rgb(C_FG)
    };
    let secondary_color = if selected {
        rgb(C_ACCENT_FG)
    } else {
        rgb(C_DIM)
    };
    let tag_color = if selected {
        rgb(C_ACCENT_FG)
    } else {
        type_color(item.content_type)
    };

    let quick_number = if multi_selected {
        "●".to_owned()
    } else if filtered_index < 9 {
        (filtered_index + 1).to_string()
    } else {
        String::new()
    };
    let number_color = if multi_selected && !selected {
        rgb(C_ACCENT)
    } else {
        secondary_color
    };
    let number = div()
        .w(px(22.))
        .flex_none()
        .text_size(px(if multi_selected { 9. } else { 11. }))
        .text_color(number_color)
        .text_center()
        .child(quick_number);
    let tag = div()
        .w(px(46.))
        .flex_none()
        .text_size(px(10.5))
        .font_weight(FontWeight::BOLD)
        .text_color(tag_color)
        .child(item.content_type.tag());

    let preview: AnyElement = if is_image {
        let thumb_element: AnyElement = match thumbnail {
            Some(ImageEntry::Loaded(image)) => img(image)
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            Some(ImageEntry::Loading) | None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(9.))
                .text_color(secondary_color)
                .child("…")
                .into_any_element(),
            Some(ImageEntry::Failed) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(9.))
                .text_color(if selected {
                    rgb(C_ACCENT_FG)
                } else {
                    rgb(C_DANGER)
                })
                .child("!")
                .into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w(px(0.))
            .child(
                div()
                    .w(px(20.))
                    .h(px(20.))
                    .flex_none()
                    .rounded(px(3.))
                    .overflow_hidden()
                    .bg(rgb(0x0a0b0e))
                    .child(thumb_element),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(secondary_color)
                    .whitespace_nowrap()
                    .child(format!("{} {}", item.format_label, item.compact_size)),
            )
            .into_any_element()
    } else if query.is_empty() {
        div()
            .min_w(px(0.))
            .truncate()
            .child(item.preview.clone())
            .into_any_element()
    } else {
        let highlights = highlight_ranges(&item.preview, query)
            .into_iter()
            .map(|range| {
                (
                    range,
                    HighlightStyle {
                        background_color: Some(rgba(0xffb86c4d).into()),
                        ..Default::default()
                    },
                )
            });
        div()
            .min_w(px(0.))
            .truncate()
            .child(StyledText::new(item.preview.clone()).with_highlights(highlights))
            .into_any_element()
    };

    let metadata = if is_image {
        format!(
            "{}x{}·{}",
            item.width,
            item.height,
            compact_time(item.created_at_ms, now_ms)
        )
    } else {
        format!(
            "{}L·{}·{}",
            item.line_count,
            item.compact_size,
            compact_time(item.created_at_ms, now_ms)
        )
    };
    let meta = div()
        .w(px(96.))
        .flex_none()
        .text_size(px(11.))
        .text_color(secondary_color)
        .truncate()
        .child(metadata);

    let pin_color = if selected {
        rgb(C_ACCENT_FG)
    } else if item.pinned {
        rgb(C_PIN)
    } else {
        rgb(C_DIM)
    };
    let pin_opacity = if selected || item.pinned { 1.0 } else { 0.0 };
    let weak_pin = weak.clone();
    let pin_button = div()
        .id(("pin", item_id as u64))
        .debug_selector(move || format!("pin-{item_id}"))
        .flex()
        .items_center()
        .justify_center()
        .w(px(20.))
        .h(px(20.))
        .rounded(px(4.))
        .cursor(CursorStyle::PointingHand)
        .opacity(pin_opacity)
        .group_hover(group_name.clone(), |style| style.opacity(1.0))
        .hover(|style| style.bg(rgba(0xffffff24)))
        .on_click(move |_event, _window, cx| {
            stop_and_update(&weak_pin, cx, |view, cx| view.toggle_pin_at(item_id, cx));
        })
        .child(
            svg()
                .data(if item.pinned {
                    STAR_FILLED_SVG
                } else {
                    STAR_OUTLINE_SVG
                })
                .w(px(12.))
                .h(px(12.))
                .text_color(pin_color),
        );

    let delete_color = if selected {
        rgb(C_ACCENT_FG)
    } else {
        rgb(C_DIM)
    };
    let delete_opacity = if selected { 1.0 } else { 0.0 };
    let weak_delete = weak.clone();
    let delete_button = div()
        .id(("delete", item_id as u64))
        .debug_selector(move || format!("delete-{item_id}"))
        .flex()
        .items_center()
        .justify_center()
        .w(px(20.))
        .h(px(20.))
        .rounded(px(4.))
        .cursor(CursorStyle::PointingHand)
        .opacity(delete_opacity)
        .group_hover(group_name.clone(), |style| style.opacity(1.0))
        .hover(|style| style.bg(rgba(0xffffff24)))
        .on_click(move |_event, _window, cx| {
            stop_and_update(&weak_delete, cx, |view, cx| {
                view.delete_item_at(item_id, cx)
            });
        })
        .child(
            svg()
                .data(CLOSE_SVG)
                .w(px(12.))
                .h(px(12.))
                .text_color(delete_color),
        );
    let actions = div()
        .w(px(44.))
        .flex_none()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(2.))
        .child(pin_button)
        .child(delete_button);

    let mut row = div()
        .id(("row", item_id as u64))
        .debug_selector(move || format!("row-{item_id}"))
        .group(group_name)
        .h(px(ROW_HEIGHT))
        .w_full()
        .pl(px(6.))
        .pr(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .border_b_1()
        .border_color(rgb(C_HAIR))
        .text_size(px(12.))
        .text_color(primary_color)
        .cursor(CursorStyle::PointingHand)
        .bg(if selected {
            rgb(C_ACCENT)
        } else if multi_selected {
            rgba(0xffb86c4d)
        } else {
            rgba(0x00000000)
        })
        .when(!selected && !multi_selected, |this| {
            this.hover(|style| style.bg(rgba(0xffffff0a)))
        })
        .child(number)
        .child(tag)
        .child(
            div()
                .min_w(px(0.))
                .flex_1()
                .flex()
                .items_center()
                .gap(px(8.))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(preview),
        )
        .child(meta)
        .child(actions);

    if item.hover_preview {
        let weak_hover = weak.clone();
        row = row.on_hover(move |hovered, _window, cx| {
            if let Some(entity) = weak_hover.upgrade() {
                entity.update(cx, |view, cx| {
                    view.set_hovered_preview(item_id, *hovered, cx)
                });
            }
        });
    }

    let weak_click = weak;
    row.on_click(move |event, _window, cx| {
        if let Some(entity) = weak_click.upgrade() {
            let modifiers = event.modifiers();
            entity.update(cx, |view, cx| {
                view.handle_row_click(filtered_index, item_id, modifiers, cx);
            });
        }
    })
    .into_any_element()
}

fn empty_history_state() -> AnyElement {
    div()
        .debug_selector(|| "empty-history".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(rgb(C_DIM))
        .child(
            div()
                .flex()
                .items_center()
                .child(div().text_color(rgb(C_FAINT)).child("-- "))
                .child("暂无历史记录")
                .child(div().text_color(rgb(C_FAINT)).child(" --")),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(C_FAINT))
                .child("去任意应用复制点内容试试"),
        )
        .into_any_element()
}

fn no_match_state() -> AnyElement {
    div()
        .debug_selector(|| "no-match".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(rgb(C_DIM))
        .child(
            div()
                .flex()
                .items_center()
                .child(div().text_color(rgb(C_FAINT)).child("-- "))
                .child("无匹配结果")
                .child(div().text_color(rgb(C_FAINT)).child(" --")),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(rgb(C_FAINT))
                .child("换个关键词，或切回“全部”"),
        )
        .into_any_element()
}

const PREVIEW_MAX_CARD_WIDTH: f32 = 420.;
const PREVIEW_MIN_CARD_WIDTH: f32 = 220.;
const PREVIEW_MAX_IMAGE_HEIGHT: f32 = 340.;
const PREVIEW_MIN_IMAGE_HEIGHT: f32 = 88.;
/// Horizontal padding (8px * 2) plus 1px borders on both sides.
const PREVIEW_CARD_CHROME_WIDTH: f32 = 18.;
/// Vertical padding (8px * 2), 14px header/caption rows, two 6px gaps, 1px borders.
const PREVIEW_CARD_CHROME_HEIGHT: f32 = 58.;
/// Outer accent ring: 3px padding * 2 plus 1px borders on both sides.
const PREVIEW_RING_EXTENT: f32 = 8.;
const PREVIEW_MARGIN: f32 = 10.;
const PREVIEW_ROW_GAP: f32 = 4.;
const TEXT_PREVIEW_CARD_WIDTH: f32 = 420.;
const TEXT_PREVIEW_LINE_HEIGHT: f32 = 18.;
/// 18 lines of 12px text with 18px line height.
const TEXT_PREVIEW_MAX_BODY_HEIGHT: f32 = TEXT_PREVIEW_LINE_HEIGHT * 18.;
/// Approximate content width of the text card (`420 - 16px padding - 2px border`)
/// divided by a 12px monospace glyph advance; conservative so wrapping is not
/// underestimated.
const TEXT_PREVIEW_WRAP_COLUMNS: usize = 54;

#[derive(Debug, Clone, Copy, PartialEq)]
struct TextPreviewLayout {
    card_width: f32,
    body_height: f32,
    at_top: bool,
    clipped: bool,
}

impl TextPreviewLayout {
    fn for_content(
        wrapped_lines: usize,
        excerpt_truncated: bool,
        space_above: f32,
        space_below: f32,
    ) -> Self {
        let at_top = space_above >= space_below;
        let side_space = space_above.max(space_below).max(0.0);
        let available_body_height = (side_space
            - PREVIEW_MARGIN
            - PREVIEW_ROW_GAP
            - PREVIEW_CARD_CHROME_HEIGHT
            - PREVIEW_RING_EXTENT)
            .clamp(1.0, TEXT_PREVIEW_MAX_BODY_HEIGHT);
        let max_lines = (available_body_height / TEXT_PREVIEW_LINE_HEIGHT).floor() as usize;
        let shown_lines = wrapped_lines
            .max(1)
            .min(if max_lines == 0 { 1 } else { max_lines });
        let body_height = (shown_lines as f32 * TEXT_PREVIEW_LINE_HEIGHT)
            .min(available_body_height)
            .round()
            .max(1.0);
        let visible_lines = if body_height < TEXT_PREVIEW_LINE_HEIGHT {
            1
        } else {
            (body_height / TEXT_PREVIEW_LINE_HEIGHT).floor() as usize
        };
        Self {
            card_width: TEXT_PREVIEW_CARD_WIDTH,
            body_height,
            at_top,
            clipped: excerpt_truncated || wrapped_lines > visible_lines,
        }
    }
}

fn text_preview_overlay(
    weak: WeakEntity<PanelView>,
    item: &ItemView,
    excerpt: &TextHoverExcerpt,
    layout: TextPreviewLayout,
    line_count: usize,
    compact_size: &str,
    content_type: ContentType,
) -> AnyElement {
    let item_id = item.id;
    let panel = div()
        .w(px(layout.card_width))
        .p(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .bg(rgb(C_BG))
        .border_1()
        .border_color(rgb(0x3b4557))
        .child(
            div()
                .h(px(14.))
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(rgb(C_ACCENT))
                .whitespace_nowrap()
                .child(format!("── txt ── {}L · {}", line_count, compact_size)),
        )
        .child(
            div()
                .w_full()
                .h(px(layout.body_height))
                .flex_none()
                .overflow_hidden()
                .text_size(px(12.))
                .line_height(px(TEXT_PREVIEW_LINE_HEIGHT))
                .text_color(rgb(C_FG))
                .whitespace_normal()
                .child(excerpt.text.clone()),
        )
        .child(
            div()
                .h(px(14.))
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(rgb(C_DIM))
                .whitespace_nowrap()
                .child(format!(
                    "{} · {} · {}enter 写回",
                    content_type.tag(),
                    format_bytes(item.size),
                    if layout.clipped { "已截断 · " } else { "" }
                )),
        );
    let ring = div()
        .id("text-preview-overlay")
        .debug_selector(|| "text-preview-overlay".to_owned())
        .on_click(move |event, _window, cx| {
            let modifiers = event.modifiers();
            stop_and_update(&weak, cx, |view, cx| {
                view.handle_item_click_by_id(item_id, modifiers, cx);
            });
        })
        .absolute()
        .right(px(PREVIEW_MARGIN))
        .p(px(3.))
        .border_1()
        .border_color(rgb(C_ACCENT))
        .child(panel);
    if layout.at_top {
        ring.top(px(PREVIEW_MARGIN)).into_any_element()
    } else {
        ring.bottom(px(PREVIEW_MARGIN)).into_any_element()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PreviewLayout {
    card_width: f32,
    image_height: f32,
    at_top: bool,
}

impl PreviewLayout {
    /// Size the preview card from the source image aspect ratio, then fit it into
    /// whichever side of the hovered row has more room inside the list viewport.
    fn for_position(
        image_width: u32,
        image_height: u32,
        space_above: f32,
        space_below: f32,
    ) -> Self {
        let at_top = space_above >= space_below;
        let side_space = space_above.max(space_below).max(0.0);
        let available_image_height = (side_space
            - PREVIEW_MARGIN
            - PREVIEW_ROW_GAP
            - PREVIEW_CARD_CHROME_HEIGHT
            - PREVIEW_RING_EXTENT)
            .clamp(1.0, PREVIEW_MAX_IMAGE_HEIGHT);
        let max_image_width = PREVIEW_MAX_CARD_WIDTH - PREVIEW_CARD_CHROME_WIDTH;
        let aspect = if image_width > 0 && image_height > 0 {
            image_width as f32 / image_height as f32
        } else {
            4.0 / 3.0
        };
        let (fit_width, fit_height) = if max_image_width / aspect <= available_image_height {
            (max_image_width, max_image_width / aspect)
        } else {
            (available_image_height * aspect, available_image_height)
        };
        let max_height = available_image_height.round();
        let image_height = fit_height
            .round()
            .clamp(PREVIEW_MIN_IMAGE_HEIGHT.min(max_height), max_height);
        let card_width = (fit_width.round() + PREVIEW_CARD_CHROME_WIDTH)
            .clamp(PREVIEW_MIN_CARD_WIDTH, PREVIEW_MAX_CARD_WIDTH);
        Self {
            card_width,
            image_height,
            at_top,
        }
    }
}

fn preview_overlay(
    weak: WeakEntity<PanelView>,
    item: &ItemView,
    entry: ImageEntry,
    layout: PreviewLayout,
) -> AnyElement {
    let item_id = item.id;
    let image_area: AnyElement = match entry {
        ImageEntry::Loaded(image) => img(image)
            .w_full()
            .h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        ImageEntry::Loading => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .text_color(rgb(C_DIM))
            .child("加载中…")
            .into_any_element(),
        ImageEntry::Failed => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .text_color(rgb(C_DANGER))
            .child("无法预览")
            .into_any_element(),
    };
    let panel = div()
        .w(px(layout.card_width))
        .p(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .bg(rgb(C_BG))
        .border_1()
        .border_color(rgb(0x3b4557))
        .child(
            div()
                .h(px(14.))
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(rgb(C_ACCENT))
                .whitespace_nowrap()
                .child(format!("── img ── {}x{}", item.width, item.height)),
        )
        .child(
            div()
                .w_full()
                .h(px(layout.image_height))
                .flex_none()
                .overflow_hidden()
                .bg(rgb(0x0a0b0e))
                .child(image_area),
        )
        .child(
            div()
                .h(px(14.))
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(rgb(C_DIM))
                .whitespace_nowrap()
                .child(format!(
                    "{} · {} · enter 写回",
                    image_format_label(&item.image_path),
                    format_bytes(item.size)
                )),
        );
    let ring = div()
        .id("preview-overlay")
        .debug_selector(|| "preview-overlay".to_owned())
        .on_click(move |event, _window, cx| {
            let modifiers = event.modifiers();
            stop_and_update(&weak, cx, |view, cx| {
                view.handle_item_click_by_id(item_id, modifiers, cx);
            });
        })
        .absolute()
        .right(px(PREVIEW_MARGIN))
        .p(px(3.))
        .border_1()
        .border_color(rgb(C_ACCENT))
        .child(panel);
    if layout.at_top {
        ring.top(px(PREVIEW_MARGIN)).into_any_element()
    } else {
        ring.bottom(px(PREVIEW_MARGIN)).into_any_element()
    }
}

fn hint_pair(key: &'static str, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(3.))
        .ml(px(8.))
        .child(div().text_color(rgb(C_DIM)).child(key))
        .child(div().child(label))
}

impl Render for PanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = Instant::now();
        let previous_rows = self.row_render_count.replace(0);
        let previous_row_nanos = self.row_render_nanos.replace(0);
        let filtered_len = self.state.filtered_len();
        self.apply_pending_list_reseed();
        if self.list_reseed_pending {
            // The list has not been laid out yet; request the frame that will
            // observe its viewport bounds and restore the height hints.
            cx.notify();
        }
        if self.list_state.item_count() != filtered_len {
            self.list_state
                .reset_with_uniform_height(filtered_len, px(ROW_HEIGHT));
        }
        let now_ms = current_time_ms();
        let weak = cx.entity().downgrade();
        let images = self.images.clone();
        let row_count = self.row_render_count.clone();
        let row_nanos = self.row_render_nanos.clone();
        let list_state = self.list_state.clone();
        let list_query = SharedString::from(self.state.filter.query.trim().to_owned());
        let list_element = list(list_state, move |index, _window, cx| {
            let started = Instant::now();
            row_count.set(row_count.get().saturating_add(1));
            let Some(entity) = weak.upgrade() else {
                return div().into_any_element();
            };
            let app: &App = cx;
            let (item, selected, multi_selected, thumbnail) = {
                let view = entity.read(app);
                let Some(&item_index) = view.state.filtered_indices.get(index) else {
                    return div().into_any_element();
                };
                let Some(source) = view.state.items.get(item_index) else {
                    return div().into_any_element();
                };
                let selected_index = view
                    .state
                    .filter
                    .selected
                    .min(view.state.filtered_indices.len().saturating_sub(1));
                let selected = view.state.filtered_indices.get(selected_index) == Some(&item_index);
                let multi_selected = view.state.is_multi_selected(source.id);
                let thumbnail = if source.kind == ItemKind::Image {
                    Some(images.thumbnail_or_request(source.id, &source.thumb_path))
                } else {
                    None
                };
                let row = view.row_data_for(source);
                (row, selected, multi_selected, thumbnail)
            };
            let element = render_row(
                entity.downgrade(),
                index,
                item,
                RowSelection {
                    selected,
                    multi: multi_selected,
                },
                thumbnail,
                now_ms,
                &list_query,
            );
            row_nanos.set(
                row_nanos
                    .get()
                    .saturating_add(started.elapsed().as_nanos() as u64),
            );
            element
        });

        let preview_space = self.hovered_preview.and_then(|id| {
            let index = self.state.filtered_index_of_id(id)?;
            let row_bounds = self.list_state.bounds_for_item(index)?;
            let viewport = self.list_state.viewport_bounds();
            if viewport.size.height.as_f32() <= 0.0 {
                return None;
            }
            let space_above = (row_bounds.top().as_f32() - viewport.top().as_f32()).max(0.0);
            let space_below = (viewport.bottom().as_f32() - row_bounds.bottom().as_f32()).max(0.0);
            Some((space_above, space_below))
        });
        let weak_overlay = cx.entity().downgrade();
        let overlay: Option<AnyElement> = self.hovered_preview.and_then(|id| {
            let item = self.state.item_by_id(id)?;
            let (space_above, space_below) = preview_space.unwrap_or_else(|| {
                let half = self
                    .list_state
                    .viewport_bounds()
                    .size
                    .height
                    .as_f32()
                    .max(0.0)
                    / 2.0;
                (half, half)
            });
            match item.kind {
                ItemKind::Image => {
                    let layout = PreviewLayout::for_position(
                        item.width,
                        item.height,
                        space_above,
                        space_below,
                    );
                    let entry = self.images.preview_or_request(id, &item.image_path);
                    Some(preview_overlay(weak_overlay.clone(), item, entry, layout))
                }
                ItemKind::Text => {
                    if !text_needs_hover_preview(&item.text) {
                        return None;
                    }
                    let excerpt = text_hover_excerpt(&item.text);
                    let wrapped_lines =
                        text_wrap_line_count(&excerpt.text, TEXT_PREVIEW_WRAP_COLUMNS);
                    let layout = TextPreviewLayout::for_content(
                        wrapped_lines,
                        excerpt.truncated,
                        space_above,
                        space_below,
                    );
                    let (line_count, compact_size, content_type) = self
                        .row_meta
                        .borrow()
                        .get(&id)
                        .map(|meta| {
                            (
                                meta.line_count,
                                meta.compact_size.clone(),
                                meta.content_type,
                            )
                        })
                        .unwrap_or_else(|| {
                            (
                                text_line_count(&item.text),
                                compact_bytes(item.size),
                                ContentType::Text,
                            )
                        });
                    Some(text_preview_overlay(
                        weak_overlay.clone(),
                        item,
                        &excerpt,
                        layout,
                        line_count,
                        &compact_size,
                        content_type,
                    ))
                }
            }
        });

        let has_items = !self.state.items.is_empty();
        let no_match = has_items && self.state.filtered_indices.is_empty();
        let empty_history = !has_items;
        let confirm_clear = self.state.confirm_clear_active(Instant::now());
        let selected_kind = self.state.filter.kind;
        let multi_count = self.state.multi_count();
        let all_count = self.state.items.len();
        let text_count = self
            .state
            .items
            .iter()
            .filter(|item| item.kind == ItemKind::Text)
            .count();
        let image_count = self
            .state
            .items
            .iter()
            .filter(|item| item.kind == ItemKind::Image)
            .count();

        let entity_for_buttons = cx.entity();
        let filter_button = |label: &'static str,
                             id: &'static str,
                             kind: KindFilter,
                             active: bool,
                             count: usize| {
            let weak = entity_for_buttons.downgrade();
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .h(px(20.))
                .px(px(6.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(11.))
                .cursor(CursorStyle::PointingHand)
                .when(active, |this| {
                    this.bg(rgb(C_ACCENT))
                        .text_color(rgb(C_ACCENT_FG))
                        .font_weight(FontWeight::BOLD)
                })
                .when(!active, |this| {
                    this.text_color(rgb(C_DIM))
                        .hover(|style| style.bg(rgba(0xffffff12)).text_color(rgb(C_FG)))
                })
                .on_click(move |event, window, cx| {
                    if let Some(entity) = weak.upgrade() {
                        entity.update(cx, |view, cx| {
                            view.on_filter_click(event, window, cx, kind);
                        });
                    }
                })
                .child(label)
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(if active {
                            rgba(0x16130cbf)
                        } else {
                            rgb(C_FAINT)
                        })
                        .child(count.to_string()),
                )
        };

        let (clear_action_label, clear_confirm_label) = match selected_kind {
            KindFilter::All => ("清空全部", "确认清空全部"),
            KindFilter::Text => ("清空文本", "确认清空文本"),
            KindFilter::Image => ("清空图片", "确认清空图片"),
        };
        let clear_label = if confirm_clear {
            clear_confirm_label
        } else {
            clear_action_label
        };
        let clear_progress_id =
            SharedString::from(format!("clear-progress-{}", self.clear_arm_generation));
        let clear_button = div()
            .id("clear-history")
            .debug_selector(|| "clear-history".to_owned())
            .relative()
            .h(px(20.))
            .px(px(6.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .overflow_hidden()
            .text_size(px(11.))
            .text_color(if confirm_clear {
                rgb(C_DANGER)
            } else {
                rgb(C_DIM)
            })
            .bg(if confirm_clear {
                rgba(0xff7a8529)
            } else {
                rgba(0x00000000)
            })
            .cursor(CursorStyle::PointingHand)
            .when(!confirm_clear, |this| {
                this.hover(|style| style.bg(rgba(0xffffff12)).text_color(rgb(C_FG)))
            })
            .on_click(cx.listener(Self::on_clear_click))
            .child(div().text_color(rgb(C_FAINT)).child("["))
            .child(div().mx(px(3.)).child(clear_label))
            .child(div().text_color(rgb(C_FAINT)).child("]"))
            .when(confirm_clear, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(4.))
                        .right(px(4.))
                        .bottom(px(1.))
                        .h(px(2.))
                        .child(div().h_full().w_full().bg(rgb(C_DANGER)).with_animation(
                            clear_progress_id,
                            Animation::new(CLEAR_CONFIRM_WINDOW),
                            |bar, delta| bar.w(relative(1.0 - delta)),
                        )),
                )
            });

        let settings_button = div()
            .id("open-settings")
            .debug_selector(|| "open-settings".to_owned())
            .h(px(20.))
            .px(px(6.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(if self.settings_open {
                rgb(C_ACCENT)
            } else {
                rgb(C_DIM)
            })
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(rgba(0xffffff12)).text_color(rgb(C_FG)))
            .on_click(cx.listener(Self::on_open_settings_click))
            .child(div().text_color(rgb(C_FAINT)).child("["))
            .child(div().mx(px(3.)).child("配置"))
            .child(div().text_color(rgb(C_FAINT)).child("]"));

        let close_button = div()
            .id("close-panel")
            .debug_selector(|| "close-panel".to_owned())
            .h(px(20.))
            .px(px(6.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(rgb(C_DIM))
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(rgba(0xffffff12)).text_color(rgb(C_FG)))
            .on_click(cx.listener(Self::on_close_click))
            .child(div().text_color(rgb(C_FAINT)).child("["))
            .child(div().mx(px(3.)).child("esc"))
            .child(div().text_color(rgb(C_FAINT)).child("]"));

        let header = div()
            .flex_none()
            .h(px(30.))
            .pl(px(10.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(rgb(C_BAR))
            .border_b_1()
            .border_color(rgb(C_BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().text_color(rgb(C_ACCENT)).child("▮"))
                    .child(div().font_weight(FontWeight::BOLD).child("clip-kit")),
            )
            .child(div().text_color(rgb(C_FAINT)).child("~/history"))
            .child(div().flex_1())
            .child(clear_button)
            .child(settings_button)
            .child(close_button);

        let search_row = div()
            .flex_none()
            .h(px(32.))
            .pl(px(10.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(C_BORDER))
            .child(
                div()
                    .text_color(rgb(C_ACCENT))
                    .font_weight(FontWeight::BOLD)
                    .child("/"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(self.input.clone()),
            );

        let filters_row = div()
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(2.))
            .border_b_1()
            .border_color(rgb(C_BORDER))
            .text_size(px(11.))
            .child(filter_button(
                "全部",
                "filter-all",
                KindFilter::All,
                selected_kind == KindFilter::All,
                all_count,
            ))
            .child(filter_button(
                "文本",
                "filter-text",
                KindFilter::Text,
                selected_kind == KindFilter::Text,
                text_count,
            ))
            .child(filter_button(
                "图片",
                "filter-image",
                KindFilter::Image,
                selected_kind == KindFilter::Image,
                image_count,
            ));

        let status_text = if let Some(toast) = self.state.toast.as_ref() {
            toast.text.clone()
        } else if self.state.write_in_flight.is_some() {
            "正在写回…".to_owned()
        } else if multi_count > 0 {
            format!("已选 {multi_count} 项")
        } else if self.state.filter.query.trim().is_empty()
            && self.state.filter.kind == KindFilter::All
        {
            format!("{} 项", self.state.items.len())
        } else {
            format!(
                "匹配 {} / {} 项",
                self.state.filtered_indices.len(),
                self.state.items.len()
            )
        };
        let status_color = match self.state.toast.as_ref().map(|toast| toast.kind) {
            Some(crate::ui::state::ToastKind::Error) => rgb(C_DANGER),
            Some(crate::ui::state::ToastKind::Success) => rgb(C_SUCCESS),
            _ if multi_count > 0 => rgb(C_ACCENT),
            _ => rgb(C_DIM),
        };

        let offline_banner = (!self.state.ext_online).then(|| {
            div()
                .debug_selector(|| "offline-banner".to_owned())
                .flex_none()
                .mx(px(8.))
                .mt(px(6.))
                .min_h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_l_3()
                .border_color(rgb(C_DANGER))
                .rounded(px(4.))
                .bg(rgba(0xff7a8514))
                .text_size(px(11.))
                .text_color(rgb(0xffb8bd))
                .child(
                    svg()
                        .data(WARNING_SVG)
                        .flex_none()
                        .w(px(13.))
                        .h(px(13.))
                        .text_color(rgb(0xffb8bd)),
                )
                .child("GNOME 扩展未连接，剪贴板记录已暂停")
        });

        let esc_label = if multi_count > 0 {
            "取消多选"
        } else {
            "关闭"
        };
        let hints = div()
            .flex_none()
            .flex()
            .items_center()
            .text_size(px(11.))
            .whitespace_nowrap()
            .text_color(rgb(C_FAINT))
            .child(hint_pair("↑↓", "选择"))
            .child(hint_pair("⏎", "写回"))
            .child(hint_pair("del", "删除"))
            .child(hint_pair("^P", "置顶"))
            .child(hint_pair("a1-9", "快选"))
            .child(hint_pair("esc", esc_label));

        let settings_overlay = self.settings_open.then(|| {
            let cancel_button = div()
                .id("cancel-settings")
                .debug_selector(|| "cancel-settings".to_owned())
                .h(px(24.))
                .px(px(8.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .text_size(px(11.))
                .text_color(rgb(C_DIM))
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(rgba(0xffffff12)).text_color(rgb(C_FG)))
                .on_click(cx.listener(Self::on_settings_cancel_click))
                .child("[取消]");
            let retry_button = div()
                .id("retry-settings")
                .debug_selector(|| "retry-settings".to_owned())
                .h(px(24.))
                .px(px(8.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .text_size(px(11.))
                .text_color(rgb(C_ACCENT))
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(rgba(0xffffff12)))
                .on_click(cx.listener(Self::on_retry_settings_click))
                .child("[重试]");
            let mut card = div()
                .w_full()
                .max_w(px(420.))
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(C_OUTER_BORDER))
                .bg(rgb(C_BG))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(11.))
                        .text_color(rgb(C_ACCENT))
                        .child("── 自动粘贴配置 ──"),
                );
            if !self.state.ext_online {
                card = card
                    .child(
                        div()
                            .debug_selector(|| "settings-offline".to_owned())
                            .text_size(px(11.))
                            .text_color(rgb(C_DANGER))
                            .child("扩展未连接，无法读取或修改配置"),
                    )
                    .child(div().flex().justify_end().gap(px(6.)).child(cancel_button));
            } else if self.settings_loading {
                card = card
                    .child(
                        div()
                            .debug_selector(|| "settings-loading".to_owned())
                            .text_size(px(11.))
                            .text_color(rgb(C_DIM))
                            .child("读取配置中…"),
                    )
                    .child(div().flex().justify_end().gap(px(6.)).child(cancel_button));
            } else if !self.settings_loaded {
                card = card
                    .child(
                        div()
                            .debug_selector(|| "settings-error".to_owned())
                            .text_size(px(11.))
                            .text_color(rgb(C_DANGER))
                            .child(
                                self.settings_error
                                    .clone()
                                    .unwrap_or_else(|| "读取配置失败".to_owned()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(retry_button)
                            .child(cancel_button),
                    );
            } else {
                let toggle_value = if self.settings_auto_paste {
                    "[开]"
                } else {
                    "[关]"
                };
                let toggle_row = div()
                    .id("settings-auto-paste")
                    .debug_selector(|| "settings-auto-paste".to_owned())
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(4.))
                    .bg(rgb(C_BAR))
                    .text_size(px(11.5))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgba(0xffffff12)))
                    .on_click(cx.listener(Self::on_settings_toggle_click))
                    .child(div().child("自动粘贴（auto-paste）"))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if self.settings_auto_paste {
                                rgb(C_SUCCESS)
                            } else {
                                rgb(C_DIM)
                            })
                            .child(toggle_value),
                    );
                let field_box = |input: Entity<SearchInput>| {
                    div()
                        .h(px(28.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(C_BORDER))
                        .bg(rgb(C_BAR))
                        .child(input)
                };
                let recorder_box = || {
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(C_BORDER))
                        .bg(rgb(C_BAR))
                        .text_size(px(11.5))
                };
                let save_enabled = self.state.ext_online && !self.settings_saving;
                let save_button = div()
                    .id("save-settings")
                    .debug_selector(|| "save-settings".to_owned())
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if save_enabled {
                        rgb(C_ACCENT_FG)
                    } else {
                        rgb(C_FAINT)
                    })
                    .bg(if save_enabled {
                        rgb(C_ACCENT)
                    } else {
                        rgb(C_BAR)
                    })
                    .cursor(if save_enabled {
                        CursorStyle::PointingHand
                    } else {
                        CursorStyle::default()
                    })
                    .on_click(cx.listener(Self::on_settings_save_click))
                    .child(if self.settings_saving {
                        "保存中…"
                    } else {
                        "保存"
                    });
                let default_capturing = self.settings_capture == Some(SettingsCapture::Default);
                let default_label = if default_capturing {
                    "按下快捷键…（Esc 取消）".to_owned()
                } else if self.settings_default_accelerator.is_empty() {
                    "未设置".to_owned()
                } else {
                    friendly_accelerator(&self.settings_default_accelerator)
                };
                let default_recorder = recorder_box()
                    .id("settings-default-recorder")
                    .debug_selector(|| "settings-default-recorder".to_owned())
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgba(0xffffff12)))
                    .text_color(if default_capturing {
                        rgb(C_ACCENT)
                    } else {
                        rgb(C_FG)
                    })
                    .on_click(cx.listener(Self::on_default_shortcut_click))
                    .child(default_label);

                let mut bindings_list = div().flex().flex_col().gap(px(4.));
                if self.settings_bindings.is_empty() {
                    bindings_list = bindings_list.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(C_FAINT))
                            .child("暂无按应用规则（未匹配时使用默认快捷键）"),
                    );
                }
                for (index, binding) in self.settings_bindings.iter().enumerate() {
                    let capturing_this =
                        self.settings_capture == Some(SettingsCapture::Binding(index));
                    let shortcut_label = if capturing_this {
                        "按下快捷键…".to_owned()
                    } else if binding.accelerator.is_empty() {
                        "未设置".to_owned()
                    } else {
                        friendly_accelerator(&binding.accelerator)
                    };
                    let weak_shortcut = cx.entity().downgrade();
                    let shortcut_button = div()
                        .id(("binding-shortcut", index as u64))
                        .debug_selector(move || format!("binding-shortcut-{index}"))
                        .h(px(24.))
                        .px(px(7.))
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(C_BORDER))
                        .bg(rgb(C_BAR))
                        .text_size(px(11.))
                        .text_color(if capturing_this {
                            rgb(C_ACCENT)
                        } else {
                            rgb(C_FG)
                        })
                        .cursor(CursorStyle::PointingHand)
                        .hover(|style| style.bg(rgba(0xffffff12)))
                        .on_click(move |_event, window, cx| {
                            if let Some(entity) = weak_shortcut.upgrade() {
                                entity.update(cx, |view, cx| {
                                    view.begin_binding_capture(index, window, cx);
                                });
                            }
                        })
                        .child(shortcut_label);
                    let weak_delete = cx.entity().downgrade();
                    let delete_button = div()
                        .id(("binding-delete", index as u64))
                        .debug_selector(move || format!("binding-delete-{index}"))
                        .h(px(24.))
                        .w(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_size(px(12.))
                        .text_color(rgb(C_DANGER))
                        .cursor(CursorStyle::PointingHand)
                        .hover(|style| style.bg(rgba(0xff7a8529)))
                        .on_click(move |_event, _window, cx| {
                            if let Some(entity) = weak_delete.upgrade() {
                                entity.update(cx, |view, cx| {
                                    view.remove_settings_binding(index, cx);
                                });
                            }
                        })
                        .child("×");
                    bindings_list = bindings_list.child(
                        div()
                            .debug_selector(move || format!("settings-binding-{index}"))
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .child(binding.wm_class.clone()),
                            )
                            .child(shortcut_button)
                            .child(delete_button),
                    );
                }

                let new_capturing = self.settings_capture == Some(SettingsCapture::New);
                let new_shortcut_label = if new_capturing {
                    "按下快捷键…（Esc 取消）".to_owned()
                } else if self.settings_new_accelerator.is_empty() {
                    "录制快捷键".to_owned()
                } else {
                    friendly_accelerator(&self.settings_new_accelerator)
                };
                let new_shortcut_button = recorder_box()
                    .id("settings-new-shortcut")
                    .debug_selector(|| "settings-new-shortcut".to_owned())
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgba(0xffffff12)))
                    .text_color(if new_capturing {
                        rgb(C_ACCENT)
                    } else if self.settings_new_accelerator.is_empty() {
                        rgb(C_DIM)
                    } else {
                        rgb(C_FG)
                    })
                    .on_click(cx.listener(Self::on_new_shortcut_click))
                    .child(new_shortcut_label);
                let add_binding_button = div()
                    .id("settings-add-binding")
                    .debug_selector(|| "settings-add-binding".to_owned())
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(C_BORDER))
                    .bg(rgb(C_BAR))
                    .text_size(px(11.))
                    .text_color(rgb(C_ACCENT))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgba(0xffffff12)))
                    .on_click(cx.listener(Self::on_add_binding_click))
                    .child("添加");
                let add_row = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(field_box(self.settings_new_class_input.clone())),
                    )
                    .child(new_shortcut_button)
                    .child(add_binding_button);

                let mut form =
                    card.child(toggle_row)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(C_DIM))
                                .child("默认快捷键（点击后直接按下组合键）"),
                        )
                        .child(default_recorder)
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(C_DIM))
                                .child("按应用快捷键（WM_CLASS 匹配不区分大小写）"),
                        )
                        .child(bindings_list)
                        .child(add_row)
                        .child(div().text_size(px(10.)).text_color(rgb(C_FAINT)).child(
                            "录制支持 Ctrl/Shift/Alt/Super + 字母/数字/Insert；Esc 取消录制",
                        ));
                if let Some(error) = self.settings_error.as_ref() {
                    form = form.child(
                        div()
                            .debug_selector(|| "settings-error".to_owned())
                            .text_size(px(11.))
                            .text_color(rgb(C_DANGER))
                            .child(error.clone()),
                    );
                }
                card = form.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(save_button)
                        .child(cancel_button),
                );
            }
            let backdrop_selector = "settings-overlay";
            div()
                .id(backdrop_selector)
                .debug_selector(|| backdrop_selector.to_owned())
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x0f1115f2))
                .occlude()
                .child(card)
        });

        let root = div()
            .key_context("Panel")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_shortcut_key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::move_home))
            .on_action(cx.listener(Self::move_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::activate_selected))
            .on_action(cx.listener(Self::delete_selected))
            .on_action(cx.listener(Self::toggle_pin_selected))
            .on_action(cx.listener(Self::close_action))
            .on_action(cx.listener(Self::quick_select_1))
            .on_action(cx.listener(Self::quick_select_2))
            .on_action(cx.listener(Self::quick_select_3))
            .on_action(cx.listener(Self::quick_select_4))
            .on_action(cx.listener(Self::quick_select_5))
            .on_action(cx.listener(Self::quick_select_6))
            .on_action(cx.listener(Self::quick_select_7))
            .on_action(cx.listener(Self::quick_select_8))
            .on_action(cx.listener(Self::quick_select_9))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .rounded(px(10.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(C_OUTER_BORDER))
            .bg(rgb(C_BG))
            .font(self.font.clone())
            .text_size(px(12.))
            .text_color(rgb(C_FG))
            .child(header)
            .child(search_row)
            .child(filters_row)
            .when_some(offline_banner, |this, banner| this.child(banner))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .relative()
                    .overflow_hidden()
                    .when(empty_history, |this| this.child(empty_history_state()))
                    .when(no_match, |this| this.child(no_match_state()))
                    .when(!empty_history && !no_match, |this| {
                        this.child(list_element.w_full().h_full())
                    })
                    .when_some(overlay, |this, overlay| this.child(overlay)),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .bg(rgb(C_BAR))
                    .border_t_1()
                    .border_color(rgb(C_BORDER))
                    .text_size(px(11.))
                    .text_color(rgb(C_DIM))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(status_color)
                            .child(status_text),
                    )
                    .child(hints),
            )
            .when_some(settings_overlay, |this, overlay| this.child(overlay));

        tracing::debug!(
            event = "ui_render",
            items = self.state.items.len(),
            matched = filtered_len,
            prev_rows = previous_rows,
            prev_row_us = previous_row_nanos / 1000,
            render_build_us = render_started.elapsed().as_micros()
        );
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt as _;
    use std::sync::mpsc;

    use gpui::{EntityInputHandler as _, Modifiers, TestAppContext, VisualTestContext};

    use crate::spool::Spool;
    use crate::ui::images::{ImageKind, ImageLoader};
    use crate::ui::runtime::{
        ExtensionTask, ExtensionWorker, install_key_bindings, test_extension_handle,
    };

    fn text_item(id: i64, text: &str, pinned: bool) -> ItemView {
        ItemView {
            id,
            kind: ItemKind::Text,
            text: text.to_owned(),
            image_path: String::new(),
            thumb_path: String::new(),
            width: 0,
            height: 0,
            size: text.len() as u64,
            created_at_ms: 1_700_000_000_000 + id,
            pinned,
        }
    }

    fn image_item(id: i64, pinned: bool) -> ItemView {
        ItemView {
            id,
            kind: ItemKind::Image,
            text: String::new(),
            image_path: format!("images/{id}.png"),
            thumb_path: format!("images/{id}.thumb.png"),
            width: 800,
            height: 600,
            size: 1024,
            created_at_ms: 1_700_000_000_000 + id,
            pinned,
        }
    }

    struct Harness {
        _temp: tempfile::TempDir,
        core_rx: mpsc::Receiver<CoreCommand>,
        extension_worker: Option<ExtensionWorker>,
        images: ImageLoader,
    }

    impl Harness {
        fn new(ext_online: bool) -> (Self, PanelDeps) {
            let temp = tempfile::tempdir().expect("tempdir");
            let runtime = temp.path().join("runtime");
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&runtime)
                .expect("runtime dir");
            let spool = Spool::open_at(runtime.join("clip-kit").join("spool")).expect("spool");
            let data_dir = temp.path().join("data");
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&data_dir)
                .expect("data dir");
            let (core_tx, core_rx) = mpsc::channel();
            let extension_worker = ExtensionWorker::spawn(spool, core_tx.clone(), |_| {});
            let images = ImageLoader::spawn(data_dir, Arc::new(|_kind: ImageKind, _id: i64| {}));
            let write_ids = Arc::new(AtomicU64::new(0));
            let deps = PanelDeps {
                worker_tx: core_tx,
                images: images.clone(),
                ext_online,
                extension: extension_worker.handle(),
                write_ids,
            };
            (
                Self {
                    _temp: temp,
                    core_rx,
                    extension_worker: Some(extension_worker),
                    images,
                },
                deps,
            )
        }

        fn command(&self) -> CoreCommand {
            self.core_rx.try_recv().expect("worker command")
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            if let Some(worker) = self.extension_worker.take() {
                worker.shutdown();
            }
            self.images.shutdown();
        }
    }

    fn open_panel(
        cx: &mut TestAppContext,
        deps: PanelDeps,
    ) -> (Entity<PanelView>, &mut VisualTestContext) {
        cx.update(install_key_bindings);
        let (view, cx) = cx.add_window_view(move |window, cx| PanelView::new(window, cx, deps));
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        (view, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }

    fn set_query(cx: &mut VisualTestContext, view: &Entity<PanelView>, query: &str) {
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.input.update(cx, |input, cx| {
                    input.replace_text_in_range(None, query, window, cx);
                });
            });
        });
        cx.run_until_parked();
    }

    fn click_center_with(cx: &mut VisualTestContext, selector: &'static str, modifiers: Modifiers) {
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug bounds for {selector}"));
        cx.simulate_click(bounds.center(), modifiers);
        cx.run_until_parked();
    }

    fn click_center(cx: &mut VisualTestContext, selector: &'static str) {
        click_center_with(cx, selector, Modifiers::default());
    }

    fn toast_text(cx: &VisualTestContext, view: &Entity<PanelView>) -> Option<String> {
        view.read_with(cx, |view, _| {
            view.state.toast.as_ref().map(|toast| toast.text.clone())
        })
    }

    #[gpui::test]
    fn panel_sets_wayland_window_title(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(false);
        let (_view, cx) = open_panel(cx, deps);

        assert_eq!(cx.window_title().as_deref(), Some(WINDOW_TITLE));
    }

    #[gpui::test]
    fn panel_renders_empty_offline_filter_and_no_match_states(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(false);
        let (view, cx) = open_panel(cx, deps);

        assert!(cx.debug_bounds("empty-history").is_some());
        assert!(cx.debug_bounds("offline-banner").is_some());
        assert!(cx.debug_bounds("filter-all").is_some());
        assert!(cx.debug_bounds("clear-history").is_some());

        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(2, "hello 中文", false), image_item(1, true)],
                cx,
            );
        });
        draw(cx);
        assert!(cx.debug_bounds("empty-history").is_none());
        assert!(cx.debug_bounds("row-2").is_some());
        assert!(cx.debug_bounds("row-1").is_some());
        assert!(cx.debug_bounds("pin-2").is_some());
        assert!(cx.debug_bounds("delete-2").is_some());
        assert!(cx.debug_bounds("paste-2").is_none());
        assert_eq!(
            cx.debug_bounds("row-2").map(|bounds| bounds.size.height),
            Some(px(ROW_HEIGHT))
        );

        view.update(cx, |view, cx| view.on_ext_status(true, cx));
        set_query(cx, &view, "中文");
        assert_eq!(view.read_with(cx, |view, _| view.state.filtered_len()), 1);
        draw(cx);
        assert!(cx.debug_bounds("row-2").is_some());
        assert!(cx.debug_bounds("row-1").is_none());
        assert!(cx.debug_bounds("offline-banner").is_none());

        set_query(cx, &view, "不存在");
        assert_eq!(view.read_with(cx, |view, _| view.state.filtered_len()), 0);
        draw(cx);
        assert!(cx.debug_bounds("no-match").is_some());
        assert!(cx.debug_bounds("empty-history").is_none());
    }

    #[gpui::test]
    fn panel_keyboard_dispatches_navigation_pin_delete_and_quick_select(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![
                    text_item(3, "hello 中文", false),
                    text_item(2, "world", false),
                    text_item(1, "tail", false),
                ],
                cx,
            );
        });
        draw(cx);

        cx.simulate_keystrokes("down");
        assert_eq!(view.read_with(cx, |view, _| view.state.filter.selected), 1);
        cx.simulate_keystrokes("ctrl-p");
        assert!(matches!(
            harness.command(),
            CoreCommand::Pin {
                id: 2,
                pinned: true
            }
        ));

        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![
                    text_item(2, "world", true),
                    text_item(3, "hello 中文", false),
                    text_item(1, "tail", false),
                ],
                cx,
            );
        });
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(2)
        );
        assert_eq!(toast_text(cx, &view).as_deref(), Some("已置顶"));

        cx.simulate_keystrokes("delete");
        assert!(matches!(harness.command(), CoreCommand::Delete { id: 2 }));
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![
                    text_item(3, "hello 中文", false),
                    text_item(1, "tail", false),
                ],
                cx,
            );
        });
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(3)
        );

        cx.simulate_keystrokes("alt-2");
        match harness.command() {
            CoreCommand::GetContent { id, write_id } => {
                assert_eq!(id, 1);
                assert!(write_id > 0);
            }
            _ => panic!("expected GetContent for alt-2"),
        }
        assert_eq!(
            view.read_with(cx, |view, _| view.state.write_in_flight.map(|w| w.item_id)),
            Some(1)
        );

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn panel_quick_select_waits_for_modifiers_release(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(8, "first", false), text_item(9, "second", false)],
                cx,
            );
        });
        draw(cx);

        cx.simulate_modifiers_change(Modifiers::alt());
        cx.simulate_keystrokes("alt-2");
        draw(cx);
        assert!(harness.core_rx.try_recv().is_err());
        assert!(view.read_with(cx, |view, _| view.state.write_in_flight.is_none()));
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(9)
        );

        cx.simulate_modifiers_change(Modifiers::none());
        cx.run_until_parked();
        match harness.command() {
            CoreCommand::GetContent { id, .. } => assert_eq!(id, 9),
            _ => panic!("expected GetContent after modifiers released"),
        }
        assert_eq!(
            view.read_with(cx, |view, _| view.state.write_in_flight.map(|w| w.item_id)),
            Some(9)
        );
    }

    #[gpui::test]
    fn panel_other_activation_cancels_pending_quick_select(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(8, "first", false), text_item(9, "second", false)],
                cx,
            );
        });
        draw(cx);

        cx.simulate_modifiers_change(Modifiers::alt());
        cx.simulate_keystrokes("alt-1");
        draw(cx);
        assert!(harness.core_rx.try_recv().is_err());

        click_center(cx, "row-9");
        let write_id = match harness.command() {
            CoreCommand::GetContent { id, write_id } => {
                assert_eq!(id, 9);
                write_id
            }
            _ => panic!("expected GetContent from row click"),
        };
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_write_result(write_id, Ok(()), window, cx);
            });
        });

        cx.simulate_modifiers_change(Modifiers::none());
        cx.run_until_parked();
        assert!(
            harness.core_rx.try_recv().is_err(),
            "releasing Alt must not start another write"
        );
    }

    #[gpui::test]
    fn panel_enter_write_back_reports_failure_and_closes_after_success(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(7, "hello", false)], cx);
        });
        draw(cx);

        cx.simulate_keystrokes("enter");
        let first_write = match harness.command() {
            CoreCommand::GetContent { id, write_id } => {
                assert_eq!(id, 7);
                write_id
            }
            _ => panic!("expected GetContent"),
        };
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_write_result(first_write, Err(WriteFailure::Rejected), window, cx);
            });
        });
        assert_eq!(toast_text(cx, &view).as_deref(), Some("写回失败：扩展拒绝"));
        assert!(view.read_with(cx, |view, _| view.state.write_in_flight.is_none()));
        assert_eq!(cx.windows().len(), 1);

        cx.simulate_keystrokes("enter");
        let second_write = match harness.command() {
            CoreCommand::GetContent { write_id, .. } => write_id,
            _ => panic!("expected GetContent"),
        };
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_write_result(second_write, Ok(()), window, cx);
            });
        });
        assert_eq!(toast_text(cx, &view).as_deref(), Some("✓ 已复制"));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1, "window closes after the 160ms timer");
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn panel_write_timeout_reports_failure_and_keeps_panel_open(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(7, "hello", false)], cx);
        });
        draw(cx);

        cx.simulate_keystrokes("enter");
        match harness.command() {
            CoreCommand::GetContent { .. } => {}
            _ => panic!("expected GetContent"),
        }
        cx.executor()
            .advance_clock(WRITE_TIMEOUT + Duration::from_millis(10));
        cx.run_until_parked();
        assert_eq!(toast_text(cx, &view).as_deref(), Some("写回失败：超时"));
        assert!(view.read_with(cx, |view, _| view.state.write_in_flight.is_none()));
        assert_eq!(cx.windows().len(), 1);
    }

    #[gpui::test]
    fn panel_blur_debounce_closes_and_reactivation_cancels_timer(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(1, "hello", false)], cx);
        });
        draw(cx);
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.was_active));

        cx.deactivate_window();
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        cx.executor().advance_clock(BLUR_CLOSE_DELAY / 2);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);

        // Reactivating before the debounce expires cancels the pending close.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.executor()
            .advance_clock(BLUR_CLOSE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);

        cx.deactivate_window();
        cx.executor()
            .advance_clock(BLUR_CLOSE_DELAY + Duration::from_millis(50));
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn panel_mouse_filter_and_two_step_clear_clicks(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![
                    text_item(5, "中文", false),
                    text_item(4, "world", false),
                    image_item(3, false),
                ],
                cx,
            );
        });
        draw(cx);

        click_center(cx, "filter-text");
        assert_eq!(
            view.read_with(cx, |view, _| view.state.filter.kind),
            KindFilter::Text
        );
        assert_eq!(view.read_with(cx, |view, _| view.state.filtered_len()), 2);
        draw(cx);

        click_center(cx, "filter-image");
        assert_eq!(
            view.read_with(cx, |view, _| view.state.filter.kind),
            KindFilter::Image
        );
        assert_eq!(view.read_with(cx, |view, _| view.state.filtered_len()), 1);
        draw(cx);

        click_center(cx, "clear-history");
        assert!(view.read_with(cx, |view, _| view.state.confirm_clear_until.is_some()));
        click_center(cx, "clear-history");
        assert!(matches!(
            harness.command(),
            CoreCommand::ClearUnpinned {
                kind: Some(ItemKind::Image)
            }
        ));
        assert!(view.read_with(cx, |view, _| view.state.has_pending_reload()));

        view.update(cx, |view, cx| {
            view.on_items_loaded(Vec::new(), cx);
        });
        assert_eq!(toast_text(cx, &view).as_deref(), Some("已清空图片项"));
        draw(cx);
    }

    #[gpui::test]
    fn panel_scoped_clear_command_follows_filter_and_switch_resets_arm(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(5, "text", false), image_item(3, false)], cx);
        });
        draw(cx);

        click_center(cx, "filter-text");
        draw(cx);
        click_center(cx, "clear-history");
        assert!(view.read_with(cx, |view, _| view.state.confirm_clear_until.is_some()));

        // Changing filter resets the armed confirmation.
        click_center(cx, "filter-image");
        assert!(view.read_with(cx, |view, _| view.state.confirm_clear_until.is_none()));
        draw(cx);
        click_center(cx, "clear-history");
        click_center(cx, "clear-history");
        assert!(matches!(
            harness.command(),
            CoreCommand::ClearUnpinned {
                kind: Some(ItemKind::Image)
            }
        ));
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(5, "text", false)], cx);
        });
        assert_eq!(toast_text(cx, &view).as_deref(), Some("已清空图片项"));

        click_center(cx, "filter-all");
        draw(cx);
        click_center(cx, "clear-history");
        click_center(cx, "clear-history");
        assert!(matches!(
            harness.command(),
            CoreCommand::ClearUnpinned { kind: None }
        ));
    }

    #[gpui::test]
    fn panel_modifier_click_multi_select_delete_and_escape(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![
                    text_item(5, "e", false),
                    text_item(4, "d", false),
                    text_item(3, "c", false),
                ],
                cx,
            );
        });
        draw(cx);

        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        click_center_with(cx, "row-5", ctrl);
        assert!(
            harness.core_rx.try_recv().is_err(),
            "ctrl click must not write back"
        );
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 1);
        click_center_with(cx, "row-3", ctrl);
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 2);
        assert!(harness.core_rx.try_recv().is_err());
        click_center_with(cx, "row-4", shift);
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 2);
        assert!(view.read_with(cx, |view, _| view.state.is_multi_selected(4)));
        assert!(view.read_with(cx, |view, _| view.state.is_multi_selected(3)));
        assert!(!view.read_with(cx, |view, _| view.state.is_multi_selected(5)));
        draw(cx);

        cx.simulate_keystrokes("delete");
        assert!(matches!(
            harness.command(),
            CoreCommand::DeleteMany { ids } if ids == vec![4, 3]
        ));
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 0);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(5, "e", false)], cx);
        });
        assert_eq!(toast_text(cx, &view).as_deref(), Some("已删除 2 项"));
        draw(cx);

        // Escape clears the multi-selection first, then closes on the next press.
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(5, "e", false), text_item(4, "d", false)], cx);
        });
        draw(cx);
        click_center_with(cx, "row-5", ctrl);
        click_center_with(cx, "row-4", ctrl);
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 2);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 1);
        assert_eq!(view.read_with(cx, |view, _| view.state.multi_count()), 0);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn panel_mouse_row_buttons_and_close_click(cx: &mut TestAppContext) {
        let (harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(5, "first", false), text_item(4, "second", false)],
                cx,
            );
        });
        draw(cx);

        // Pin button click must send Pin and not also activate the row.
        click_center(cx, "pin-5");
        assert!(matches!(
            harness.command(),
            CoreCommand::Pin {
                id: 5,
                pinned: true
            }
        ));
        assert!(harness.core_rx.try_recv().is_err());
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(5, "first", true), text_item(4, "second", false)],
                cx,
            );
        });
        draw(cx);

        click_center(cx, "delete-4");
        assert!(matches!(harness.command(), CoreCommand::Delete { id: 4 }));
        assert!(harness.core_rx.try_recv().is_err());
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(5, "first", true)], cx);
        });
        draw(cx);

        // Clicking the row selects it and starts write-back.
        click_center(cx, "row-5");
        let write_id = match harness.command() {
            CoreCommand::GetContent { id, write_id } => {
                assert_eq!(id, 5);
                write_id
            }
            _ => panic!("expected GetContent from row click"),
        };
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(5)
        );
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_write_result(write_id, Err(WriteFailure::Rejected), window, cx);
            });
        });

        // A failed write keeps the panel open and row click can retry write-back.
        draw(cx);
        click_center(cx, "row-5");
        match harness.command() {
            CoreCommand::GetContent { id, .. } => assert_eq!(id, 5),
            _ => panic!("expected GetContent from retried row click"),
        }

        click_center(cx, "close-panel");
        assert!(cx.windows().is_empty());
    }

    #[gpui::test]
    fn panel_items_reload_prunes_row_meta_cache(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        let first = text_item(2, "hello 中文", false);
        let second = text_item(1, "world", false);
        view.update(cx, |view, _| {
            let _ = view.row_data_for(&first);
            let _ = view.row_data_for(&second);
        });
        assert_eq!(
            view.read_with(cx, |view, _| view.row_meta.borrow().len()),
            2
        );

        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(2, "hello 中文", false)], cx);
        });
        let ids = view.read_with(cx, |view, _| {
            let mut ids: Vec<i64> = view.row_meta.borrow().keys().copied().collect();
            ids.sort_unstable();
            ids
        });
        assert_eq!(ids, vec![2]);
    }

    #[gpui::test]
    fn panel_repeated_down_at_end_keeps_last_row_selected_and_visible(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        let items: Vec<ItemView> = (1..=60)
            .map(|i| text_item(i, &format!("item {i}"), false))
            .collect();
        view.update(cx, |view, cx| {
            view.on_items_loaded(items, cx);
        });
        draw(cx);
        draw(cx);
        for _ in 0..65 {
            cx.simulate_keystrokes("down");
            cx.run_until_parked();
            draw(cx);
        }
        assert_eq!(view.read_with(cx, |view, _| view.state.filter.selected), 59);
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(60)
        );
        assert!(
            cx.debug_bounds("row-60").is_some(),
            "selected last row must remain rendered"
        );
        assert!(
            cx.debug_bounds("row-1").is_none(),
            "list should scroll past the first row"
        );
        for _ in 0..5 {
            cx.simulate_keystrokes("down");
            cx.run_until_parked();
            draw(cx);
        }
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(60)
        );
        assert!(cx.debug_bounds("row-60").is_some());
    }

    #[test]
    fn preview_layout_scales_card_to_image_aspect_ratio() {
        let wide = PreviewLayout::for_position(1920, 1080, 400.0, 100.0);
        assert!(wide.at_top);
        assert_eq!(wide.card_width, PREVIEW_MAX_CARD_WIDTH);
        assert_eq!(wide.image_height, 226.0);

        let tall = PreviewLayout::for_position(900, 1600, 100.0, 500.0);
        assert!(!tall.at_top);
        assert_eq!(tall.card_width, PREVIEW_MIN_CARD_WIDTH);
        assert_eq!(tall.image_height, PREVIEW_MAX_IMAGE_HEIGHT);

        let square = PreviewLayout::for_position(512, 512, 500.0, 500.0);
        assert!(square.at_top);
        assert_eq!(square.card_width, 358.0);
        assert_eq!(square.image_height, PREVIEW_MAX_IMAGE_HEIGHT);

        let unknown = PreviewLayout::for_position(0, 0, 500.0, 500.0);
        assert_eq!(unknown.card_width, PREVIEW_MAX_CARD_WIDTH);
        assert_eq!(unknown.image_height, 302.0);
    }

    #[test]
    fn preview_layout_shrinks_to_stay_clear_of_hovered_row() {
        let cramped = PreviewLayout::for_position(1920, 1080, 200.0, 100.0);
        assert!(cramped.at_top);
        assert_eq!(cramped.image_height, 120.0);
        assert_eq!(cramped.card_width, 231.0);
        let total_height = cramped.image_height
            + PREVIEW_CARD_CHROME_HEIGHT
            + PREVIEW_RING_EXTENT
            + PREVIEW_MARGIN
            + PREVIEW_ROW_GAP;
        assert!(total_height <= 200.0);

        let strip = PreviewLayout::for_position(4000, 200, 400.0, 400.0);
        assert_eq!(strip.card_width, PREVIEW_MAX_CARD_WIDTH);
        assert_eq!(strip.image_height, PREVIEW_MIN_IMAGE_HEIGHT);
    }

    #[test]
    fn text_preview_layout_fits_side_space_and_marks_clipping() {
        let layout = TextPreviewLayout::for_content(10, false, 400.0, 100.0);
        assert!(layout.at_top);
        assert_eq!(layout.card_width, TEXT_PREVIEW_CARD_WIDTH);
        assert_eq!(layout.body_height, 10.0 * TEXT_PREVIEW_LINE_HEIGHT);
        assert!(!layout.clipped);

        let tall = TextPreviewLayout::for_content(30, false, 100.0, 500.0);
        assert!(!tall.at_top);
        assert_eq!(tall.body_height, TEXT_PREVIEW_MAX_BODY_HEIGHT);
        assert!(tall.clipped);

        let cramped = TextPreviewLayout::for_content(4, false, 0.0, 100.0);
        assert!(!cramped.at_top);
        assert_eq!(cramped.body_height, TEXT_PREVIEW_LINE_HEIGHT);
        assert!(cramped.clipped);

        let excerpt_truncated = TextPreviewLayout::for_content(2, true, 400.0, 0.0);
        assert!(excerpt_truncated.at_top);
        assert_eq!(
            excerpt_truncated.body_height,
            2.0 * TEXT_PREVIEW_LINE_HEIGHT
        );
        assert!(excerpt_truncated.clipped);
    }

    #[gpui::test]
    fn panel_hover_long_text_shows_preview_without_covering_row(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        let long = (1..=12)
            .map(|index| format!("line {index}: 一段需要悬停才能看完整的长文本内容"))
            .collect::<Vec<_>>()
            .join("\n");
        view.update(cx, |view, cx| {
            view.on_items_loaded(
                vec![text_item(2, "short", false), text_item(1, &long, false)],
                cx,
            );
        });
        draw(cx);
        draw(cx);

        let short_row = cx.debug_bounds("row-2").expect("short row");
        cx.simulate_mouse_move(short_row.center(), None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
        assert!(
            cx.debug_bounds("text-preview-overlay").is_none(),
            "short text rows must not show a hover preview card"
        );

        let row = cx.debug_bounds("row-1").expect("long text row bounds");
        cx.simulate_mouse_move(row.center(), None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
        let card = cx
            .debug_bounds("text-preview-overlay")
            .expect("text preview overlay");
        let row_after = cx
            .debug_bounds("row-1")
            .expect("long text row bounds after hover");
        assert!(
            card.size.width >= px(TEXT_PREVIEW_CARD_WIDTH),
            "text preview card should use the wide card layout, got {:?}",
            card.size
        );
        assert!(
            !card.intersects(&row_after),
            "text preview {card:?} must not cover hovered row {row_after:?}"
        );

        let short_row = cx.debug_bounds("row-2").expect("short row after hover");
        cx.simulate_mouse_move(short_row.center(), None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);
        assert!(
            cx.debug_bounds("text-preview-overlay").is_none(),
            "hover preview must clear when leaving the long text row"
        );
    }

    #[gpui::test]
    fn panel_hover_image_preview_uses_larger_card_without_covering_row(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        let mut wide = image_item(1, false);
        wide.width = 1920;
        wide.height = 1080;
        let mut items = vec![wide, text_item(2, "plain text", false)];
        for id in 3..=20 {
            items.push(text_item(id, &format!("item {id}"), false));
        }
        view.update(cx, |view, cx| view.on_items_loaded(items, cx));
        draw(cx);
        draw(cx);

        let row = cx.debug_bounds("row-1").expect("image row bounds");
        cx.simulate_mouse_move(row.center(), None, Modifiers::default());
        cx.run_until_parked();
        draw(cx);

        let card = cx.debug_bounds("preview-overlay").expect("preview overlay");
        let row_after = cx
            .debug_bounds("row-1")
            .expect("image row bounds after hover");
        assert!(
            card.size.width >= px(PREVIEW_MAX_CARD_WIDTH),
            "preview card should use the enlarged width, got {:?}",
            card.size
        );
        assert!(
            !card.intersects(&row_after),
            "preview {card:?} must not cover hovered row {row_after:?}"
        );
    }

    #[gpui::test]
    fn panel_wheel_scroll_uses_uniform_row_heights(cx: &mut TestAppContext) {
        let (_harness, deps) = Harness::new(true);
        let (view, cx) = open_panel(cx, deps);
        let items: Vec<ItemView> = (1..=60)
            .map(|i| text_item(i, &format!("item {i}"), false))
            .collect();
        view.update(cx, |view, cx| {
            view.on_items_loaded(items, cx);
        });
        draw(cx);
        draw(cx);
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(px(100.), px(200.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2500.))),
            modifiers: Default::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        draw(cx);
        draw(cx);
        assert!(
            cx.debug_bounds("row-60").is_some(),
            "wheel scroll should reach the last row"
        );
        assert!(
            cx.debug_bounds("row-1").is_none(),
            "wheel scroll should move past the first row"
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.state.selected_id()),
            Some(1),
            "wheel scrolling must not move the keyboard selection"
        );
    }

    #[test]
    fn settings_binding_helpers_parse_serialize_and_format_shortcuts() {
        let parsed = parse_settings_bindings(&[
            " kitty | <Shift><Control>v ".to_owned(),
            "xterm|<Shift><Insert>".to_owned(),
            "  ".to_owned(),
        ]);
        assert_eq!(
            parsed,
            vec![
                SettingsBinding {
                    wm_class: "kitty".to_owned(),
                    accelerator: "<Shift><Control>v".to_owned(),
                },
                SettingsBinding {
                    wm_class: "xterm".to_owned(),
                    accelerator: "<Shift><Insert>".to_owned(),
                },
            ]
        );
        assert_eq!(
            serialize_settings_bindings(&parsed),
            vec!["kitty|<Shift><Control>v", "xterm|<Shift><Insert>"]
        );
        assert_eq!(friendly_accelerator("<Control>v"), "Ctrl+V");
        assert_eq!(friendly_accelerator("<Shift><Control>v"), "Shift+Ctrl+V");
        assert_eq!(friendly_accelerator("<Shift><Insert>"), "Shift+Insert");
        assert_eq!(friendly_accelerator("<Super><Alt>1"), "Super+Alt+1");
        assert_eq!(friendly_accelerator("not-a-key"), "not-a-key");
        assert_eq!(friendly_accelerator(""), "");
    }

    #[test]
    fn shortcut_from_key_maps_supported_combos_and_rejects_invalid() {
        assert_eq!(
            shortcut_from_key("v", Modifiers::control()),
            ShortcutCapture::Captured("<Control>v".to_owned())
        );
        assert_eq!(
            shortcut_from_key(
                "V",
                Modifiers {
                    shift: true,
                    control: true,
                    ..Default::default()
                }
            ),
            ShortcutCapture::Captured("<Shift><Control>v".to_owned())
        );
        assert_eq!(
            shortcut_from_key("Insert", Modifiers::shift()),
            ShortcutCapture::Captured("<Shift><Insert>".to_owned())
        );
        assert_eq!(
            shortcut_from_key("Escape", Modifiers::default()),
            ShortcutCapture::Cancel
        );
        assert_eq!(
            shortcut_from_key("control", Modifiers::control()),
            ShortcutCapture::Pending
        );
        assert!(matches!(
            shortcut_from_key("a", Modifiers::default()),
            ShortcutCapture::Message(_)
        ));
        assert!(matches!(
            shortcut_from_key("f5", Modifiers::control()),
            ShortcutCapture::Message(_)
        ));
    }

    #[gpui::test]
    fn panel_settings_loads_toggles_and_saves_config(cx: &mut TestAppContext) {
        let (_harness, mut deps) = Harness::new(true);
        let (handle, ext_rx) = test_extension_handle();
        deps.extension = handle;
        let (view, cx) = open_panel(cx, deps);
        draw(cx);

        click_center(cx, "open-settings");
        draw(cx);
        assert!(cx.debug_bounds("settings-overlay").is_some());
        assert!(cx.debug_bounds("settings-loading").is_some());
        let load_request = match ext_rx.try_recv().expect("load config task") {
            ExtensionTask::LoadAutoPasteConfig { request_id } => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };

        view.update(cx, |view, cx| {
            view.on_config_loaded(
                load_request,
                Ok(AutoPasteConfig {
                    auto_paste: true,
                    default_paste_keybinding: "<Control>v".to_owned(),
                    paste_keybindings: vec!["kitty|<Shift><Control>v".to_owned()],
                }),
                cx,
            );
        });
        draw(cx);
        assert!(cx.debug_bounds("settings-auto-paste").is_some());
        view.update(cx, |view, _| {
            assert_eq!(view.settings_default_accelerator, "<Control>v");
            assert_eq!(
                view.settings_bindings,
                vec![SettingsBinding {
                    wm_class: "kitty".to_owned(),
                    accelerator: "<Shift><Control>v".to_owned(),
                }]
            );
            assert!(view.settings_auto_paste);
        });

        click_center(cx, "settings-auto-paste");
        view.update(cx, |view, _| assert!(!view.settings_auto_paste));
        click_center(cx, "settings-default-recorder");
        draw(cx);
        cx.simulate_keystrokes("shift-ctrl-v");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_default_accelerator, "<Shift><Control>v");
            assert_eq!(view.settings_capture, None);
        });

        click_center(cx, "settings-new-shortcut");
        draw(cx);
        cx.simulate_keystrokes("shift-insert");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_new_accelerator, "<Shift><Insert>");
            assert_eq!(view.settings_capture, None);
        });
        view.update(cx, |view, cx| {
            view.settings_new_class_input
                .update(cx, |input, cx| input.set_text("xterm", cx));
        });
        click_center(cx, "settings-add-binding");
        draw(cx);
        view.update(cx, |view, _| {
            assert_eq!(view.settings_bindings.len(), 2);
            assert_eq!(view.settings_bindings[1].wm_class, "xterm");
            assert_eq!(view.settings_bindings[1].accelerator, "<Shift><Insert>");
        });
        click_center(cx, "save-settings");
        let save_request = match ext_rx.try_recv().expect("save config task") {
            ExtensionTask::SaveAutoPasteConfig { request_id, config } => {
                assert!(!config.auto_paste);
                assert_eq!(config.default_paste_keybinding, "<Shift><Control>v");
                assert_eq!(
                    config.paste_keybindings,
                    vec!["kitty|<Shift><Control>v", "xterm|<Shift><Insert>"]
                );
                request_id
            }
            _ => panic!("expected SaveAutoPasteConfig"),
        };
        assert!(view.read_with(cx, |view, _| view.settings_saving));

        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_config_saved(save_request, Ok(()), window, cx);
            });
        });
        cx.run_until_parked();
        draw(cx);
        assert!(!view.read_with(cx, |view, _| view.settings_open));
        assert!(cx.debug_bounds("settings-overlay").is_none());
        assert_eq!(toast_text(cx, &view).as_deref(), Some("配置已保存"));
    }

    #[gpui::test]
    fn panel_settings_offline_disables_and_escape_closes_only_overlay(cx: &mut TestAppContext) {
        let (harness, mut deps) = Harness::new(false);
        let (handle, ext_rx) = test_extension_handle();
        deps.extension = handle;
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(7, "hello", false)], cx);
        });
        draw(cx);

        click_center(cx, "open-settings");
        draw(cx);
        assert!(cx.debug_bounds("settings-offline").is_some());
        assert!(
            ext_rx.try_recv().is_err(),
            "offline must not query extension"
        );
        assert!(cx.debug_bounds("save-settings").is_none());

        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes("delete");
        assert!(
            harness.core_rx.try_recv().is_err(),
            "list shortcuts must be suppressed while settings are open"
        );

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!view.read_with(cx, |view, _| view.settings_open));
        assert_eq!(cx.windows().len(), 1, "first escape closes only overlay");

        draw(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.windows().is_empty(), "second escape closes panel");
    }

    #[gpui::test]
    fn panel_settings_load_error_retries_and_save_error_keeps_draft(cx: &mut TestAppContext) {
        let (_harness, mut deps) = Harness::new(true);
        let (handle, ext_rx) = test_extension_handle();
        deps.extension = handle;
        let (view, cx) = open_panel(cx, deps);
        draw(cx);

        click_center(cx, "open-settings");
        let _load_request = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        view.update(cx, |view, cx| {
            view.on_config_loaded(_load_request, Err(ConfigError::Offline), cx);
        });
        cx.run_until_parked();
        draw(cx);
        assert!(cx.debug_bounds("settings-error").is_some());
        assert!(!view.read_with(cx, |view, _| view.settings_loaded));

        click_center(cx, "retry-settings");
        let retry_request = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        view.update(cx, |view, cx| {
            view.on_config_loaded(
                retry_request,
                Ok(AutoPasteConfig {
                    auto_paste: true,
                    default_paste_keybinding: "<Control>v".to_owned(),
                    paste_keybindings: Vec::new(),
                }),
                cx,
            );
        });
        cx.run_until_parked();
        draw(cx);
        click_center(cx, "settings-auto-paste");
        click_center(cx, "save-settings");
        let save_request = match ext_rx.try_recv() {
            Ok(ExtensionTask::SaveAutoPasteConfig { request_id, .. }) => request_id,
            _ => panic!("expected SaveAutoPasteConfig"),
        };
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_config_saved(save_request, Err(ConfigError::InvalidShortcut), window, cx);
            });
        });
        cx.run_until_parked();
        draw(cx);
        assert!(view.read_with(cx, |view, _| view.settings_open));
        assert_eq!(
            view.read_with(cx, |view, _| view.settings_error.clone()),
            Some("快捷键格式无效".to_owned())
        );
        assert!(!view.read_with(cx, |view, _| view.settings_auto_paste));
        assert!(cx.debug_bounds("settings-error").is_some());
    }

    #[gpui::test]
    fn panel_settings_shortcut_capture_rejects_invalid_and_esc_cancels(cx: &mut TestAppContext) {
        let (_harness, mut deps) = Harness::new(true);
        let (handle, ext_rx) = test_extension_handle();
        deps.extension = handle;
        let (view, cx) = open_panel(cx, deps);
        draw(cx);
        click_center(cx, "open-settings");
        let load_request = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        view.update(cx, |view, cx| {
            view.on_config_loaded(
                load_request,
                Ok(AutoPasteConfig {
                    auto_paste: true,
                    default_paste_keybinding: "<Control>v".to_owned(),
                    paste_keybindings: vec!["kitty|<Shift><Control>v".to_owned()],
                }),
                cx,
            );
        });
        cx.run_until_parked();
        draw(cx);

        // Bare key is rejected and capture stays active.
        click_center(cx, "settings-default-recorder");
        draw(cx);
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_capture, Some(SettingsCapture::Default));
            assert!(
                view.settings_error
                    .as_deref()
                    .is_some_and(|message| message.contains("需包含修饰键"))
            );
            assert_eq!(view.settings_default_accelerator, "<Control>v");
        });
        draw(cx);
        cx.simulate_keystrokes("ctrl-f5");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_capture, Some(SettingsCapture::Default));
            assert!(
                view.settings_error
                    .as_deref()
                    .is_some_and(|message| message.contains("仅支持字母"))
            );
        });

        // First Escape cancels capture only; overlay stays open.
        draw(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_capture, None);
            assert!(view.settings_open);
            assert!(view.settings_error.is_none());
        });

        // Recording updates an existing binding and deleting removes it.
        click_center(cx, "binding-shortcut-0");
        draw(cx);
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.settings_bindings[0].accelerator, "<Control>v");
        });
        draw(cx);
        click_center(cx, "binding-delete-0");
        view.update(cx, |view, _| assert!(view.settings_bindings.is_empty()));
    }

    #[gpui::test]
    fn panel_settings_overlay_blocks_click_through_and_ignores_stale_results(
        cx: &mut TestAppContext,
    ) {
        let (harness, mut deps) = Harness::new(true);
        let (handle, ext_rx) = test_extension_handle();
        deps.extension = handle;
        let (view, cx) = open_panel(cx, deps);
        view.update(cx, |view, cx| {
            view.on_items_loaded(vec![text_item(7, "hello", false)], cx);
        });
        draw(cx);
        draw(cx);
        let delete_bounds = cx.debug_bounds("delete-7").expect("delete button bounds");
        let close_bounds = cx.debug_bounds("close-panel").expect("close button bounds");

        click_center(cx, "open-settings");
        let first_load = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        draw(cx);
        cx.simulate_click(delete_bounds.center(), Modifiers::default());
        cx.simulate_click(close_bounds.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(
            harness.core_rx.try_recv().is_err(),
            "overlay must block clicks reaching underlying delete/close controls"
        );
        assert!(view.read_with(cx, |view, _| view.settings_open));
        assert_eq!(cx.windows().len(), 1);

        // Close and reopen: the previous load request result must be ignored.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        click_center(cx, "open-settings");
        let second_load = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        assert_ne!(first_load, second_load);
        view.update(cx, |view, cx| {
            view.on_config_loaded(
                first_load,
                Ok(AutoPasteConfig {
                    auto_paste: false,
                    default_paste_keybinding: "<Shift><Insert>".to_owned(),
                    paste_keybindings: Vec::new(),
                }),
                cx,
            );
        });
        assert!(
            view.read_with(cx, |view, _| view.settings_loading),
            "stale load result must be ignored"
        );
        view.update(cx, |view, cx| {
            view.on_config_loaded(
                second_load,
                Ok(AutoPasteConfig {
                    auto_paste: true,
                    default_paste_keybinding: "<Control>v".to_owned(),
                    paste_keybindings: Vec::new(),
                }),
                cx,
            );
        });
        assert!(view.read_with(cx, |view, _| view.settings_loaded));

        // A stale save result from a closed overlay must not close or mutate the next session.
        draw(cx);
        click_center(cx, "save-settings");
        let old_save = match ext_rx.try_recv() {
            Ok(ExtensionTask::SaveAutoPasteConfig { request_id, .. }) => request_id,
            _ => panic!("expected SaveAutoPasteConfig"),
        };
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        click_center(cx, "open-settings");
        let new_load = match ext_rx.try_recv() {
            Ok(ExtensionTask::LoadAutoPasteConfig { request_id }) => request_id,
            _ => panic!("expected LoadAutoPasteConfig"),
        };
        draw(cx);
        view.update(cx, |view, cx| {
            view.on_config_loaded(
                new_load,
                Ok(AutoPasteConfig {
                    auto_paste: true,
                    default_paste_keybinding: "<Control>v".to_owned(),
                    paste_keybindings: Vec::new(),
                }),
                cx,
            );
        });
        draw(cx);
        cx.update(|window, app| {
            view.update(app, |view, cx| {
                view.on_config_saved(old_save, Ok(()), window, cx);
            });
        });
        assert!(
            view.read_with(cx, |view, _| view.settings_open),
            "stale save result must not close the reopened overlay"
        );
    }
}
