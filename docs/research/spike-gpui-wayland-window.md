# Spike: GPUI 0.3 在 GNOME 51.2 Wayland 下的窗口、焦点、字体与 IME 行为

Status: Done · Owner: clip-kit · Date: 2026-12-19 · Outcome: **PASS-with-caveat**

## Question

在 Fedora 45 / GNOME Shell 51.2 / Wayland（1920×1080，scale 1，fcitx5 运行中）上，`gpui 0.3.0` + `gpui_platform 0.3.0` 能否承载 clip-kit 面板所需的全部窗口行为：无边框透明面板、中文字体、fcitx5 IME、按需开/关窗口、全局键盘导航与失焦自动关闭？如果不行，后续规格必须改为 X11/Xwayland 或更换 UI 方案。

## Method

- 可运行产物：`/tmp/clip-kit-spikes/gpui-wayland/`（spike 独立 crate，不进入仓库），依赖
  `gpui = "0.3.0"`、`gpui_platform = { version = "0.3.0", features = ["wayland", "x11"] }`、
  `futures = "0.3"`、`unicode-segmentation = "1"`；rustc/cargo 1.100.1。
- 输入控件基于 GPUI 自带 `examples/input.rs` 的 `EntityInputHandler` 实现（支持 IME preedit）。
- 窗口选项：440×620、`titlebar: None`、`WindowBackgroundAppearance::Transparent`、
  `WindowDecorations::Client`、`app_id: Some("org.clipkit.ClipKit")`、`WindowKind::Normal`。
- 应用以 `QuitMode::Explicit` 常驻，启动时不建窗口；通过 Unix socket 收 `toggle/open/close/quit` 命令，
  用 `cx.open_window` / `window.remove_window` 按需开关窗口。
- 测试驱动：`cua-kit`（隔离 `app launch`、截图、键鼠注入、日志）与 `Read` 工具目检截图；
  Wayland 协议消息用 `WAYLAND_DEBUG=1` 捕获。
- 构建注意：debug target 约 5 GB，初始放在 `/tmp`（tmpfs 7.7 G）会耗尽空间；改用
  `CARGO_TARGET_DIR=$HOME/.cache/clip-kit-spikes-target`。离线解析缺 `wasm_thread v0.3.3`，需在线拉取一次。

## Findings

1. ✅ **Wayland 原生后端可用**：默认选中 Wayland（`WAYLAND_DISPLAY=wayland-0`），wgpu 通过 Mesa EGL 渲染。
   `WAYLAND_DEBUG=1` 记录到 `xdg_toplevel#32.set_app_id("org.clipkit.ClipKit")`、`configure(440, 620, array[4])`
   （`array[4]` 为 activated 状态），以及 `zwp_text_input_manager_v3.get_text_input`。
2. ✅ **无边框透明圆角面板正常**：`titlebar: None` + `Client` decorations 在 GNOME 下没有标题栏/系统边框；
   窗口 440×620 居中显示。`rgba(0x18181cf5)` 透明度符合预期（叠在白色对话框上采样像素 `(32,32,36)`，
   约 `0.96*24 + 0.04*245`）；spike 运行期间用 `cua-kit screenshot` + 目检确认（截图仅存于 `/tmp`，验证后已清理）。
3. ✅ **中文字体开箱可用**：未额外注册字体，`剪贴板历史`、`你好`、`图片 800×600` 等均正常渲染（系统 CJK 字体回退生效）。
4. ✅ **fcitx5 中文 IME 可用**：`fcitx5-remote -o` 激活后输入 `nihao`，GPUI 回调依次收到
   `replace_and_mark_text_in_range`（`marked=Some(0..1)` → `Some(0..6)`），截图显示下划线 preedit 与候选框；
   空格后收到 `replace_text_in_range("你好")`，最终内容为 `你好`。证据见 `app.log` 的 `[input] mark ...` / `[input] replace ...`。
5. ✅ **粘贴路径可用**：`cua-kit type " 你好"`（测试工具内部走 `wl-copy` + `Ctrl+V`，仅作测试驱动）验证了
   GPUI `read_from_clipboard()` 通过 Wayland data offer 读到外部剪贴板并插入 `你好`；生产实现不依赖 `wl-copy`/`wl-paste`。
