# Spike: GNOME Shell 薄扩展与 GPUI 窗口/剪贴板桥接

Status: Done · Owner: clip-kit · Date: 2026-12-19 · Outcome: **PASS-with-caveat**

## Question

在 GNOME Shell 51.2 上，一个薄扩展能否（1）注册全局快捷键；（2）按 `app_id` 找到并 `activate()` / `move_frame()` 外部 GPUI Wayland 窗口；（3）通过 `Meta.Selection`/`St.Clipboard` 捕获文本与图片并写回剪贴板；（4）通过 session D-Bus 对外提供控制接口？如果不行，GNOME 垂直切片的架构需要修改。

## Method

隔离的无头 GNOME Shell 实测（不触碰真实会话配置）：

```text
dbus-run-session（外层已设置临时 XDG_RUNTIME_DIR/CONFIG/DATA/CACHE）
 ├── gnome-shell --wayland --headless --virtual-monitor 1280x800
 │    └── 临时扩展 clipkit-spike@local（schema 位于扩展目录 schemas/）
 │         └── 导出 session D-Bus org.clipkit.SpikeExt @ /org/clipkit/SpikeExt
 ├── gpui-spike（来自 spike-gpui-wayland，WAYLAND_DISPLAY=wayland-0，
 │               app_id=org.clipkit.ClipKit，440×620）
 ├── zenity focus-test（第二窗口，用于焦点切换）
 └── python harness（Gio D-Bus 调用 + Xwayland xsel 注入/读取剪贴板）
```

- 产物：`/tmp/clip-kit-spikes/gnome-bridge/{extension,run_test.py}`。
- 临时 `enabled-extensions` 写入隔离的 dconf；校准后实测真实 `~/.config/dconf/user` 哈希与真实
  `org.gnome.shell enabled-extensions` 前后一致。
- 剪贴板注入/校验用 Xwayland `xsel`（测试夹具；headless Shell 无键盘 seat，`wl-copy` 返回 1；生产实现不使用 `wl-copy`/`wl-paste`）；图片路径用扩展
  `St.Clipboard.set_content(image/png)` 触发 `owner-changed` 后再 `get_content` 读回，校验字节一致。

## Findings

1. ✅ **扩展加载与 D-Bus 控制面可用**：隔离 headless Shell 中扩展启用，`Ping`、`ListWindows` 等方法可经
   `Gio.DBusConnection.call_sync` 调用。schema 必须放在扩展目录 `schemas/` 下并由 `glib-compile-schemas` 编译；
   放在扩展根目录会让 `this.getSettings()` 抛错（已实测踩坑）。
2. ✅ **全局快捷键注册成功**：`Main.wm.addKeybinding('toggle-panel', settings, IGNORE_AUTOREPEAT,
   Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW, cb)` 后 `Main.wm._allowedKeybindings['toggle-panel'] == 3`
   （NORMAL=1 | OVERVIEW=2），settings 值为 `['<Super><Shift>v']`。
3. ⚠ **GNOME Shell 51 窗口枚举 API**：`global.display.get_window_actors` 不存在
   （日志 `is not a function`）；必须用 `global.get_window_actors()`，返回的 actor 经
   `actor.meta_window` 取 `Meta.Window`。
4. ✅ **GPUI 窗口可被扩展识别**：GPUI app_id 在 GNOME 侧表现为
   `wm_class = 'org.clipkit.ClipKit'`、`wm_class_instance = 'org.clipkit.ClipKit'`，`title = null`，
   `window_type = 0`，`rect = {x: 420, y: 106, width: 440, height: 620}`（1280×800 虚拟屏）。
   扩展用 `get_wm_class()` 即可稳定匹配，不依赖窗口标题。
5. ✅ **扩展可激活并定位 GPUI 窗口**：
   - `win.activate(global.get_current_time())` 将焦点从 zenity 切到 GPUI 窗口（`GetFocus` 返回匹配）；
   - `win.move_frame(true, 100, 80)` 对 GPUI Wayland 窗口生效，随后 `get_frame_rect()` 变为 `{x:100,y:80,440,620}`。
   因此“焦点屏居中”方案有实现基础。
