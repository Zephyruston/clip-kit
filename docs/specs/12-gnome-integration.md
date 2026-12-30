# 12-gnome-integration: GNOME Shell 扩展、D-Bus 与 spool 交接

Status: stable v1 · Owner: clip-kit · Depends on: [10-data-model.md](10-data-model.md)、[11-runtime-core.md](11-runtime-core.md)

## 1. Purpose

定义生产环境的 GNOME Shell 薄扩展与 app 之间的职责、协议传输、自启动/安装与失败语义。
**历史捕获、系统剪贴板写回与自回环抑制的唯一通道是扩展**（`St.Clipboard` / `Meta.Selection`）；不保留
`wl-copy`/`wl-paste` 回退。面板搜索框文本编辑快捷键（Ctrl+C/X/V）的口径见 `30-ui.md §4` 与 99 D15。

## 2. 组件边界

```text
GNOME Shell 进程（extension/clip-kit@local/）
  ├─ Meta.Selection owner-changed ─▶ St.Clipboard.get_mimetypes/get_content（异步+代际取消）
  │       └─ 写 spool 文件 ─▶ D-Bus Capture(mime,size,path,hint) ─┐
  ├─ Main.wm.addKeybinding('toggle-panel', Super+V) ─▶ D-Bus Toggle ─┤
  ├─ 顶栏 PanelMenu 托盘指示器（icons/clip-kit-symbolic.svg）左键 ─▶ D-Bus Toggle ─┤
  ├─ notify::focus-window ─▶ 记录最近非面板焦点目标窗口（供自动粘贴恢复/校验）      │
  ├─ D-Bus 服务 org.clipkit.ClipKit.Extension：SetClipboard / ActivatePanel / GetInfo
  │       ├─ SetClipboard：O_NOFOLLOW 打开 spool + fd 校验 + 异步分块读取 ─▶ St.Clipboard.set_content
  │       │       └─ 成功后（auto-paste 开启且目标有效）协调自动粘贴：恢复目标焦点 →
  │       │          校验 focus == target → Clutter 虚拟键盘 notify_key 注入粘贴快捷键
  │       └─ ActivatePanel：激活前捕获当前非面板焦点窗口；global.get_window_actors() 按 wm_class==app_id 匹配
  │              └─ win.activate(global.get_current_time())；居中时 move_frame(true,x,y)
  └─ 所有回调 try/catch；不记录剪贴板内容/窗口标题；不阻塞 Shell 主线程
```

扩展**不**负责：历史存储、搜索/过滤、面板 UI、数据展示、配置界面。

## 3. 扩展实现要求

### 3.1 布局与安装位置

```text
extension/clip-kit@local/
├── metadata.json            # uuid=clip-kit@local, shell-version=["51"], settings-schema=org.gnome.shell.extensions.clip-kit
├── extension.js
├── autopaste.js             # 纯函数：accelerator/keycode 解析与 WM_CLASS 快捷键映射（可 GJS 单测）
├── icons/clip-kit-symbolic.svg  # 顶栏托盘图标
└── schemas/org.gnome.shell.extensions.clip-kit.gschema.xml  # toggle-panel / auto-paste / default-paste-keybinding / paste-keybindings
```

- schema 必须位于 `schemas/` 并通过 `glib-compile-schemas --strict` 编译（spike 实测：放根目录 `getSettings()` 抛错）。
- 安装位置：`~/.local/share/gnome-shell/extensions/clip-kit@local/`；安装脚本复制文件并编译 schema。
- GNOME 51.2 上必须使用 `global.get_window_actors()` 枚举窗口（`global.display.get_window_actors` 不存在，spike 实测）。

### 3.2 捕获

1. `enable()` 连接 `global.display.get_selection()` 的 `owner-changed`，仅响应
   `Meta.SelectionType.SELECTION_CLIPBOARD`。
2. 每次事件递增 `captureGeneration`；异步 `get_content` 回调检查 generation，过期丢弃。
3. MIME 选择优先级：`image/png` > `image/jpeg` > `text/plain;charset=utf-8` > `UTF8_STRING` > `text/plain`；
   只请求 UTF-8 兼容的文本目标（不请求旧式 `TEXT`）；文本统一规范化为 `text/plain;charset=utf-8`。
