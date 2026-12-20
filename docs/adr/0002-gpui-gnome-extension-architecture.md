# ADR-0002：GPUI 主面板 + 轻量 GNOME Shell 扩展作为 GNOME 剪贴板架构

- 状态：Accepted
- 日期：2026-12-19
- 决策者：项目维护者

## 背景

- 目标形态：基于 GPUI 的本地桌面剪贴板历史应用，首先服务 Fedora/Ubuntu 默认的 GNOME Wayland 用户。
- 本机环境（GNOME Shell 51.2 / mutter 51.2 / Wayland）实测：compositor 不提供 `ext-data-control-v1`、
  `wlr-data-control`、`zwlr_layer_shell_v1`；普通 Wayland 客户端无法后台监听剪贴板，也不能自定位/可靠抢焦点。
- 旧项目 `clip-board` 的 PoC 证据：
  - XFixes + Xwayland 只读监听 + `wl-copy` 是 workaround，依赖 Xwayland 桥，不解决热键/焦点/定位；
  - 完整 Shell 扩展原生面板可行，但把约 1500 行 UI 放进 `gnome-shell` 进程，版本耦合重、风险高、只绑 GNOME。
- Phase 0 spike 证据（`docs/research/spike-*.md`）：
  - `gpui 0.3.0` 原生 Wayland 可用：透明无边框面板、CJK 字体、fcitx5 IME、按需开窗（160–330 ms）、失焦事件可用；
  - 隔离 headless GNOME Shell 51.2 中，薄扩展可注册热键、通过 `global.get_window_actors()` 枚举窗口并按
    `wm_class == org.clipkit.ClipKit` 匹配 GPUI 窗口、`activate()` 抢焦点、`move_frame()` 定位；
  - 扩展 `St.Clipboard` 捕获文本/图片与写回、session D-Bus 控制面均可用。
- 用户决策（2026-12-19）：完全脱离 `wl-copy`/`wl-paste`；当前所有剪贴板读写只走 GNOME 扩展；首版先做
  GNOME 垂直切片、功能一次对齐旧版、扩展通过本地安装脚本分发（首次注销重登）。

## 决策

采用以下架构（详见 `docs/specs/`）：

1. **GPUI 应用进程**：原生 Wayland 窗口、`QuitMode::Explicit` 常驻、按需开关 440×620 无边框透明面板；
   负责 UI、搜索/过滤/图片渲染、SQLite 历史存储、核心 worker 与 D-Bus 服务。
2. **轻量 GNOME Shell 扩展**（`clip-kit@local`）：仅负责系统集成——`Meta.Selection`/`St.Clipboard` 捕获与写回、
   `Main.wm.addKeybinding` 全局热键、通过 `Meta.Window.activate()`/`move_frame()` 激活并居中 GPUI 窗口、
   防御式异常隔离；不承载任何 UI/列表逻辑。
3. **通信**：session D-Bus 控制面（app `org.clipkit.ClipKit`，扩展 `org.clipkit.ClipKit.Extension`）；
   大负载（文本/图片字节）通过 `$XDG_RUNTIME_DIR/clip-kit/spool` 一次性临时文件交接（0700/0600），避免大块 D-Bus payload。
4. **剪贴板读写**：生产代码不调用 `wl-copy`/`wl-paste`，不保留回退；扩展不可用时暂停捕获、写回失败提示。
5. **存储**：`$XDG_DATA_HOME/clip-kit/`（0700）SQLite WAL + 图片/缩略图（0600），不迁移/不改动旧 `clip-board` 数据。
6. **分发**：仓库内 `extension/clip-kit@local/` + `scripts/install-gnome.sh` 本地安装；不处理 extensions.gnome.org。
7. **跨桌面预留**：核心只依赖 `10-data-model`/`11-runtime-core` 抽象，M1 再接入 Wayland data-control、X11、
   layer-shell 后端。

## 备选方案

- **纯 GPUI 单进程 + XFixes/Xwayland + gsettings 快捷键**：安装简单，但依赖 Xwayland 桥、不支持纯 Wayland 内容类型，
  且 GNOME Wayland 下全局热键/定位/焦点无法可靠解决；隐私上是绕过 GNOME 限制的 hack。
- **GNOME Shell 扩展内嵌全部 UI**：GNOME 体验最原生，但 UI 代码运行在 gnome-shell 进程（GJS/Shell 版本耦合、
  异常影响桌面、图片/列表性能压力），且无法服务其他桌面，与 GPUI 项目目标冲突。
- **强制 GPUI 走 X11/Xwayland**：窗口控制曾更可控，但失去 `text-input-v3` 原生 IME 优势、仍依赖 Xwayland，
  且与“原生 Wayland”方向相悖。
- **D-Bus 内联 `ay` / GUnixFDList / Unix socket**：内联大消息会在 gnome-shell 主线程拷贝 30 MB；FD passing 在 GJS 导出
  对象侧实现复杂且未验证；Unix socket 调试与 Flatpak 友好性不如 D-Bus。spool 文件用最小复杂度避免大 payload，
  Flatpak 阶段可替换 transport。
- **保留 `wl-copy` 回退**：实现简单但用户明确要求完全脱离；且回退路径容易掩盖扩展协议问题。

## 后果

- 正面：GNOME 用户获得可靠的全局热键、焦点、居中弹出与原生剪贴板捕获；GPUI UI 与存储可复用到其他桌面；
  不依赖 Xwayland 剪贴板桥与 `wl-clipboard`；大负载不阻塞 Shell。
- 代价：两个分发物（二进制 + 扩展）；本地安装首次需注销重登；GNOME Shell 升级需适配扩展 API；真实物理热键与
  多显示器等需真机验证；spool 目录权限与清理成为安全边界。
- 运维影响：单用户服务，无 root；隔离测试必须正确设置临时 XDG 环境（spike 已记录教训）。

## 验证与回滚

- 验证：Phase 0 两份 research spike 已通过（GO-with-amendments）；实现阶段以隔离 headless GNOME Shell 端到端测试、
  核心/协议单测、`make verify` 与真实会话 Demo（用户验收）证明。
- 回滚：
  - 卸载/禁用扩展：`scripts/install-gnome.sh --uninstall` 或 `gnome-extensions disable clip-kit@local`；
  - 移除自启动/服务文件，删除 `~/.local/share/gnome-shell/extensions/clip-kit@local`；旧 `clip-board` 配置与数据不受影响；
  - 架构回滚需新 ADR 取代本决策，不修改历史记录。