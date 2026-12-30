# 旧项目 clip-board 文档蒸馏

Status: Done · Owner: clip-kit · Date: 2026-12-20

本文把旧项目 `clip-board` 扩展方案分支中的文档提炼为可独立阅读的结论与经验，供旧仓库删除后继续参考。
覆盖来源：

- `feat/gnome-shell-extension-option1`（`3c3013c`）：GNOME Shell 轻量捕获扩展 PoC 与验证指南。
- `feat/gnome-shell-extension-ui-option2`（`9e3bfd0`）：原生 GNOME Shell 面板 + 无头 Rust 数据服务 PoC、验证指南与 E2E 实操清单。

旧项目的原始路径、安装命令与脚本不在此复述；clip-kit 的架构决策以 `docs/adr/` 和 `docs/specs/` 为准。
本文仅保留事实、踩坑与可复用做法。

## 1. GNOME Wayland 剪贴板机制（最关键的事实）

### mutter 不提供后台剪贴板监听协议

- 本机 Fedora 45 / GNOME Shell 51.2 / mutter 51.2 的 Wayland registry 只有 `wl_data_device_manager v3`、
  `wl_seat v10`、`zwp_primary_selection_device_manager_v1 v1`，**没有** `ext_data_control_manager_v1`
  或 `zwlr_data_control_manager_v1`。
- mutter 源码 `wayland_protocols` 列表与 `src/wayland/` 目录均无 data-control；mutter issue #524
  （Support wlr-data-control）2019 年提出后很快关闭，官方立场是剪贴板敏感，不向普通后台客户端开放监控协议。
- 影响链：`clipkit` → `wl-clipboard-rs 0.9.5` → 仅支持 `ext-data-control` / `wlr-data-control` →
  `MissingProtocol` → 在 GNOME 上回退 X11。其 X11 writer 会调用 `set_selection_owner`，不可用于 GNOME 写回。
- KDE/KWin、Hyprland、wlroots 系（Sway 等）、COSMIC、niri 实现了 data-control；问题仅限 GNOME 的协议取舍。
- GNOME 官方可用的后台路径是 **GNOME Shell 扩展**（`Meta.Selection` / `St.Clipboard`）；
  RemoteDesktop/InputCapture portal 的剪贴板接口需要会话授权，不适合常驻历史管理器。

### 早期 XFixes 路线的结论与坑

- 无焦点 Wayland 客户端**收不到**剪贴板变更广播，`wl-paste --watch` 失效。
- 第三方持有 X11 `CLIPBOARD` 所有权会破坏 mutter 的 X11↔Wayland 桥，导致**全系统**粘贴/截图失效；
  因此 XFixes 路线绝不能调用 `SetSelectionOwner`。
- 可行的只读捕获方式：XFIXES `SelectSelectionInput` 监听 `CLIPBOARD`，按需 `ConvertSelection` 读取，
  支持 ICCCM INCR 大图分块；mutter 桥会把 Wayland 应用的复制同步为 X11 侧所有权变化。
- XFixes 不可用时回退 350 ms 低频轮询。
- 旧项目写回走系统 `wl-copy`（mutter 接受无焦点客户端经普通 data-device 协议设置剪贴板）；
  clip-kit 已决策彻底移除 `wl-copy`/`wl-paste`，全部走扩展。

### 旧项目记录的已知限制

- 面板窗口位置在 Wayland 下不能由客户端自定位；旧 eframe 窗口通常由 GNOME 居中。
- 只处理文本与 `image/png`、`image/jpeg`；`text/html`、文件 URI 列表不入库。
- 复制源应用退出后 GNOME 会清空系统剪贴板，只能从历史写回。
- 需要真实 X11 时间戳的路径依赖 property 往返；mutter 桥拒绝 `CurrentTime`。
- 自动粘贴需 `ydotool` + `/dev/uinput` uaccess 规则与一次性 root 配置，旧项目未启用；
  clip-kit M0 也是非目标。

## 2. 旧项目架构演进