4. 若 `get_mimetypes` 含 `x-kde-passwordManagerHint`（密码管理器标记），跳过本次捕获（只记 debug 元信息）。
5. 大小上限与 `10-data-model.md` 一致（文本 1 MB、图片 30 MB）；超限/空内容丢弃并 debug 日志（只记 mime/size）。
6. 读取成功后写 spool 文件（见 §4），再异步调用 app `Capture`；写 spool 与发送阶段也校验
   `captureGeneration`，过期立即删除 spool 丢弃。app 返回 true 后由 app worker 消费并删除 spool；
   app 不在线、调用失败或返回 false 则扩展删除 spool 并静默丢弃（首次 debug 日志限流，不刷屏）。
7. 写回导致的 `owner-changed` 也走同一路径，携带 `hint_write_id`（见 `10-data-model.md §5`）。

### 3.3 写回

- `SetClipboard(mime, size, spool_path, write_id)`：校验 mime ∈ {`text/plain;charset=utf-8`, `image/png`, `image/jpeg`}、
  路径位于 spool 目录（canonical 路径、`s-*.bin`）、大小上限；每次请求有独立 `Gio.Cancellable` 与 4 s 超时
  （小于 app 5 s 客户端超时），登记到扩展 pending 请求集合，`disable()` 取消全部（对未完成调用立即回复 false）
  并清理定时器与 spool。
  `GLib.open(O_RDONLY|O_CLOEXEC|O_NOFOLLOW|O_NONBLOCK)` 打开 spool，经 `/proc/self/fd/<fd>` 校验普通文件、属主与大小 → 分块读取且总字节数严格等于 size → `St.Clipboard.get_default().set_content`；
  成功后记录 `pending_write = { write_id, mime, size, deadline: now+3s }`；无论成功/失败/超时/open 或元数据校验失败都删除 spool
  文件并返回布尔；失败/取消后禁止再写剪贴板或更新 pending_write。
- 写回成功后、返回 `true` 前，若 `auto-paste` 为真且存在有效的历史焦点目标，扩展在进程内安排自动粘贴
  （约 30 ms 后恢复目标窗口焦点、有界等待 `focus-window == target`、约 120 ms 稳定等待后同步复核焦点并注入
  粘贴快捷键，见 §3.7 与 [31-auto-paste.md](31-auto-paste.md)）。自动粘贴是扩展内部 best-effort 行为：
  不修改 `SetClipboard` 签名；配置 GUI 另增配置方法并把协议升级到 v2（§3.8），失败静默回退手动粘贴。
- 禁止调用任何外部进程（`wl-copy`/`wl-paste` 等）。

### 3.4 热键与唤起

- `enable()` 中 `Main.wm.addKeybinding('toggle-panel', settings, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
  Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW, cb)`；`disable()` 中 `removeKeybinding`。
- 回调：使用 `Gio.DBusCallFlags.NO_AUTO_START` 调用 app `org.clipkit.ClipKit.Toggle()`（异步，超时 2 s），
  不通过 D-Bus activation 自动拉起 app；失败时用 `Main.notify('clip-kit', '剪贴板服务未运行')`。
- App 收到 `Toggle` 后决定打开/关闭窗口；打开窗口后调用扩展 `ActivatePanel("org.clipkit.ClipKit", true)`。
- `ActivatePanel`：
  - 遍历 `global.get_window_actors()` 取 `meta_window`，匹配 `get_wm_class() == app_id`；
  - 调用 `win.activate(global.get_current_time())`；
  - 若 `center_on_focus_monitor`：基于最近一次非面板焦点窗口所在显示器（跟踪焦点窗口变化；无则当前焦点窗口/
    主显示器）工作区，用窗口 `get_frame_rect()` 尺寸计算居中坐标（双向 clamp 到工作区内），调用
    `win.move_frame(true, x, y)`，随后读取 `get_frame_rect()` 记录实际坐标（仅 `move_frame` 执行成功记
    `moved=true`）；若刚映射窗口的 frame rect 暂为 0×0，在回复前以约 30 ms 间隔有界重试（约 360 ms 内）
    直到 frame 可用；
  - 找不到窗口返回 false（App 不报错，保留 GNOME 默认居中）；日志仅输出 app_id/center_requested/moved/target/after。
  - M0 验证环境为单显示器；多显示器算法在真实会话演示时验证，失败时仅保留 activate 不阻塞唤起。

