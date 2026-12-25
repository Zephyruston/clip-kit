# MOD-004 — app-integration-setup

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：M0
- 规格：[11-runtime-core.md](../../specs/11-runtime-core.md)、[12-gnome-integration.md](../../specs/12-gnome-integration.md)、
  [30-ui.md](../../specs/30-ui.md)、[70-security.md](../../specs/70-security.md)、[72-testing-strategy.md](../../specs/72-testing-strategy.md)、
  [90-roadmap.md](../../specs/90-roadmap.md)
- 实施计划：[91-impl-plan.md Phase 5](../../specs/91-impl-plan.md)
- 创建日期：2026-12-19
- 最近重计划：无

## 1. 可交付结果

端到端可安装的 GNOME 垂直切片：`scripts/install-gnome.sh` 完成二进制/扩展/autostart 安装（不安装 D-Bus
activation service，遵循 IMP-009 与 12 §6：`NO_AUTO_START` + app 未运行时提示服务未运行）；
CLI `clip-kit toggle` 与单实例 D-Bus 正常；用户在真实 GNOME Wayland 会话通过物理 `Super+V` 唤起面板，
完成文本/图片捕获、搜索/过滤/置顶/删除/清空/图片预览、写回并 `Ctrl+V` 粘贴、失焦关闭、离线状态提示；
隐私/安全测试与文档同步完成；M0 全部模块与真机清单通过用户验收。

## 2. 范围

### 包含

- CLI `toggle`/参数解析/单实例 D-Bus 占位与转发；XDG autostart 与 `NO_AUTO_START` 语义（不安装 D-Bus
  activation service）；扩展在线/离线状态贯通 UI；写回失败/扩展离线的用户提示。
- 隐私/回归门禁：标记文本扫描、`wl-copy`/`wl-paste` PATH stub 断言、Debug 脱敏、spool 清理、`make verify`/`make security`。
- 真实会话安装与用户手工验收（注销重登、物理热键、多显示器/HiDPI 若可用）。
- 文档收尾：`docs/ai/context.md`、`README.md`、`AGENTS.md` 技术栈状态、`93-improvements-review.md`、规格/交付同步；
  独立评审收尾与 M0 verified 证据。

### 明确不包含

- M1 的 KDE/wlroots/X11 后端、Flatpak/上架、配置 UI 等。

## 3. 依赖与准备度

- 前置模块：MOD-001、MOD-002、MOD-003（默认均需 verified）。
- 外部依赖：真实 GNOME Wayland 会话；用户配合注销/重登与物理按键验收；可选多显示器环境。
- 阻塞性未知：无（真实物理热键/多屏/HiDPI 为 Demo 验证项而非阻塞性未知；若失败按 Demo 失败记录并修复）。
- 进入 ready 的依据：规格 11/12/30/70/72/90、MOD-001~003 卡片与 spike 备忘。

## 4. Demo 契约

### 前置条件

- MOD-001/002/003 已 verified；`make build` 生成 release 二进制；用户准备好短暂注销重登当前 GNOME 会话；
  备份/记录当前真实 `enabled-extensions` 与旧 `clip-board` 状态以便对照（不修改旧 `clip-board` 扩展/autostart/
  配置/数据，安装脚本只读告警）。

### 命令或操作步骤

1. Agent：`make verify`、`make test-gnome-isolated`、`make security`（如工具可用/依赖变化）。
2. Agent：`scripts/install-gnome.sh --dry-run` 检查冲突告警与动作；确认后执行 `scripts/install-gnome.sh`（用户级）。
3. 用户：注销并重新登录 GNOME 会话；确认 `clip-kit` 进程与 `clip-kit@local` 扩展 ACTIVE。
4. 用户按真实会话清单操作：
   - 复制合成文本 `hello 中文 123` 与一张截图/图片；`Super+V` 物理唤起面板；确认焦点显示器居中；
   - 输入中文（fcitx5）搜索；切换全部/文本/图片；↑↓/Home/End/PageUp/PageDown；★ 置顶/Ctrl+P；Del 删除；清空两步确认（等待 3s 复位）；
   - 悬停图片查看放大预览；选中旧条目 Enter/点击/Alt+数字写回，面板关闭；在原应用 `Ctrl+V` 粘贴成功；
     历史条数/顺序不因写回变化；
   - 点击其他应用/Alt+Tab 失焦后自动关闭；再次 `Super+V` 可重复唤起；
   - 停用扩展或停止 app 后观察面板“扩展未连接/剪贴板记录已暂停/写回失败”提示（无 wl-copy 回退）；恢复后正常；
   - 若可用：多显示器下在焦点显示器居中；HiDPI 显示正常。