| 阶段 | UI | 捕获 | 写回 | 数据 |
| ---- | -- | ---- | ---- | ---- |
| `main` | Rust eframe 浮窗 | Xwayland + XFixes（轮询兜底） | `wl-copy` | Rust daemon + SQLite |
| 方案一 | Rust eframe 浮窗 | GNOME Shell 扩展（`Meta.Selection` + `St.Clipboard`） | 扩展 `St.Clipboard.set_content`，失败回退 `wl-copy` | Rust daemon + SQLite |
| 方案二（2A） | GNOME Shell 原生 St/Clutter 面板 | 同方案一 | 扩展写回（面板只调 daemon 的 D-Bus `Restore`） | Rust `--headless` daemon + SQLite，D-Bus 暴露数据服务 |

两条扩展路线最终都采用：**扩展负责系统集成，Rust 负责数据与业务逻辑**。clip-kit 进一步把数据服务留在 Rust、
UI 独立为 GPUI 进程，避免把完整面板 UI 放进 `gnome-shell` 进程（旧记录约 1500 行 `panel.js`，版本耦合与
崩溃影响面大）。

### 方案一：扩展↔daemon 的 CB01 帧协议（历史实现）

- 捕获：每次 `owner-changed` 新建短连接，发送 `CB01 kind=1` 帧后关闭；帧为 `CB01 | kind | mime_len | data_len`
  （长度均大端 u32）加 MIME 与原始字节。
- 注册/写回：扩展启动时建立控制长连接发送 `kind=2` 注册帧；daemon 通过同一长连接发送 `kind=3` 写回帧，
  扩展调用 `St.Clipboard.set_content`。daemon 用 `Mutex<ext_writer>` 保存写回句柄。
- 连续复制用递增 generation 丢弃过期的异步 `get_content` 回调；回调内 `bytes.ref()` 保护 `GBytes` 生命周期。
- 扩展禁用/断开后 daemon 自动恢复 XFixes 捕获；扩展每 2 秒重连 daemon，daemon 重启后自动恢复在线。
- 自写回抑制：daemon 记录内容 SHA-256 的 3 秒窗口；回环捕获到达 `ingest` 时命中并忽略，不新增、不置顶。
- MIME 优先级：`image/png` > `image/jpeg`；`text/plain;charset=utf-8` > `text/plain` > `UTF8_STRING` > `TEXT`。
- 大小上限与 daemon 一致：文本 1,000,000 字节、图片 30,000,000 字节。
- 日志只记录 MIME、字节数、字符数、条目 id 等元信息，不记录剪贴板内容；GJS 侧 UI/事件/异步回调均有 try/catch，
  异常只写 console，不抛到 Shell 主循环。

### 方案二：无头数据服务 + 原生 Shell 面板（历史实现）

- Rust daemon `--headless` 不初始化 eframe/winit/X11 窗口，复用 SQLite/images、扩展捕获与写回、XFixes 回退；
  `--no-setup` 供隔离测试跳过自启动/setup。
- D-Bus 服务：总线/对象/接口均为 `org.clipboard.ClipBoard`（对象 `/org/clipboard/ClipBoard`），方法：

| 方法 | 签名 | 说明 |
| ---- | ---- | ---- |
| `List` | `(u) -> (s)` | 最多 500 条 JSON；字段 `id/kind/text/image_path/thumb_path/width/height/size/created_at/pinned` |
| `Restore` | `(x) -> (b)` | 读取内容并异步写回 |
| `Pin` | `(xb) -> (b)` | 设置/取消置顶并通知 UI 版本变化 |
| `Delete` | `(x) -> (b)` | 删除单条并清理图片文件 |
| `Clear` | `() -> (u)` | 清空未置顶条目，返回删除数量，保留 pinned |

- `List` 只返回图片/320px 缩略图的**绝对路径**，不让 D-Bus 传 30 MB 原图；扩展用
  `St.TextureCache.load_file_async()` 异步加载并用 LRU 80 缓存已解码 `Clutter.Content`。