### 3.5 防御与清理

- 所有 signal、D-Bus 方法、异步回调体包 try/catch，异常只 `console.debug/warn` 元信息。
- `disable()`：销毁顶栏托盘指示器、断 signal、removeKeybinding、unregister D-Bus object、unown bus name、取消全部 pending 请求
  与其定时器、清理 spool 残留；不遗留半写 spool 文件。
- enable 时记录 `keybinding=<bool> allowed=<Main.wm._allowedKeybindings 值>` 元信息用于隔离测试验证。
- 日志仅 mime/size/ok/错误码等元信息；绝不记录文本/字节/spool 路径或 `e.message`（可能含路径）。

### 3.6 系统托盘图标

- `enable()` 在 GNOME 顶栏右侧 status area 添加原生 `PanelMenu.Button` 指示器（role `clip-kit@local`），
  图标使用扩展目录内 `icons/clip-kit-symbolic.svg`（`Gio.FileIcon` + `St.Icon` 16px；文件缺失时回退主题图标
  `edit-paste-symbolic`）；不依赖 AppIndicator/StatusNotifier 扩展。
- 左键点击调用 app `org.clipkit.ClipKit.Toggle()`，与 `Super+V` 共用同一 `_callAppToggle()` 路径
  （`NO_AUTO_START`、超时 2 s、失败时 `Main.notify('clip-kit', '剪贴板服务未运行')`）。
- 指示器创建失败仅记 debug 元信息，不影响捕获/写回/热键；`disable()` 销毁指示器并清理同名旧实例，
  重复 enable 不叠加图标；enable 日志增加 `[clip-kit] tray indicator ready` 供隔离测试断言。
- 更新扩展代码后需注销重登（GNOME Shell 会缓存已导入的扩展模块；仅 disable/enable 不会加载新代码）。

### 3.7 自动粘贴与焦点校验

权威规格：[31-auto-paste.md](31-auto-paste.md)。实现要点：

- schema 新增三键：`auto-paste`（`b`，默认 `true`，可关闭回退 M0 手动 `Ctrl+V`）、
  `default-paste-keybinding`（`s`，默认 `<Control>v`）、`paste-keybindings`（`as`，`WM_CLASS|accelerator`，
  默认含 `kitty`/`Alacritty`/`org.gnome.Terminal`/`org.gnome.Ptyxis` 的 `<Shift><Control>v` 与 `xterm` 的
  `<Shift><Insert>`）。匹配 class 或 instance 大小写不敏感；未匹配使用默认快捷键；解析失败/空值记
  `invalid_shortcut` 并回退手动粘贴。配置由扩展 schema 承载，可通过 GUI「配置」浮层（§3.8）或
  `gsettings --schemadir <扩展>/schemas set ...` 覆盖。
- 目标窗口跟踪：`notify::focus-window` 记录非面板、非桌面/锁屏的正常窗口（`win`/稳定 id/`wm_class`/`instance`）；
  `ActivatePanel` 在激活面板前再显式捕获一次当前非面板焦点。注入前必须下线校验目标仍存活于
  `global.get_window_actors()`、非面板、未最小化，且当前 `focus_window` 严格等于目标；目标标题绝不写日志。