5. Agent：核对日志不含剪贴板标记文本；检查 spool 目录无残留；记录证据到卡片并等待用户验收结论。

### 预期可观察结果

- 清单所有项通过；扩展与 app 状态正确；数据目录 0700/文件 0600；日志只含元信息；无 `wl-copy`/`wl-paste` 调用；
  所有 M0 模块 AC 有证据；用户明确接受 Demo。

### 不适用 UI 时的替代证据

- 不适用（本模块核心为真实会话 Demo；自动化部分用 `make verify`/`make test-gnome-isolated` 输出补充）。

## 5. 验收条件

- [x] AC1：CLI `toggle`/单实例转发/D-Bus 占位（仅 `DoNotQueue`）/autostart 与 `NO_AUTO_START` 行为符合规格（不安装 D-Bus activation service）；证据：E2
- [x] AC2：真实会话物理唤起/关闭（E2 为 `Super+Shift+V` 实测；2026-12-20 快捷键改为 `Super+V`，E4 注入 `super+v` 可打开面板且 Esc 关闭，用户真实会话物理 `Super+V` 复验通过见 E5）、焦点屏居中（当前环境单屏 1920×1080 scale 1；多屏/HiDPI 不可用）、中文 IME 搜索、文本/图片捕获、写回 `Ctrl+V` 与自写回抑制、失焦关闭全部通过；证据：E2、E4、E5
- [x] AC3：扩展离线/停止 app/写回失败状态提示正确，无 `wl-copy`/`wl-paste` 回退；spool 无残留；证据：E2
- [x] AC4：隐私测试（标记文本不出现在 clip-kit 日志/输出、Debug 脱敏、PATH stub 断言无 wl-clipboard 调用、数据权限 0700/0600）通过；环境既有外部进程会自行记录剪贴板内容，不属于 clip-kit；证据：E2
- [x] AC5：`make verify`（及依赖变化时 `make security`）通过；文档 `docs/ai/context.md`/README/`AGENTS.md`/规格/`93` 已同步；独立评审问题已处置；证据：E2
- [x] AC6：用户明确接受 M0 真机 Demo 并授权；全部 M0 模块更新为 verified；证据：E3

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-19 — in_progress