6. ✅ **捕获文本**：`global.display.get_selection().connect('owner-changed', ...)` +
   `St.Clipboard.get_mimetypes/get_content` 捕获到 Xwayland `xsel` 写入的中文文本
   `spike-capture-中文-123`（24 字节，base64 解码一致），事件驱动、无轮询。
7. ✅ **捕获图片**：通过扩展写入 8×8 PNG（75 字节）触发 `owner-changed` 后，`get_content(image/png)`
   读回字节与写入完全一致，MIME 识别为 `image/png`。
8. ✅ **扩展写回剪贴板**：`St.Clipboard.set_content(CLIPBOARD, 'text/plain;charset=utf-8', GLib.Bytes)`
   写回 `from-extension-你好`，Xwayland `xsel --clipboard --output` 读回一致；`get_mimetypes` 同步更新。
9. ⚠ **隔离测试必须在外层设置临时 XDG**：若只在 `dbus-run-session` 内部给 Python 子进程设置临时
   `XDG_CONFIG_HOME`，总线上激活的 `dconf-service` 会继承真实环境并写入真实 dconf。本次首次调试曾误改真实
   `enabled-extensions`，已按运行中 Shell 的 live 列表恢复（具体项略）；正确隔离后的复跑前后真实 dconf 哈希与
   `enabled-extensions` 均未变化。后续任何隔离测试必须在 `dbus-run-session` **外层**导出临时 XDG 变量。

## Decision

**GO-with-amendments**：采用“GPUI 主 UI + 轻量 GNOME Shell 扩展”的 GNOME 垂直切片架构。规格必须采用：

- 扩展先用 `global.get_window_actors()` 枚举窗口，以 `meta_window.get_wm_class() == app_id` 匹配 GPUI 面板；
- 唤起流程为 app 请求扩展 `activate()`；定位使用 `move_frame(true, x, y)` 计算焦点显示器居中；
- 扩展 schema 放在 `extension/schemas/` 并编译；快捷键默认 `<Super><Shift>v`，用 `Main.wm.addKeybinding` 注册；
- 扩展↔app 控制面使用 session D-Bus；所有剪贴板读写只走扩展（捕获 `St.Clipboard.get_content`、写回
  `St.Clipboard.set_content`），不保留 `wl-copy`/`wl-paste` 回退；扩展不可用时暂停捕获、写回明确报错（用户 2026-12-19 决策）；
- 隔离测试框架必须把临时 `XDG_*` 环境导出到 `dbus-run-session` 外层。

## Risks identified

- **真实会话物理热键未验证**：headless Shell 无键盘 seat，只验证了 keybinding 注册与回调绑定，没有真实按下
  `Super+Shift+V`。需要在实现阶段的真实会话 Demo 中由用户按键验收（本地安装扩展需要一次注销重登）。
- **真实会话重登加载扩展**：隔离环境每次新起 Shell 相当于首次加载；真实会话更新扩展后的重载/重登流程待手工验证。
- **多显示器/触顶/工作区/概览切换**：`move_frame` 只在单虚拟显示器验证；焦点屏居中需在真实多屏验证；进入 Overview 或锁屏时是否自动关闭未验证。
- **大图片与 D-Bus 传输**：本次只传递 75 字节 `ay`；`St.Clipboard.get_content` 读取 30 MB 图片、D-Bus `ay` 大消息 vs
  FD passing（`h`/memfd/pipe）尚未验证，是 spec 阶段需要定案并补 spike 的开放项。
- **自写回抑制**：本次只验证了写回与捕获各自可用，未验证“写回 → owner-changed → 捕获”在扩展侧按 `write_id` 精确抑制的协议。
- **密码管理器提示/敏感来源**：headless 无法覆盖真实应用的 `x-kde-passwordManagerHint` 等 MIME 提示，需在后续安全规格中定义并实测。