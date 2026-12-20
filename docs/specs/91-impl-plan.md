# 91-impl-plan: 实施计划（M0）

Status: stable v1 · Owner: clip-kit · Last updated: 2026-12-19

> 每个 Phase 完成后运行相关质量门禁与独立评审；每个模块 Demo 后进入 `demoable + pending` 并停止，等待用户验收与授权继续。

## Phase 0 — 风险验证（DONE）

| Task | 内容 | Spec | Module | 状态 |
| ---- | ---- | ---- | ------ | ---- |
| 0.1 | GPUI 0.3 Wayland 窗口/焦点/IME/生命周期 spike | `docs/research/spike-gpui-wayland-window.md` | — | 完成 |
| 0.2 | 隔离 headless GNOME Shell + 薄扩展桥接 spike | `docs/research/spike-gnome-extension-bridge.md` | — | 完成 |

退出标准（已满足）：两份备忘 Done 且索引更新；结论 GO-with-amendments；真实物理热键/多屏/大图传输列为后续验证项。

## Phase 1 — 工程骨架、依赖与 CI

| Task | 内容 | Spec | Module | 估算 |
| ---- | ---- | ---- | ------ | ---- |
| 1.1 | 用 `cargo add` 引入 `gpui`/`gpui_platform`（features `wayland`,`x11`）、`thiserror`、`tracing`、`tracing-subscriber`、`rusqlite`（bundled）、`image`（png/jpeg）、`sha2`、`dirs`、`chrono`、`zbus` 等必要依赖；提交 `Cargo.lock` | 00、11 | — | S |
| 1.2 | 建立 `src/lib.rs` 模块骨架：`content`/`store`/`worker`/`protocol`/`bridge`（dbus+spool）/`ui`（input/panel/state）/`logging`；`src/main.rs` 入口占位（仅解析参数/初始化日志） | 11 | — | S |
| 1.3 | 统一错误类型（可匹配枚举）、`Content`/`Item` 脱敏 `Debug`、`tracing` 初始化（过滤 zbus/tracing 到 warn） | 11、70 | — | S |
| 1.4 | 更新 `.github/workflows/ci.yml`：为 Ubuntu runner 添加 GPUI 构建所需系统开发包；本地跑通 `make verify`（如本地/CI 依赖差异记录到 `93-improvements-review.md`） | 72 | — | M |

退出标准：

- `make verify` 通过（fmt/clippy `-D warnings`/test/build，含 GPUI Wayland 编译）。
- `src/lib.rs` 模块边界存在且可编译；无 `unwrap`/`expect` 进入业务路径。
- CI 配置包含可复现的 apt 依赖列表（无法访问 CI 时明确说明并记录）。

## Phase 2 — MOD-001 核心历史存储

| Task | 内容 | Spec | Module | 估算 |
| ---- | ---- | ---- | ------ | ---- |
| 2.1 | `Content` 构造校验、limits、MIME allowlist、图片像素上限、脱敏 `Debug` 与单测 | 10、70、72 | MOD-001 | M |
| 2.2 | `Store`：目录/文件权限 0700/0600、SQLite WAL + schema v1、插入/去重/置顶排序/淘汰/孤儿清理、图片落盘 + 320px 缩略图、删除/清空未置顶/读取内容 | 10、11、70、72 | MOD-001 | L |
| 2.3 | 核心 worker 线程：`CoreCommand`/`CoreEvent` channel、WriteGuard（write_id/hash/3s）、图片解码异步边界、Shutdown 清理、错误事件 | 10、11、72 | MOD-001 | M |
| 2.4 | 集成测试：worker + Store 临时 XDG 数据目录、权限断言、500 条淘汰、损坏内容、重启持久化 | 72 | MOD-001 | M |

退出标准：MOD-001 AC 全部有自动化证据；核心单测/集成测试通过；独立评审问题修复；无内容日志断言通过；Demo 契约执行并暂停等待验收。

## Phase 3 — MOD-002 GNOME 扩展桥接与安装

| Task | 内容 | Spec | Module | 估算 |
| ---- | ---- | ---- | ------ | ---- |
| 3.1 | 生产扩展 `extension/clip-kit@local/`：metadata、`schemas/`、捕获（MIME 优先级/代际/大小/密码提示跳过）、写回、热键、`ActivatePanel`（`global.get_window_actors()` + `wm_class` 匹配 + activate/move_frame）、异常隔离、无内容日志 | 10、12、70 | MOD-002 | L |
| 3.2 | Spool transport（`$XDG_RUNTIME_DIR/clip-kit/spool`）：0600/O_EXCL/O_NOFOLLOW 写入、路径/大小校验、消费删除、残留清理与单测 | 12、70、72 | MOD-002 | M |
| 3.3 | App bridge：zbus 服务 `org.clipkit.ClipKit`（Toggle/Capture/GetProtocolVersion/PauseCapture/ResumeCapture）、扩展 client（GetInfo 握手、SetClipboard、ActivatePanel、超时/离线监测）、WriteGuard 联动 | 10、12、72 | MOD-002 | L |
| 3.4 | `scripts/install-gnome.sh`（安装二进制/扩展/编译 schema/autostart/enabled-extensions 维护；不安装 D-Bus activation service，见 12 §6 与 93 IMP-009；`--dry-run`/`--uninstall`；旧 `clip-board` 冲突只告警） | 12、70 | MOD-002 | M |
| 3.5 | 隔离 headless 测试脚本与 `make test-gnome-isolated`（E1–E10 + 隔离校验） | 72 | MOD-002 | L |