- 协调器：待粘贴状态含 `write_id`、`generation`、`target`、定时器数组；约 30 ms 启动，未聚焦则
  `global.stage.set_key_focus(null)` + `Main.activateWindow(target)`，有界 300 ms 等待焦点确认，约 120 ms
  稳定等待后再次同步校验焦点与剪贴板状态，再用惰性创建的 Clutter 虚拟键盘
  （`create_virtual_device(KEYBOARD_DEVICE)` + `notify_key(monotonic_time, evdev_keycode, PRESSED/RELEASED)`，
  每次新时间戳）按 modifier pressed → key pressed/released → modifier reverse released 注入。仅支持
  `<Control>/<Ctrl>/<Primary>`、`<Shift>`、`<Alt>/<Mod1>`、`<Super>/<Meta>` 与 ASCII 字母/数字/`Insert`；
  不使用 `notify_keyval`，不逐字符合成文本，不引入 ydotool/uinput/portal。
- 取消条件：`disable()`/重载、新 `SetClipboard` 覆盖、`ActivatePanel` 重新打开面板、目标关闭/最小化/变成
  面板/无法激活、焦点超时或转移（`focus_mismatch`）、待粘贴期间外部 `owner-changed`（`clipboard_changed`）、
  读取配置/快捷键解析失败（`invalid_shortcut`）、seat/设备不可用（`device_unavailable`）、注入异常
  （`inject_failed`）。取消时保留已写回剪贴板并回退手动粘贴，绝不向错误窗口注入；`disable()` 清除全部定时器、
  递增 generation、丢弃 pending 与虚拟设备引用（不 `run_dispose`）。
- 自回环与日志：仍使用 `pending_write` 首匹配 `owner-changed` 走 `hint_write_id` 自写回抑制；待粘贴期间后续
  外部 `owner-changed` 取消 pending，避免误粘贴新内容。自动粘贴只读剪贴板，不改变 owner/历史/顺序。
  日志仅 `console.log('[clip-kit] auto_paste write_id=<n> ok=<bool> reason=<enum>')` 元信息，不含剪贴板内容、
  窗口标题/class、搜索词或原始异常消息。

### 3.8 配置 D-Bus 接口（协议 v2）

- `PROTOCOL_VERSION = 2`（App 与扩展同步升级）；旧协议扩展握手失败视为 offline，避免在未同步时调用配置方法。
- 扩展 D-Bus 接口新增两个方法：
  - `GetAutoPasteConfig() -> s`：返回 JSON `{"ok":true,"config":{"auto_paste":bool,"default_paste_keybinding":"...","paste_keybindings":["..."]}}`；
    读取 schema 抛错时返回 `{"ok":false,"error":"settings_read_failed"}`。
  - `SetAutoPasteConfig(auto_paste b, default_paste_keybinding s, paste_keybindings as) -> s`：先校验再写入；
    成功写入并 `Gio.Settings.sync()` 后返回 `{"ok":true,"error":""}`。校验规则：默认快捷键必须能被
    `autopaste.js` 的加速器解析器解析（否则 `ok=false,error="invalid_shortcut"`）；`paste-keybindings` 每项
    去掉首尾空白后必须形如 `WM_CLASS|accelerator`（类非空且 ≤128 字符、不含控制字符/`;`/`|`，快捷键可解析且
    ≤128 字符，否则 `ok=false,error="invalid_bindings"`），空白项被忽略，写入规范化后的列表；默认快捷键同样
    需 ≤128 字符；写入 API 返回 false 或抛错视为失败并尽力恢复旧值，返回 `error="settings_write_failed"`。
    校验失败不修改 schema。
- 配置接口只读写 schema 三键，不修改 `toggle-panel`；不新增持久化文件，不记录配置值/错误原文日志；App 不清空或
  重置历史。既有 `SetClipboard` / `ActivatePanel` / `GetInfo` 签名不变。
- App 侧通过扩展操作线程调用配置方法（与写回共用 D-Bus 客户端序列化边界，超时 5 s），UI 只接收加载/保存结果。

## 4. Spool 文件交接（替代大块 D-Bus payload）