- 来源：agent
- 代码版本：dirty working tree（初始未提交仓库，全部文件 untracked）
- 状态变化：ready → in_progress
- Demo 验收变化：无变化（—）
- 用户决定与继续授权：用户 E3 接受 MOD-003 并明确授权继续 Phase 5 / MOD-004；真机 Demo 需用户配合注销重登与物理按键验收
- 命令或操作：
  - 审计 Phase 5 / MOD-004 与规格差距并修复：扩展成功捕获时提前删除 spool 竞态、`disable()` 对 in-flight `SetClipboard` 立即回复 false/取消 IO/清理 spool、最近非面板焦点显示器跟踪、居中双向 clamp、异步调用 try/catch、spool 属主与 `XDG_RUNTIME_DIR` 校验、移除死常量 `TEXT_MIMES`；Store 图片读取 `O_NOFOLLOW`+fstat、目录/DB symlink 拒绝、fd 级 chmod、孤儿清理失败告警；单实例前置探测避免第二实例清理运行中实例孤儿图片；写回取消/超时改由 `ArmWriteGuard` 护盾生命周期协调；激活操作独立 1s 超时连接；watcher 先订阅后探测；CLI/隔离/安装测试补强（无实例 `toggle` 非 0、`--version/--help/未知参数`、in-flight disable、autostart 内容、旧 ClipBoard 快捷键/autostart 只读告警、真实数据目录/autostart 零改动、最终 shell 日志重新扫描）；同步规格/文档（去除 D-Bus activation service 旧表述、新增 D15 搜索框快捷键口径、93 更新）。
  - `make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 与独立只读评审。
- 预期结果：完成 Phase 5 自动化实现并通过全部门禁与独立评审，进入真机 Demo
- 实际结果：
  - 上述审计缺口与评审问题均已修复；`make verify` 退出 0（`87 passed; 0 failed; 1 ignored`，check/fmt-check/clippy `-D warnings`/release build 通过）；`make security` 退出 0（`advisories ok, bans ok, licenses ok, sources ok`）；`make test-install-gnome` 退出 0（`ALL_INSTALL_CHECKS_PASSED`，真实 dconf/enabled/data/autostart 不变）；`make test-gnome-isolated` 退出 0（扩展加载/热键、Rust E1–E10、probe 激活居中、in-flight disable 取消、CLI 契约、生产二进制启动/toggle/重复启动 exit 0/SIGTERM、日志无标记、spool 为空、真实 dconf/enabled/扩展目录/data/autostart 不变、未调用 wl-copy/wl-paste）。
  - 独立评审（只读 subagent）报告 P0 0、P1 1（单实例检查过晚）、P2 3（写回取消护盾竞态、安装测试硬编码路径、spool 属主/runtime 校验）、P3 9；全部有效问题与可修 P3 已修复，M1/后续项记录为 IMP-014/015，IMP-008 剩余真实物理热键/焦点/多屏待本模块真机 Demo。
- 质量门禁：`make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 通过（证据输出在 `/tmp/clip-kit-verify-p5b.out`、`/tmp/clip-kit-security-p5b.out`、`/tmp/clip-kit-gnome-p5c.out`）。
- 独立评审：已执行只读 subagent 评审；P1/P2 与可修 P3 已修复并复测；延期项 IMP-008（真实 Demo 残余）/IMP-014/IMP-015 已记录。
- 真实环境准备（2026-12-19，用户确认“先只安装，暂不重登”并授权停掉旧 clip-board）：已记录真实基线（`/tmp/clip-kit-real-baseline.txt`）；`scripts/install-gnome.sh --dry-run` 显示旧 clip-board 冲突告警且未修改；随后执行用户级 `scripts/install-gnome.sh` 成功（二进制 SHA-256 与 release 一致、autostart 写入、enabled-extensions 追加 `clip-kit@local`）；应用户要求停止旧 `clip-board --headless` 进程并 `gnome-extensions disable clip-board@local`；旧扩展文件哈希、旧 autostart 哈希、旧数据文件列表均与基线一致（`/tmp/clip-kit-real-postinstall.txt`）；真实数据目录 `~/.local/share/clip-kit` 尚未创建，等待注销重登加载扩展。
- 遗留缺口与下一动作：等待用户方便时注销并重新登录 GNOME 会话（加载 `clip-kit@local` 与 XDG autostart 启动 clip-kit；旧 clip-board autostart 仍存在但扩展已禁用，重登后需再次停止旧进程），然后执行真机 Demo 清单（物理 `Super+Shift+V`、焦点屏居中、fcitx5 搜索、文本/图片捕获、写回 `Ctrl+V`、失焦关闭、离线提示、旧 clip-board 冲突只告警）；真机 Demo 通过前保持 `in_progress`。

### E2 — 2026-12-20 — demo

