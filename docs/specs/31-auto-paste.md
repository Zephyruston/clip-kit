# 31-auto-paste: 自动粘贴与焦点校验

Status: stable v1 · Owner: clip-kit · Depends on: [10-data-model.md](10-data-model.md)、[11-runtime-core.md](11-runtime-core.md)、[12-gnome-integration.md](12-gnome-integration.md)、[30-ui.md](30-ui.md)

## 1. Purpose

在现有“选中条目 → 扩展写回剪贴板 → 面板关闭 → 用户手动 `Ctrl+V`”链路之上，增加可配置的**自动粘贴**：
用户点击条目、按 `Enter` 或 `Alt+1..9` 后，先把内容写入系统剪贴板，再将先前焦点窗口恢复并确认焦点，
最后通过 GNOME Shell 扩展进程内的 Clutter 虚拟键盘注入粘贴快捷键，把内容插入目标应用当前光标/选区位置。

本规格拥有：目标窗口跟踪、焦点校验、粘贴快捷键解析与注入、自动粘贴的取消/回退语义、相关 schema 配置。
不拥有：历史存储、面板布局/搜索、剪贴板捕获与写回实现本身。

真实会话探针已验证（2026-12-30）：GNOME Shell 51 可通过
`global.stage.context.get_backend().get_default_seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE)`
创建虚拟键盘，并用 evdev keycode 的 `notify_key(GLib.get_monotonic_time(), keycode, state)` 向焦点窗口发送 `Ctrl+V`；
测试输入框成功收到合成标记文本。正式实现不能假设“注入一定会到达”，必须每步校验焦点和取消条件。

## 2. 用户可见行为与验收条件

- `auto-paste` 开启时：
  - Given 用户在目标应用输入框有焦点，When 打开面板并点击一条文本/图片，Then 剪贴板写入该项，面板关闭，
    目标应用光标/选区处收到粘贴；历史不新增、不重排。
  - 当目标窗口已关闭、焦点被第三个窗口抢走、扩展 disable、剪贴板在待粘贴期间被外部改写、或快捷键解析失败时，
    **不注入按键**；剪贴板保持已写入内容，行为退化为现有“需手动 `Ctrl+V`”。
- `auto-paste` 关闭时：行为与 M0 完全一致（写回剪贴板、关闭面板、手动 `Ctrl+V`）。
- 面板写回失败时：保持面板打开并显示现有失败 toast，绝不触发自动粘贴。
- 按应用配置粘贴快捷键：未知应用使用默认 `<Control>v`；终端类可通过 `WM_CLASS` 配置
  `<Shift><Control>v` / `<Shift><Insert>`（见 §5.1）。
- 日志只记录事件、`write_id`、结果/原因枚举，不记录剪贴板内容、窗口标题、搜索词或原始错误消息。

## 3. 架构边界

```text
┌──────────────────────────── GNOME Shell 进程（clip-kit@local）────────────────────────────┐
│  focus-window 信号 ─▶ 目标窗口跟踪（仅记录非 clip-kit 的正常窗口）                          │
│        │                                                                                  │
│  SetClipboard 成功 ─▶ 写回剪贴板 + pending_write（自回写抑制）                             │
│        │                                                                                  │
│        └─ auto-paste 开启且目标有效 ─▶ 自动粘贴协调器                                     │
│                 │                                                                          │
│                 ├─ 恢复目标窗口焦点（Main.activateWindow / win.activate）                  │
│                 ├─ 等待 focus-window 确认 == target（有界超时）                           │
│                 ├─ 等待焦点/剪贴板稳定（短延时）                                           │
│                 ├─ 再次确认 focus == target（同步检查，不跨 await）                        │
│                 ├─ 选择 accelerator（WM_CLASS 映射 → 默认快捷键）                         │
│                 └─ Clutter.VirtualInputDevice.notify_key() 注入粘贴快捷键                 │
│                        │                                                                  │
│                        └─ 失败/取消只写 debug 元信息，不阻塞 Shell 主线程                  │
└───────────────────────────────────────────────────────────────────────────────────────────┘
          ▲                                                      ▲
          │ SetClipboard(mime,size,path,write_id)                │ UI 写回协调/160ms 关闭
┌─────────┴──────────────────────────────────────────────────────┴────────────┐
│ clip-kit 进程（GPUI + worker + D-Bus bridge）                               │
│  现有写回流程与 WriteGuard 保持不变；扩展写回成功后自行完成自动粘贴协调   │
└────────────────────────────────────────────────────────────────────────────┘
```