- 原生面板关键实现：`Main.pushModal(backdrop, { actionMode: Shell.ActionMode.POPUP })` 获取模态 grab；
  点击遮罩、Esc、关闭按钮、`notify::key-focus`、`notify::focus-window`、进入 Overview 自动关闭；
  搜索 80 ms 防抖；文本按内容、图片按 `W×H` 匹配；使用 Shell 主题样式类（`popup-menu-content`、
  `popup-menu-item`、`search-entry`），样式表只定义布局/间距/选中态，字体用 Shell 主题，缩放取
  `St.ThemeContext.scale_factor` / `get_resource_scale()`；面板尺寸
  `min(440, 监视器宽-40) × min(620, 监视器高-80)`。
- 虚拟列表：只为可视窗口 + 上下各 3 行 overscan 创建 St actor，上下用 `Clutter.Actor` 占位撑总高度；
  500 条时 `visibleRows=18`，避免一次创建上千 actor 卡住 Shell 主线程。
- 面板 Enter/Alt+数字/点击行只调用 D-Bus `Restore(id)`，不直接 `St.Clipboard.set_content()`；
  写回统一由 daemon 协调，避免两侧各自写回造成回环。
- 热键：schema 位于扩展目录 `schemas/` 并 `glib-compile-schemas --strict` 编译；`Main.wm.addKeybinding`
  的 actionMode 为 `NORMAL | OVERVIEW`，实测 `_allowedKeybindings['toggle-panel'] = 3`。
- 热键冲突：无头 setup 不再注册旧 gsettings 自定义快捷键，只对旧绑定告警；安装脚本默认只打印冲突警告，
  只有显式 `--disable-legacy-hotkey` 才清空旧 binding（保留条目便于恢复）；旧 gsettings 绑定不会被自动修改。

## 3. 可复用的工程经验与陷阱

1. **schema 位置**：必须放在扩展目录 `schemas/` 并编译，放扩展根目录会让 `this.getSettings()` 抛错。
2. **GNOME Shell 51 API**：`global.display.get_window_actors` 不存在，必须用 `global.get_window_actors()`，
   经 `actor.meta_window` 取 `Meta.Window`；GPUI 窗口的 `get_wm_class()` 可稳定匹配 app_id。
3. **隔离测试必须在 `dbus-run-session` 外层设置临时 `XDG_*`，且 `gsettings`/`dconf` 只能在隔离 session 内执行**：
   只给 Python 子进程设置会让总线上激活的 `dconf-service` 继承真实环境并写入真实 dconf；旧项目首次调试曾误改真实
   `enabled-extensions`。**2026-12-30 clip-kit 扩展虚拟输入 spike 再次踩中该坑**：在 `dbus-run-session` 外执行
   `gsettings set org.gnome.shell enabled-extensions ...`，即使脚本已导出临时 `XDG_CONFIG_HOME`，客户端仍通过真实
   session bus 写入真实 dconf，覆盖了用户全部扩展启用列表；随后已恢复，但属于严重事故。
   任何 GNOME 相关测试/spike 前后必须校验真实 `~/.config/dconf/user` 哈希与真实 `enabled-extensions` 未变化；
   无法验证隔离时禁止运行，误改后必须立即恢复并向用户报告。
4. **隔离 headless Shell 夹具**：`dbus-run-session` + 临时 XDG + `gnome-shell --wayland --headless
   --virtual-monitor 1280x800`；从日志解析隔离 Xwayland 显示号与临时 `.mutter-Xwaylandauth.*`；
   文本用 `xsel`、图片用 Gtk4 X11 客户端注入/读取；临时数据目录放测试驱动扩展（不进入仓库）调用
   `togglePanel()` 并注入合成按键事件；使用 debug 二进制。
5. **headless 环境边界**：没有键盘 seat，无法验证真实物理热键，`wl-copy` 会以退出码 1 失败；
   `org.gnome.Shell.Screenshot` 返回 `Screenshot is not allowed`，无法截图目检。真实物理按键、
   真实失焦、多屏/HiDPI、视觉主题与重登流程必须留真实会话验收。