- 来源：agent（安装/门禁/日志核对）+ user（真实 GNOME 会话物理按键与 UI 操作）
- 代码版本：dirty working tree（初始未提交仓库，全部文件 untracked；含真机 Demo 期间修复）
- 状态变化：in_progress → demoable
- Demo 验收变化：— → pending
- 用户决定与继续授权：用户先选择“先只安装，暂不重登”并授权停掉旧 clip-board；随后两次确认注销重登（第二次用于加载 frame-rect 重试修复版扩展）；真机 Demo 完成后尚未验收，未授权进入下一步
- 命令或操作：
  1. 真实基线记录（`/tmp/clip-kit-real-baseline.txt`）：原 `enabled-extensions` 含 `clip-board@local`、旧扩展/autostart 文件哈希已记录基线（数值略）、旧进程运行、真实 clip-kit 数据/二进制/autostart 均不存在；单显示器 1920×1080 scale 1，GNOME Shell 51.2。
  2. `scripts/install-gnome.sh --dry-run`（`/tmp/clip-kit-install-dryrun-real.txt`）：告警旧 `clip-board@local` 扩展/autostart/进程冲突（只读不修改），列出安装动作与 enabled/disabled 变更后退出 0；随后 `scripts/install-gnome.sh` 成功（`/tmp/clip-kit-install-real.txt`），二进制哈希与 release 一致，autostart 写入，`clip-kit@local` 追加至 enabled-extensions；按用户要求 `pkill -TERM -x clip-board` 并 `gnome-extensions disable clip-board@local`（旧扩展/autostart 文件哈希保持不变）。
  3. 注销重登后确认：`clip-kit` 由 `$HOME/.config/autostart/clip-kit.desktop` 启动、`clip-kit@local` 为 ACTIVE、keybinding `allowed=3`、app/extension D-Bus name owner=true、日志 `extension_status online=true`；再次停止由旧 autostart 拉起的 `clip-board --headless`（旧扩展保持 disabled）。
  4. 捕获：用户在文本编辑器复制 `hello 中文 123` → 日志 `capture kind="text" chars=12 outcome="new"`，DB size 16；用户点击临时 GTK4 合成图片夹具按钮复制 800×600 PNG → `capture kind="image" mime="image/png" bytes=362588 outcome="new"`（重复点击 `outcome="suppressed"`，验证去重），DB 图片 800×600、原图/缩略图权限 0600；复制标记文本 `SECRET_MARKER_CLIPKIT_REAL 中文搜索测试` → `capture kind="text" chars=33 outcome="new"`，DB size 45。
  5. 物理 `Super+Shift+V`：首次真实会话发现 GPUI 新窗口刚映射时 `get_frame_rect()` 为 0×0，扩展日志 `moved=false`（面板靠 GPUI 初始居中）；修复为约 30ms×12 有界重试并补隔离测试。重装/重登后在真实会话多次物理 `Super+Shift+V`：扩展日志 `panel activated app_id=org.clipkit.ClipKit center_requested=true moved=true target=740,228 after=740,228 area=0,32,1920,1012 frame=740,228,440,620`，截图为 440×620 深色圆角面板在工作区内居中；物理热键可关闭面板（app 日志 `panel_closed`）并可重复唤起；打开文本编辑器新窗口时面板失焦自动关闭（`panel_activation active=false` + `panel_closed`）。
  6. 中文 IME 搜索：`fcitx5-remote -o` 激活后用户输入 `tupian` 提交“图片”，搜索框显示“图片”，状态“匹配 1 / 共 6 项”，结果正确；随后 `fcitx5-remote -c` 恢复原状态 1。
  7. 过滤/预览/导航/置顶/删除：点击“图片”过滤仅显示 800×600 PNG 行，悬停显示放大预览覆盖层与 `800×600 · PNG · 354.1 KB`；用户执行 `↓/↑/Home/End/PageUp/PageDown`、`Ctrl+P` 置顶（DB `pinned=1`，截图首行显示 ★）与 `Delete` 删除（条目减少并刷新列表）。用户反馈在“全部”面板悬停图片时覆盖层遮住该行导致无法点击；修复为覆盖层点击等价激活当前悬停图片条目（新增 `filtered_index_of_id` 单测并更新 `30-ui.md`），重建/重装/重启 app 后用户在全部面板悬停并点击预览覆盖层：app 日志 `writeback write_id=2 ok=true`、`capture kind="image" mime="image/png" bytes=362588 outcome="suppressed" reason="self_write"`，历史顺序不变且面板关闭。
  8. 写回与粘贴：`Alt+6` 快选旧条目 `hello 中文 123` → app 日志 `writeback write_id=2 ok=true` 与 `capture kind="text" chars=12 outcome="suppressed" reason="self_write"`，DB 既有条目顺序未变；文本编辑器 `Ctrl+V` 截图显示 `hello 中文 123`。搜索 `hello` 后 `Enter` 写回 → `writeback write_id=3 ok=true` + self-write 抑制；图片过滤面板点击图片行写回 → `writeback write_id=4 ok=true` + 图片 self-write 抑制。
  9. 两步清空：首次点击“清空”进入“确认清空”，等待 >3s 自动复位为“清空”（用户确认，条目未变）；随后两步确认清空 → app 日志 `clear_unpinned removed=7`，DB `count=1` 且保留 `pinned=1` 条目（符合规格“置顶项保留”）。
  10. 离线：`gnome-extensions disable clip-kit@local` → app 日志 `extension_status online=false`，通过 CLI 打开面板显示“GNOME 扩展未连接，剪贴板记录已暂停”横幅（`/tmp/demo-offline-banner.png`）；用户按 Enter 写回失败 → app 日志 `writeback write_id=1 ok=false failure=ExtensionOffline`，面板保持打开并显示“写回失败：扩展未连接”；重新启用扩展 → `extension_status online=true`、横幅消失。停止 app 后物理 `Super+Shift+V`：`pgrep clip-kit` 保持无进程、D-Bus owner=false，用户截图确认 GNOME 通知“clip-kit — 剪贴板服务未运行”（NO_AUTO_START 生效，无自动拉起）；随后手动启动重建后的 app（`/tmp/clip-kit-real-app.log`）。
  11. 隐私/权限/隔离收尾：clip-kit app 日志与 GNOME Shell `[clip-kit]` 日志无 `SECRET_MARKER_CLIPKIT_REAL`（用户 journal 中唯一命中来自环境既有外部进程，非 clip-kit，未改动它）；spool 目录无残留文件（0700）；`~/.local/share/clip-kit` 0700、`history.db`/WAL/SHM 与图片文件 0600、`images/` 0700；fcitx5 恢复原状态 1；旧 `clip-board@local` 扩展文件与旧 autostart 哈希与基线一致（旧进程短暂由自身 autostart 拉起后已被停止；旧数据文件未被 clip-kit 修改）。
  12. 最终自动化门禁：`make verify`（88 passed; 0 failed; 1 ignored，check/fmt-check/clippy `-D warnings`/release build 通过，`/tmp/clip-kit-verify-p5-final.out`）、`make security`（`advisories ok, bans ok, licenses ok, sources ok`，`/tmp/clip-kit-security-p5-final.out`）、`make test-gnome-isolated`（全部 PASS，含 `extension_activate_and_center_binary_open`、`disable_cancels_inflight_setclipboard`、CLI 契约、真实 dconf/enabled/扩展目录/data/autostart 不变、无 wl-copy/wl-paste，`/tmp/clip-kit-gnome-p5-final.out`）、`make test-install-gnome`（`ALL_INSTALL_CHECKS_PASSED`，`/tmp/clip-kit-install-p5-final.out`）。