**协议边界：** 自动粘贴核心不新增 D-Bus 方法、不修改 `SetClipboard` 签名；配置 GUI 所需的
`GetAutoPasteConfig` / `SetAutoPasteConfig` 与协议 v2 见 §5.1 与 12 §3.8。自动粘贴是扩展在 `SetClipboard`
成功后的内部 best-effort 行为；App 侧无需知道其结果。若未来需要把失败反馈给 UI，再另立协议版本，不在本规格范围。

## 4. 关键时序

```text
用户点击条目
  │
  ▼ App/UI ── WriteBack(id) ──▶ worker 读 Content + 登记 WriteGuard
  │                                 │ spool 文件
  │                                 ▼
  └─ ExtensionWorker ── SetClipboard(mime,size,path,write_id) ──▶ 扩展
                                                                   │
                                              O_NOFOLLOW 读取 + set_content
                                                                   │
                                              记录 pending_write（自写回抑制）
                                                                   │
                                              返回 true ───────────┤
                                                                   │ (auto-paste 开启)
                                                                   ▼
                                              记录 pendingPaste{write_id, target, deadline}
                                              清除 pendingPaste 的旧 generation
                                                                   │
                                              延时/下一代：恢复 target 焦点
                                                                   │
                                              等待 focus-window == target（≤ 300ms）
                                                                   │
                                              焦点稳定等待（约 120ms）
                                                                   │
                                              再次同步校验 focus == target
                                                                   │
                                              取虚拟键盘 → notify_key 发送快捷键
                                                                   │
                                              完成：仅记录 ok/reason 元信息
```

同时，App 在收到 `SetClipboard=true` 后继续现有的 160ms 关闭流程；扩展恢复目标焦点也会触发面板失焦自动关闭。
两条关闭路径都不得在注入前把焦点留在面板上；注入前若 `global.display.focus_window` 不是目标窗口，立即取消。
真实会话探针曾观察到：注入前焦点回到用户原有 `kitty` 窗口时，注入内容未送达测试窗口；因此“焦点仍在目标窗口”
是硬性前置条件，而不是尽力检查。

## 5. 组件设计

### 5.1 扩展 schema 配置

在 `extension/clip-kit@local/schemas/org.gnome.shell.extensions.clip-kit.gschema.xml` 增加：