退出标准：`make test-gnome-isolated` E1–E10 全部通过；真实 dconf/扩展目录零改动断言通过；生产代码无 `wl-copy`/`wl-paste` 调用；安装脚本 dry-run/幂等/冲突告警测试通过；独立评审问题修复；Demo 契约执行并暂停等待验收（真实物理热键与真实重登验收归 MOD-004）。

## Phase 4 — MOD-003 GPUI 面板 UI

| Task | 内容 | Spec | Module | 估算 |
| ---- | ---- | ---- | ------ | ---- |
| 4.1 | 窗口生命周期：`QuitMode::Explicit`、按需 `open_window`/`remove_window`、handle 清理/兜底、`Toggle` 状态、打开时 LoadList/重置状态/聚焦输入框/请求扩展 `ActivatePanel` | 30、11 | MOD-003 | M |
| 4.2 | `SearchInput`：`EntityInputHandler` 光标/选区/剪贴板/IME preedit、`ElementInputHandler` 绘制与下划线、清空按钮 | 30、72 | MOD-003 | L |
| 4.3 | 面板布局与交互：虚拟列表、过滤/搜索状态机、键盘动作（↑↓ Home/End PageUp/Down Enter Del Ctrl+P Alt+1..9 Esc）、置顶/删除/两步清空、toast、空状态、离线横幅、鼠标行/按钮（防双命中） | 30、10 | MOD-003 | L |
| 4.4 | 图片：后台解码缩略图 LRU(300)、原图预览 LRU(6)+窗口内覆盖层、占位/损坏处理、不阻塞 UI | 30、11 | MOD-003 | M |
| 4.5 | 失焦 debounce 200ms + 复查；写回 in-flight/失败 toast；UI 状态单测 + cua-kit 演示脚本（临时数据目录 + 合成 fixture）+ 500 条性能测量 | 30、72 | MOD-003 | M |

退出标准：cua-kit 演示流程（搜索/过滤/导航/置顶/删除/清空/图片预览/IME）通过并有截图/日志证据；UI 状态与选择逻辑单测通过；500 条滚动/过滤达标或记录剩余缺口；`make verify` 通过；独立评审问题修复；Demo 契约执行并暂停等待验收。

## Phase 5 — MOD-004 端到端集成、安装与真机验收（DONE — M0 verified）

| Task | 内容 | Spec | Module | 估算 |
| ---- | ---- | ---- | ------ | ---- |
| 5.1 | CLI `toggle`/单实例 D-Bus 占位/参数解析；XDG autostart 与 `NO_AUTO_START` 语义（不安装 D-Bus activation service，见 12 §6 与 93 IMP-009）；扩展在线/离线状态机贯通 UI；错误提示完善 | 11、12、30 | MOD-004 | M |
| 5.2 | 隐私与回归：标记文本扫描、`wl-copy`/`wl-paste` PATH stub 断言、Debug 脱敏、spool 清理、`make verify` + `make security` | 70、72 | MOD-004 | M |
| 5.3 | 真机安装与用户手工验收：`scripts/install-gnome.sh` → 用户注销重登 → 物理 `Super+V`、焦点屏居中、IME 搜索、文本/截图捕获、写回 `Ctrl+V`、失焦关闭、多屏/HiDPI（如可用）、离线提示 | 72、90 | MOD-004 | M |
| 5.4 | 文档收尾：`docs/ai/context.md`、`README.md`、`AGENTS.md` 技术栈状态、`93-improvements-review.md`、路线图/交付看板同步；独立评审收尾 | AGENTS | MOD-004 | S |

退出标准：MOD-004 AC 与真机清单通过；用户明确接受 Demo；全部 M0 模块 `verified`；`make verify` 通过（依赖变化时 `make security` 通过）；M0 退出标准（`90-roadmap.md §3`）满足。

## 后续（M1，保持 draft）

- Wayland data-control 后端（KDE/wlroots/Hyprland/niri/COSMIC）、layer-shell 浮层、X11 会话后端。
- Flatpak/systemd user service 打包、transport 适配（FD passing/portal）、extensions.gnome.org 评估。
- 内存/延迟优化（按需加载全文、预热窗口评估）、配置 UI、多语言与主题。

## 延期/开放问题记录位置

实现与评审中发现的阶段外问题、开放验证项统一追加到 `docs/specs/93-improvements-review.md`。