- 预期结果：安装/CLI/单实例/autostart/NO_AUTO_START、物理热键唤起关闭与单屏居中、中文 IME 搜索、文本/图片捕获、搜索/过滤/导航/置顶/删除/两步清空/悬停预览、Enter/点击/Alt+数字写回与 Ctrl+V 粘贴、自写回抑制且历史不重排、失焦关闭、离线与停止 app 提示、无 wl-copy 回退、日志脱敏、数据权限与 spool 清理全部符合规格；用户明确接受 Demo（待用户验收）。
- 实际结果：以上清单全部按预期通过（多显示器/HiDPI 因当前环境仅单 1920×1080 scale 1 未覆盖；已在 `93` IMP-008 记录）；真机期间发现并修复两个有效问题（frame rect 0×0 导致居中重试缺失、悬停覆盖层阻塞图片行点击），均已补测试并复测；用户尚未给出 Demo 验收结论。
- 质量门禁：`make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 全部退出 0（见上）。
- 独立评审：E1 已执行独立只读评审并完成有效问题修复；真机新增修复（扩展 frame-rect 重试/日志、UI 覆盖层点击转发、`filtered_index_of_id` 单测与规格文档）已自审并复测通过。
- 遗留缺口与下一动作：模块进入 `demoable + pending`，立即暂停；等待用户审阅 E2 证据并明确“接受 / 要求修改”。多显示器/HiDPI 及环境既有外部进程行为属环境/后续项，不改动。

### E3 — 2026-12-20 — acceptance

- 来源：user
- 代码版本：同 E2（dirty working tree，初始未提交仓库，全部文件 untracked）
- 状态变化：demoable → verified
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：用户审阅 E2 证据并明确选择“接受 Demo”；MOD-004 验收通过，M0（MOD-001~MOD-004）全部模块 verified；未开始 M1
- 命令或操作：用户审阅 E2 真机 Demo 证据并选择“接受 Demo”
- 预期结果：MOD-004 关闭为 verified，M0 验收完成
- 实际结果：已接受；M0 全部模块 verified
- 质量门禁：`make verify`（88 passed; 0 failed; 1 ignored）、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 通过（见 E2）
- 独立评审：E1 已记录独立评审有效问题修复；E2 真机新增修复已自审复测；延期项见 `docs/specs/93-improvements-review.md`（IMP-008 仅剩多屏/HiDPI 硬件验证等）
- 遗留缺口与下一动作：M0 验收完成；M1 保持 draft，待后续确认范围与优先级后重新评估
### E4 — 2026-12-20 — post-verification shortcut change

- 来源：agent（用户明确要求“快捷键统一改到 super v”）
- 代码版本：当前工作区（含 E 风格 UI 重绘与列表滚动/选中可见性修复）
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户要求把全局唤起快捷键从 `Super+Shift+V` 统一改为 `Super+V`
- 命令或操作：更新 `extension/clip-kit@local/schemas/org.gnome.shell.extensions.clip-kit.gschema.xml` 默认值为 `['<Super>v']`；更新 `scripts/install-gnome.sh` 冲突告警与安装提示、`scripts/test-install-gnome.sh`（含 schema 默认值断言）；同步 README 与生效规格/交付文档；`make verify`、`make test-install-gnome`；重新安装扩展并重载
- 预期结果：扩展默认注册 `Super+V`；安装脚本能告警占用 `<Super>v` 的既有自定义快捷键；文档与测试一致
- 实际结果：`make test-install-gnome` 退出 0（`ALL_INSTALL_CHECKS_PASSED`，含断言编译后 schema 默认值为 `['<Super>v']` 与旧 ClipBoard 占用 `<Super>v` 的冲突告警）；`make test-gnome-isolated` 退出 0（隔离测试通过，真实 dconf/enabled/扩展目录/data/autostart 不变）；执行 `scripts/install-gnome.sh` 后 `gsettings --schemadir ... get ... toggle-panel` 返回 `['<Super>v']`、dconf 无覆盖；`gnome-extensions disable/enable clip-kit@local` 重载成功（journal `extension enabled keybinding=true allowed=3`）；真实会话用 `cua-kit key super+v` 打开面板、`Escape` 关闭通过
- 质量门禁：`make test-install-gnome`、`make test-gnome-isolated` 通过（Rust 未改动，`make verify` 101 tests 仍通过）
- 独立评审：未单独执行（仅快捷键默认值与安装脚本/文档变更，未改扩展逻辑）
- 遗留缺口与下一动作：待用户在真实 GNOME 会话用物理 `Super+V` 复验；历史 E1–E3 证据仍为当时 `Super+Shift+V` 的实测记录

### E5 — 2026-12-20 — Super+V physical hotkey verification

- 来源：user
- 代码版本：同 E4（当前工作区）
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户确认在真实 GNOME 会话用物理 `Super+V` 复验通过，明确表示“可以”
- 命令或操作：用户按物理 `Super+V`
- 预期结果：`Super+V` 正常唤起/关闭面板，行为与 E4 注入验证一致
- 实际结果：用户复验通过，E4 待确认项关闭
- 质量门禁：同 E4（`make test-install-gnome`、`make test-gnome-isolated`、`make verify` 101 tests）
- 独立评审：未单独执行（仅快捷键默认值与安装脚本/文档变更）
- 遗留缺口与下一动作：无；MOD-004 保持 verified；M1 保持 draft

### E6 — 2026-12-20 — app icon and desktop entry

- 来源：user（反馈 Super+V 面板在窗口列表/切换器中无图标、无程序名）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户要求为项目补齐应用图标与程序名
- 命令或操作：新增 `assets/icons/org.clipkit.ClipKit.svg`；`scripts/install-gnome.sh` 写入 `~/.local/share/applications/org.clipkit.ClipKit.desktop`（`Name=clip-kit`、`Icon=org.clipkit.ClipKit`、`StartupWMClass=org.clipkit.ClipKit`、`NoDisplay=true`）与 hicolor 图标并用 `gtk-update-icon-cache -f -t` 刷新缓存，卸载时清理；`scripts/test-install-gnome.sh` 补充安装/卸载断言；同步 `docs/specs/12-gnome-integration.md` 与 README
- 预期结果：GNOME Shell 按 Wayland `app_id=org.clipkit.ClipKit` 匹配 desktop entry，窗口列表/切换器显示 clip-kit 图标与名称
- 实际结果：`make test-install-gnome` 退出 0（`ALL_INSTALL_CHECKS_PASSED`）；`make test-gnome-isolated` 退出 0；`make verify` 退出 0（105 tests）；`Gio.DesktopAppInfo` 解析 `org.clipkit.ClipKit.desktop` 为 `clip-kit`/`Icon=org.clipkit.ClipKit`，GTK 图标查找命中已安装 SVG；真实会话重装重启后截图确认底部窗口列表显示深色圆角底 + 琥珀色剪贴板图标与 `clip-kit` 名称
- 质量门禁：`make verify`、`make test-install-gnome`、`make test-gnome-isolated` 通过
- 独立评审：未单独执行（仅安装脚本、静态图标资源与测试/文档）
- 遗留缺口与下一动作：无；MOD-004 保持 verified；M1 保持 draft

### E7 — 2026-12-25 — local update and restart script

- 来源：user（希望以后加功能后 agent 可直接用脚本更新本地 bin 并重启）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户提出新增本地更新脚本，减少重复的构建/安装/重启步骤
- 命令或操作：新增 `scripts/update-local.sh`（默认 `cargo build --release --locked` → `scripts/install-gnome.sh` → 优雅停止旧 `clip-kit` 进程并启动新二进制；优先 systemd 用户瞬态单元 `clip-kit-local.service`，无 systemd 时回退 `gtk-launch`；支持 `--no-build`/`--dry-run`）与 `make update-local`；同步 README 与 AI 上下文
- 预期结果：一条命令完成 release 构建、本地安装刷新与运行中服务重启，退出后新版本进程持续运行
- 实际结果：`scripts/update-local.sh --dry-run` 退出 0（只读预览）；`scripts/update-local.sh` 退出 0，安装后重启新进程（PID 84001），`systemctl --user is-active clip-kit-local.service` 为 active，后续命令确认进程持续运行；`bash -n scripts/update-local.sh` 通过；`make verify` 退出 0（112 tests）
- 质量门禁：`make verify` 通过（112 tests）
- 独立评审：未单独执行（仅 shell 工具脚本与文档）
- 遗留缺口与下一动作：正常登录自启动仍由 XDG autostart 负责；瞬态单元仅用于当前会话更新重启；MOD-004 保持 verified

### E8 — 2026-12-25 — system tray icon

- 来源：user（希望为程序增加系统托盘图标）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户提出增加系统托盘图标
- 命令或操作：扩展 `enable()` 在 GNOME 顶栏右侧 status area 添加原生 `PanelMenu.Button` 指示器（`icons/clip-kit-symbolic.svg`，缺失回退 `edit-paste-symbolic`），左键复用 `_callAppToggle()` 调用 app `Toggle`；`disable()` 销毁指示器；不依赖 AppIndicator/StatusNotifier（99 D18）。同步 `scripts/test_gnome_isolated.py`（新增 `tray_indicator_added` 断言）、`scripts/test-install-gnome.sh`（扩展图标文件断言）、`docs/specs/12-gnome-integration.md`、`docs/specs/99-key-decisions.md`、README 与 AI 上下文
- 预期结果：GNOME 顶栏显示剪贴板托盘图标，左键切换面板；`disable()` 清理；扩展开启/重载不产生 JS 错误；安装脚本复制图标资源
- 实际结果：`make test-gnome-isolated` 退出 0，`tray_indicator_added` PASS 且 `shell_log_no_js_errors` clean（扩展首次加载与 disable/re-enable 均输出 `[clip-kit] tray indicator ready`）；`make test-install-gnome` 退出 0（`ALL_INSTALL_CHECKS_PASSED`）；SVG 经 `rsvg-convert`/GdkPixbuf 验证为 16×16 透明剪贴板图标；已执行 `scripts/install-gnome.sh` 刷新本地安装。注意 GNOME Shell 缓存已导入的扩展模块，当前真实会话需注销重新登录后才会加载新扩展代码并显示托盘图标
- 质量门禁：`make test-gnome-isolated`、`make test-install-gnome`、`make verify` 通过
- 独立评审：未单独执行（仅扩展指示器、图标资源、测试与文档）
- 遗留缺口与下一动作：等待用户注销重登后在真实会话确认顶栏图标显示与左键切换；MOD-004 保持 verified