| key | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auto-paste` | `b` | `true` | 是否启用自动粘贴；`false` 完全恢复 M0 手动 `Ctrl+V` 行为 |
| `default-paste-keybinding` | `s` | `'<Control>v'` | 未匹配 `WM_CLASS` 时使用的粘贴快捷键（加速器格式） |
| `paste-keybindings` | `as` | 见下 | 每行 `WM_CLASS|accelerator`；匹配窗口的 class 或 instance（大小写不敏感） |

默认 `paste-keybindings` 示例：常见终端使用 `Shift+Ctrl+V` 或 `Shift+Insert`，具体键名在实现时按实际
`WM_CLASS` 校准；至少包含：

```text
kitty|<Shift><Control>v
Alacritty|<Shift><Control>v
org.gnome.Terminal|<Shift><Control>v
org.gnome.Ptyxis|<Shift><Control>v
xterm|<Shift><Insert>
```

- 支持 modifier：`<Control>`/`<Ctrl>`/`<Primary>` → `KEY_LEFTCTRL(29)`、`<Shift>` → `KEY_LEFTSHIFT(42)`、
  `<Alt>`/`<Mod1>` → `KEY_LEFTALT(56)`、`<Super>`/`<Meta>` → `KEY_LEFTMETA(125)`。
- 支持主键：ASCII 字母/数字按 US 物理键位映射（`a`=30 … `v`=47）与 `Insert(110)`；其他字符/多字符键返回
  “不可解析”并跳过自动粘贴（不猜测布局、不逐字符合成文本）。
- 解析失败或空 accelerator：不得抛异常到 Shell 主循环；记录 `reason=invalid_shortcut`，回退手动粘贴。
- 配置由扩展 schema 承载，用户可在 clip-kit GUI 面板的「配置」浮层内直接切换 `auto-paste`，并通过**按键录制**
  编辑 `default-paste-keybinding` 与按应用 `WM_CLASS|accelerator` 规则（默认快捷键录制框 + 按应用列表逐行重录/
  删除/新增，见 30 §3）；App 通过扩展新增的配置 D-Bus 方法 `GetAutoPasteConfig` / `SetAutoPasteConfig`
  （协议 v2，见 12 §3.8）读写，不直接访问 GSettings/dconf。仍可使用
  `gsettings --schemadir ... set ...` 覆盖；浮层打开时读取当前值，保存时由扩展校验——默认快捷键无法解析
  记 `invalid_shortcut`，任一条 `WM_CLASS|accelerator` 为空/缺 `|`/快捷键无法解析记 `invalid_bindings`，
  校验失败不写入 schema，浮层显示错误并保留草稿；保存成功 toast `配置已保存`。扩展离线时浮层显示不可用提示、
  不允许保存；加载/保存失败只显示固定中文错误（不回显原始错误消息或配置内容到日志）。
- 录制仅支持修饰键（Ctrl/Shift/Alt/Super）加 ASCII 字母/数字/`Insert`，且至少包含一个修饰键；功能键/鼠标侧键
  等不支持按键用于录入时提示固定错误。GUI 内修改全局唤起快捷键 `toggle-panel` 不在本规格范围（仍由
  GNOME 设置/安装脚本管理，schema 默认 `Super+V`）。

### 5.2 目标窗口跟踪

扩展维护 `this._lastFocusTarget = { win, id, wmClass } | null`：

- `notify::focus-window` 触发时读取 `global.display.focus_window`：
  - 空、clip-kit 面板窗口（`wm_class`/`wm_class_instance` 为 `org.clipkit.ClipKit` 或窗口等于面板）不更新；
  - 其他窗口记录对象引用及稳定标识（优先窗口 id；回退对象身份）；锁定器/桌面/无窗口时不更新。
- `ActivatePanel` 在激活面板**之前**再显式捕获一次当前非面板焦点窗口，避免面板打开后丢失目标。
- 目标窗口在注入前必须通过校验：
  1. 目标存在且未销毁（不访问已 dispose 的 wrapper；通过 `global.get_window_actors()` 中的 `meta_window`
     匹配当前存活窗口）；
  2. 目标不是 clip-kit 面板，且 `wm_class`/`instance` 不是 `org.clipkit.ClipKit`；
  3. 目标未被最小化（避免后台最小化窗口被意外激活/粘贴；不满足则取消）；
  4. 当前焦点不是面板或未知窗口。
- 窗口标题不写入任何日志（标题可能含用户内容）。

### 5.3 虚拟键盘与注入

- 虚拟设备**惰性创建**：首次真正需要注入时调用
  `global.stage.context.get_backend().get_default_seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE)`；
  创建失败/seat 不可用仅在 debug 日志记录 `reason=device_unavailable`，不影响捕获、写回与手动粘贴。
- 使用 `Clutter.VirtualInputDevice.notify_key(time_us, evdev_keycode, state)`，每次调用使用新的
  `GLib.get_monotonic_time()` 时间戳；不使用 `notify_keyval`（受当前键盘布局影响）。
- 发送顺序：按加速器顺序按 modifiers 的 PRESSED → 主键 PRESSED → 主键 RELEASED → 反序 modifiers RELEASED；
  每个按键前不跨事件循环 `await`，避免检查后焦点再次被抢占。
- 不合成文本/Unicode 字符；不调用 `wl-copy`/`wl-paste`/`ydotool`/`wtype`/uinput。
- `disable()`：清除自动粘贴定时器、递增 generation、丢弃 pending 状态与虚拟设备引用（不做 `run_dispose`），
  禁止在 disable 后继续注入。

### 5.4 自动粘贴协调器

待粘贴状态：`{ write_id, generation, target, deadline, timers[] }`。

1. `SetClipboard` 成功设置剪贴板后、返回 `true` 前（或同一 tick 内）若 `auto-paste` 为真且存在有效目标，
   建立 pending 并安排在约 30ms 后启动（若不存在目标则直接不建立 pending，返回 true，行为同 M0）。
2. 开始协调：若焦点不在目标（仍在面板/其他窗口），执行
   `global.stage.set_key_focus(null)` 后调用 `Main.activateWindow(target)`（或 `target.activate(...)`）；
   不重复激活已聚焦窗口。
3. 等待焦点确认：监听 `focus-window` + 有界超时（建议 300ms）；只有 `global.display.focus_window` 与目标
   匹配才进入下一步。超时或焦点落到其他窗口 → 取消（`focus_mismatch`），绝不注入。
4. 确认后等待约 120ms 让应用完成焦点切换/输入上下文稳定；再次同步检查焦点仍为目标；同时确认剪贴板仍是
   本次写入（见 §5.5）。
5. 读取 `auto-paste` 和 `paste-keybindings`，解析 accelerator，创建/复用虚拟键盘并发送按键。
6. 完成、失败或取消后清理全部定时器与 pending；日志只输出 `event="auto_paste" write_id=... ok=true|false
   reason=...` 元信息。

**取消条件（任一满足立即放弃）：**

- `disable()` 或扩展重新加载；
- 新的 `SetClipboard` 覆盖 pending（`write_id` 不匹配或 generation 变化）；
- 面板重新打开 / `ActivatePanel` 新请求；
- 目标窗口关闭、最小化、变成 clip-kit 面板或无法激活；
- 等待焦点超时或焦点变为非目标窗口；
- 待粘贴期间发生**非本次写回**的剪贴板 `owner-changed`（外部复制导致内容已被替换）；
- 配置读取失败、快捷键无法解析、虚拟设备不可用、注入抛异常。

### 5.5 与现有剪贴板/自回环/WireGuard 的关系

- `SetClipboard` 仍设置 `pending_write = { write_id, mime, size, deadline: now+3s }`；自动粘贴只读取剪贴板，
  不改变 selection owner，不产生新的捕获条目。
- 需要区分“本次写回导致的 owner-changed”和“待粘贴期间外部复制导致的 owner-changed”：
  扩展在设置剪贴板时记录本次写回的期望标记；首个匹配的 owner-changed 继续走现有 `hint_write_id` 逻辑；
  若待粘贴尚未完成又收到其他 owner-changed，取消 pending，避免把新内容误粘贴到目标窗口。
- App 侧 `WriteGuard`、写回取消/超时、160ms 关闭、toast 与历史不变性均保持现状；自动粘贴不写入历史、
  不改变条目顺序、不清空/恢复用户剪贴板（粘贴后剪贴板仍为所选条目，便于再次手动粘贴）。
- 写回失败/拒绝/超时：扩展不建立 pending；App 保持面板打开并显示现有错误。

## 6. 不变量

1. **只有焦点校验通过才注入**：任何 `notify_key` 调用前，`global.display.focus_window` 必须是记录的目标窗口，
   且不是面板；失败时零按键事件。
2. **不向错误窗口注入**：目标缺失、销毁、最小化或焦点转移时放弃；自动粘贴绝不尝试“粘到当前任意窗口”。
3. **不新增历史/不重排**：自动粘贴不改变剪贴板 owner，不触发额外 Capture；`pending_write`/WriteGuard 语义保持。
4. **可关闭**：`auto-paste=false` 时扩展不创建虚拟设备、不恢复焦点、不注入；行为与 M0 一致。
5. **资源释放**：disable、取消、完成、异常都清理定时器、pending 状态和引用；无残留 spool/定时器/设备泄漏。
6. **隐私**：日志/通知不含剪贴板文本、窗口标题、搜索词或原始异常消息；仅枚举原因与 `write_id`。
7. **不阻塞 Shell**：所有等待通过 GLib 定时器/信号异步进行，不在 Shell 主线程 sleep/阻塞 D-Bus。

## 7. 失败语义

| 场景 | 行为 |
| --- | --- |
| `auto-paste=false` | 仅写回剪贴板、关闭面板，用户手动粘贴 |
| 面板写回失败/超时/取消 | 保持面板与现有错误 toast，不执行自动粘贴 |
| 无历史焦点目标/目标已关闭 | 剪贴板已写入，跳过自动粘贴（`no_target`），无按键注入 |
| 焦点保持面板/被第三窗口抢走 | 取消（`focus_mismatch`），无按键注入，回退手动粘贴 |
| 目标最小化 | 取消（`target_minimized`），不强制拉起 |
| 快捷键配置无法解析 | 取消（`invalid_shortcut`），回退手动粘贴 |
| Clutter seat/虚拟键盘不可用 | 取消（`device_unavailable`），不影响捕获/写回/手动粘贴 |
| 待粘贴期间外部复制 | 取消（`clipboard_changed`），避免粘贴错误内容 |
| 扩展 disable / 新写回覆盖 | 取消并清理，无延迟注入 |
| 终端 `WM_CLASS` 未配置 | 使用默认 `<Control>v`；可能不符合终端行为，由用户配置修正（文档说明） |

## 8. 安全与隐私

- 输入注入仅限固定快捷键组合，不接受剪贴板内容作为按键输入；不引入 root/udev/uinput/portal 权限。
- 扩展属于 Shell 进程内受信组件；仍以最小权限原则实现：仅在用户主动选择条目且 `auto-paste` 开启时尝试注入。
- 目标窗口校验使用合成/存活窗口对象与 `WM_CLASS`，禁止日志记录窗口标题（可能含隐私）。
- `auto-paste` 可关闭；失败默认静默回退剪贴板，不改变历史数据或写入额外敏感信息。
- 与现有 `70-security.md` 边界一致：不新增网络、外部进程或持久化状态。

## 9. 测试与验收

### 9.1 自动化（可本地/CI）

- 纯函数测试（GJS 或提取 JS helper）：accelerator 解析（modifier 别名、字母/数字/Insert、非法输入、默认值）、
  `WM_CLASS` 匹配（class/instance、大小写、未匹配回退）、keycode 映射。
- schema/安装脚本测试：`test-install-gnome.sh` 断言新 schema key 存在且默认值正确（`auto-paste`、
  `default-paste-keybinding`、`paste-keybindings`）。
- 隔离 headless GNOME 测试：`auto-paste=false` 时现有全部用例保持通过；`auto-paste=true` 时无目标/焦点不匹配
  路径只记录跳过且不崩溃、不注入（headless 无真实 keyboard seat，无法断言按键送达）。
- Rust 现有测试保持通过；写回/WriteGuard/面板关闭测试不回归。
- 真实会话 Demo（必须，headless 不能替代）：
  1. 普通文本输入框（如文本编辑器/kitty 配置后）：点击条目/Enter/Alt+数字后内容直接出现在光标处，
     剪贴板仍为该项，历史不新增不重排；
  2. 终端：按 `WM_CLASS` 配置 `Shift+Ctrl+V` 成功；
  3. `auto-paste=false`：恢复手动 `Ctrl+V`；
  4. 目标窗口关闭/焦点被其他窗口抢走：不注入、无错误粘贴；
  5. 自动粘贴期间外部复制：不注入新内容；
  6. 写回失败：面板不关闭、toast 正常、无注入；
  7. 日志无剪贴板文本/窗口标题；扩展 disable 后无延迟注入；
  8. 图片条目粘贴到支持图片粘贴的目标（不支持目标退回手动）。

### 9.2 验证证据与文档同步

实现完成后同步：`12-gnome-integration.md` §3（schema/自动粘贴/失败语义）、`30-ui.md` §5（选中行为与提示）、
`70-security.md`（输入注入边界）、`72-testing-strategy.md`（真机清单）、`10-data-model.md` §5（写回时序说明）、
`99-key-decisions.md` D20、`README.md`（使用/配置）、`docs/ai/context.md`、交付看板/模块证据（如建立新模块）。

## 10. 实施拆分（建议）

1. **Phase 1 — 扩展基础**：schema 三键与默认值；accelerator 解析/keycode 映射；目标窗口跟踪；
2. **Phase 2 — 自动粘贴协调**：SetClipboard 成功后 pending/延迟/焦点恢复校验/虚拟键盘注入/取消清理与日志；
3. **Phase 3 — 测试与文档**：安装脚本/schema 断言、headless 回退用例、真实会话 Demo、文档与决策同步。

## 11. 跨引用

- 写回/协议/自回环：[10-data-model.md §5/§6](10-data-model.md)、[12-gnome-integration.md §3.3](12-gnome-integration.md)
- UI 选中与关闭：[30-ui.md §5/§6](30-ui.md)
- 安全与测试：[70-security.md](70-security.md)、[72-testing-strategy.md](72-testing-strategy.md)
- 决策：[99-key-decisions.md D7/D20](99-key-decisions.md)
- 真实会话验证证据（2026-12-30）：虚拟键盘 `Ctrl+V` 成功向测试输入框注入合成标记；焦点丢失时取消。