- 目录：`$XDG_RUNTIME_DIR/clip-kit/spool/`，权限 `0700`；不得回退到 `/tmp`；扩展校验 `XDG_RUNTIME_DIR` 存在、
  `clip-kit` 与 `spool` 目录非 symlink、属主与 runtime 目录一致且模式 `0700`，不满足则拒绝捕获/写回；
  app 侧同样校验目录属主/模式/非 symlink。文件名匹配 `s-*.bin`（如 `s-<pid>-<counter>-<random>.bin` 或
  `s-<counter>-<uuid>.bin`；仅 ASCII 字母数字/`-`/`.`/`_`，不含内容信息），文件创建模式 `0600` 且 `O_EXCL`
  （GJS 使用 `FileCreateFlags.PRIVATE`）。
- 写入方（扩展捕获时或 app 写回时）完整写入后关闭文件再发 D-Bus 调用；读取方校验：
  路径必须是 spool 目录直接子文件、文件名匹配 `s-*.bin`、非 symlink（Rust `O_NOFOLLOW` + fstat；扩展
  `GLib.open(O_NOFOLLOW)` + `/proc/self/fd` 元数据校验 + 分块读取）、普通文件、属主为当前用户、大小与 D-Bus `size` 严格一致且 ≤ 上限；
  读取最多 `size` 字节并确认 EOF；完成后（成功或失败/校验失败/超时）都删除。
- 不使用 D-Bus 传大 `ay`；`size == 0` 或路径非法直接拒绝。
- 生命周期：任一方失败/超时都尽力清理自己的临时文件；App 启动与扩展 enable 时清理 spool 目录中超过 1 小时的残留。
- 选择理由与 Flatpak 后续适配见 `99-key-decisions.md D3`。

## 5. App 侧集成（bridge 模块）

- 启动 D-Bus 服务线程：申请 `org.clipkit.ClipKit` 时仅使用 `DoNotQueue`（不替换/不排队已有实例），已存在实例时
  返回 `AlreadyRunning`；监听 `org.clipkit.ClipKit.Extension` 的 owner 变化并调用 `GetInfo` 握手校验
  `protocol == 2` 后才发送 `ExtensionStatus { online: true }`；协议不匹配记录 warn（仅版本号）并报告 offline。
- `Capture`：D-Bus 线程只做参数/MIME/大小与 spool 元数据快速校验（路径、属主、普通文件、长度严格匹配），通过后
  投递 `CaptureFromSpool` 给 worker 并立即返回 bool；spool 文件读取、内容解码校验与删除、DB 写入都在 worker 线程
  完成并发送 `HistoryChanged`；读/校验失败记录 warn 元信息并删除 spool。
- `Toggle`：投递 UI 命令（打开/关闭面板）。
- 写回：UI 触发 `WriteBack(id)` → worker 读出 `Content` 并生成 `write_id`、登记 WriteGuard、写 spool 文件 →
  bridge 调扩展 `SetClipboard`（超时 5 s）→ 结果回传 UI。扩展不在线/失败：不写剪贴板、不关闭面板、显示错误提示。
- App 不调用 `wl-copy`/`wl-paste`；源码与依赖中不得包含对 `wl-copy`/`wl-paste` 的 `Command` 调用（测试中加
  PATH stub 断言）。

## 6. 安装、自启动与卸载