6. ✅ **无窗口常驻 + 按需开窗可用**：`QuitMode::Explicit` 下关闭最后一个窗口后进程仍在，
   `on_window_closed; remaining_windows=0`；再次发起 `open`/`toggle` 能重新开窗。
   实测开窗延迟：进程冷启动后首次 722 ms（含 wgpu/字体初始化）；后续 160–330 ms；`on_next_frame` 回调 1–4 ms。
7. ✅ **键盘动作分发**：搜索框聚焦时，`Escape`、`Up`、`Down` 仍能冒泡到根视图的 `on_action`
   （日志 `action ClosePanel` / `MoveUp` / `MoveDown`），`Escape` 能调用 `window.remove_window()`。
8. ✅ **失焦事件与自动关闭**：`cx.observe_window_activation(window, ...)` 收到 `active=true/false`；
   打开 zenity 窗口触发 `active=false` 后 `focus lost -> remove window` 生效。
9. ✅ **焦点获取**：从后台 IPC `toggle` 打开的新 GPUI 窗口在真实会话中获得 `active=true`
   （即使先前焦点在 zenity 上）；GNOME 对新映射 toplevel 授予了焦点。但这不替代扩展的 `activate()` 兜底。
10. ⚠ **stale `WindowHandle` 陷阱**：用户按 `Escape` 关闭窗口后，应用侧若仍保留旧 `WindowHandle`，
    下一次 `toggle` 会误走“关闭”分支。需在 `on_window_closed` 清理状态，或先 `handle.update(...).is_ok()` 探测。
11. ⚠ **失焦关闭需要 debounce**：`cua-kit type` 的非 ASCII 路径（`wl-copy` + `Ctrl+V`）期间 GPUI 会短暂收到
    `active=false` 后立刻 `active=true`；若在首个 `false` 立即关窗，窗口会被误关。生产实现需延迟（如 150–250 ms）
    并在到期时复查 `window.is_window_active()`。
12. ⚠ **替代写回不可行**：GPUI Wayland `write_to_clipboard` 要求窗口有键盘/指针焦点且带 serial
    （`gpui_platform_linux 0.3.0`：`src/linux/wayland/client.rs:1484-1507` 仅在 focused window 存在且
    有 selection serial 时 `set_selection`）；生产实现的所有剪贴板读写只走 GNOME Shell 扩展（用户 2026-12-19 决策：完全脱离 `wl-copy`/`wl-paste`，无回退）。

## Decision

**GO-with-amendments**：clip-kit 使用原生 Wayland GPUI 作为主面板，不强制 X11。规格必须采用以下规则：

- 应用以 `QuitMode::Explicit` 常驻；窗口按需 `open_window` / `remove_window`，不依赖 GPUI 不存在的 `set_visible`。
- 窗口统一为无边框透明圆角面板（`titlebar: None` + `Client` decorations + `Transparent` + 固定 `app_id`）。
- 搜索框基于 `EntityInputHandler` 自建（含 preedit/marked range 与 Ctrl+V 粘贴），不复用外部组件库。
- 失焦关闭采用 debounce + 复查；窗口关闭事件必须清理应用侧的窗口句柄/状态。
- 启动到首次可交互有约 0.7 s 冷开销；后续每次开窗约 0.16–0.33 s，作为 M0 性能基线记录。
- 写回不经 GPUI clipboard API；生产二进制和扩展不调用 `wl-copy`/`wl-paste`，所有剪贴板读写统一走 GNOME 扩展。

## Risks identified

- **真实物理键盘**（`Super+Shift+V`）与真实用户手动 IME 交互未在真实会话用物理按键验证；`cua-kit` 注入覆盖了键、粘贴、IME preedit（其非 ASCII 输入内部使用 `wl-copy` 属于测试工具行为，不是 clip-kit 依赖）。
- **多显示器 / 非 1.0 缩放** 本机无法验证（`cua-kit` 仅支持单屏 scale 1.0）；后续需手工验证。
- **首次开窗延迟** 约 0.7 s，若后续体验不可接受，可再评估预热窗口或优化渲染初始化；当前不预先设计。
- **CI 系统依赖**：GPUI Linux 构建需要 Wayland/X11/xkbcommon 等开发库；GitHub Ubuntu runner 默认环境是否齐全尚未验证，需在 Phase 1 补 CI 依赖并实测。