6. **验证清单写法**：每步写“操作 / 正确现象 / 不对时看”；区分“隔离已实测”与“仍需真实会话验证”；
   日志与数据库断言并列；保留回滚步骤。
7. **性能参考（旧 PoC，1280×800 虚拟显示器）**：500 条列表 `applyMs=7.22`，20 次可见窗口重绘平均
   `5.02 ms`，30 次滚动重绘平均 `6.21 ms`，End/Home 滚动稳定且可见行 ≤30；可作虚拟列表性能量级参照，
   不是 clip-kit 的指标承诺。
8. **常见故障诊断**：
   - Shell 日志每约 2 秒重复 `connected to daemon` 但复制不入库：daemon 仍是旧二进制，不理解新协议帧，
     造成反复重连；核对二进制哈希并重启。
   - 扩展 State 非 ACTIVE 或旧名字/旧 Version：当前 Shell 仍加载旧扩展，更新扩展目录后需注销重登；
     同时确认 `metadata.json` 的 `shell-version` 含当前版本、`enabled-extensions` 含 UUID、schema 已编译。
   - 写回后历史新增/置顶异常：检查自写回抑制窗口与扩展写回路径是否绕过了统一协调。
   - `Super+V` 无反应：检查扩展 keybinding 是否注册、旧自定义快捷键是否占用、daemon/扩展是否在线。
9. **旧方案二隔离验证覆盖（18 项主 E2E + 交互补充 + 4 项 setup/热键冲突）**：无头启动/扩展加载/keybinding、
   文本捕获/去重/顺序、面板尺寸/grab、键盘导航、搜索/防抖/无结果、类型过滤、Esc/按钮/失焦关闭、
   图片捕获/缩略图、图片尺寸搜索、文本/图片写回与自写回抑制、置顶/取消/删除、两步清空/保留置顶/
   3 秒确认超时、禁用扩展回退 XFixes、重新启用、daemon 重启约 2 秒重连、500 条虚拟化性能、
   Shell 日志无 `JS ERROR`/`Gjs-CRITICAL`/`Gjs-WARNING`、daemon 无 panic；交互补充覆盖 ★/删除点击与
   `Alt+2` 快选（行整体点击在隔离环境受 Clutter.Event 构造限制，仍需真实会话确认）。
10. **方案二当时未验证项**：真实物理热键、真实失焦、扩展禁用时真实会话 `wl-copy` 回退、视觉/主题/HiDPI、
    30MB 图片与 1MB 文本边界、多显示器（仅 `primaryMonitor`，`monitors-changed` 重定位未实测）、
    真实注销重登流程、默认 eframe 兼容模式。clip-kit 已在自身 M0 真机 Demo 覆盖其中大部分，
    多屏/HiDPI 仍是环境限制项。

## 4. 与 clip-kit 当前实现的差异（避免混淆）

- clip-kit 面板是独立 GPUI 进程，不是 GNOME Shell 原生 UI；扩展只做系统集成、窗口激活/定位与剪贴板读写。
- clip-kit 无 `wl-copy`/`wl-paste` 回退：扩展离线时暂停捕获、写回明确失败并提示。
- clip-kit 扩展↔app 控制面走 session D-Bus，大负载走私有 runtime spool 文件，不再使用 CB01 Unix socket 帧。
- clip-kit 自写回抑制使用 `WriteGuard(write_id, hash, 3s)` + 扩展 `pending_write` hint，不是旧项目单一 hash 窗口。
- clip-kit 默认快捷键为 `Super+V`（旧项目为 `Super+Shift+V`）；数据目录为 `~/.local/share/clip-kit/`，
  不迁移旧数据、不修改旧扩展/配置。
- clip-kit 的隔离测试、真机 Demo 与门禁证据见 `docs/specs/72-testing-strategy.md` 与 `docs/delivery/`。