- 脚本 `scripts/install-gnome.sh`（用户级，无需 root，幂等）：
  1. 构建/定位 release 二进制（默认 `target/release/clip-kit`），安装到 `~/.local/bin/clip-kit`（`--binary` 可覆盖）。
  2. 复制 `extension/clip-kit@local/` 到 `~/.local/share/gnome-shell/extensions/clip-kit@local/`，执行
     `glib-compile-schemas --strict` 编译 `schemas/`。
  3. 写入/校正 `~/.config/autostart/clip-kit.desktop`（`Exec=/home/.../clip-kit`，`NoDisplay=true`，原子写文件）。
  4. 写入/校正 `~/.local/share/applications/org.clipkit.ClipKit.desktop`（`Name=clip-kit`、`Icon=org.clipkit.ClipKit`、
     `StartupWMClass=org.clipkit.ClipKit`、`NoDisplay=true`，`Icon=` 指向下一步安装的图标），并安装
     `assets/icons/org.clipkit.ClipKit.svg` 到 `~/.local/share/icons/hicolor/scalable/apps/`，并在可用时调用
     `gtk-update-icon-cache -f -t` 刷新用户 hicolor 缓存（缺失或失败仅告警）；桌面文件名与 Wayland `app_id`
     一致，供 GNOME Shell 在 overview / 切换器中解析应用名与图标。
  5. 将 `clip-kit@local` 加入 `org.gnome.shell enabled-extensions`（保留其它项、去重），移除 `disabled-extensions` 中同名项；
     gsettings 读取/解析/写入失败必须报错中止，绝不把读取失败当空列表覆盖用户配置。
  6. 冲突检测（只读告警，不修改他人配置）：检测已安装的 `clip-board@local` 扩展、旧 `clip-board` autostart
     文件或名称为 `ClipBoard` 的 gsettings 自定义快捷键占用 `<Super>v`，提示用户手动
     禁用/清空。
  7. 扩展先复制到临时目录并编译 schema 成功后原子替换旧目录；输出首次需注销重登加载扩展的提示；
     `--dry-run` 只打印将执行的动作、不写文件/设置（可选跳过二进制/工具存在性硬失败并告警）。
- M0 不安装 D-Bus activation service，避免扩展 `Toggle`/CLI 在 app 未运行时被 session bus 自动拉起；
  `clipkit` 常驻由 XDG autostart 负责，app 未运行时扩展按 §7 提示服务未运行。
- 卸载脚本参数 `--uninstall`：移除扩展目录、从 enabled-extensions 与 disabled-extensions 移除、移除 autostart
  以及 desktop entry 与图标；默认不删除 `~/.local/bin/clip-kit` 与数据目录（文档说明）。
- 安装脚本不触碰旧 `clip-board` 的 autostart 文件与数据。

## 7. 失败语义

| 场景 | 行为 |
| ---- | ---- |
| 扩展未安装/被禁用 | App 常驻；面板顶部显示“GNOME 扩展未连接，剪贴板记录已暂停”；捕获无来源；写回返回错误提示；顶栏无托盘图标 |
| 托盘指示器创建失败 | 仅 debug 日志；捕获/写回/热键照常；顶栏无图标 |
| 扩展与 app 协议版本不一致 | watcher 握手失败视为扩展不可用（online=false），日志 warn（仅版本号）；提示重新安装扩展并注销重登 |
| GUI 配置读取/保存失败 | 浮层显示固定错误文案（`读取配置失败` / `快捷键格式无效` / `按应用快捷键格式无效` / `保存配置失败` / `扩展未连接`），保留用户草稿，不修改 schema；写回/捕获继续按现有 schema 值运行 |
| 扩展 `Toggle` 时 app 未运行 | 扩展以 `NO_AUTO_START` 调用失败后 `Main.notify` 提示服务未运行；不自动拉起 |
| 重复启动 `clip-kit`/`--daemon` | 检测已有实例后记录 already_running 并退出 0；`clip-kit toggle` 转发 Toggle |
| 写回超时/失败 | 面板保持打开，toast 显示“写回失败”；不新增历史；清理 spool 与 WriteGuard；不建立自动粘贴 pending |
| 自动粘贴取消（无目标/焦点不匹配/最小化/外部复制/快捷键非法/设备不可用/disable 等） | 剪贴板保留已写回内容，不注入按键，静默回退手动粘贴；仅记 `auto_paste` 枚举元信息，不影响面板关闭与历史 |
| spool 文件缺失/大小不符/越界 | 拒绝请求，删除可疑文件，日志 warn（仅路径 basename/大小） |
| App 崩溃/重启 | 扩展检测 bus name 恢复后重新在线；丢弃孤立 spool 文件；未完成写回不重试 |

## 8. 跨引用

- 协议与数据：[10-data-model.md](10-data-model.md)
- 存储/worker：[11-runtime-core.md](11-runtime-core.md)
- 面板状态与提示：[30-ui.md](30-ui.md)
- 安全边界：[70-security.md](70-security.md)；测试夹具与真机清单：[72-testing-strategy.md](72-testing-strategy.md)