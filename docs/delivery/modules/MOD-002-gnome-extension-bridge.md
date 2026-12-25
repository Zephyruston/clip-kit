# MOD-002 — gnome-extension-bridge

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：M0
- 规格：[10-data-model.md](../../specs/10-data-model.md)、[12-gnome-integration.md](../../specs/12-gnome-integration.md)、
  [70-security.md](../../specs/70-security.md)、[72-testing-strategy.md](../../specs/72-testing-strategy.md)
- 实施计划：[91-impl-plan.md Phase 3](../../specs/91-impl-plan.md)
- 创建日期：2026-12-19
- 最近重计划：无

## 1. 可交付结果

生产 GNOME Shell 扩展 `extension/clip-kit@local/` 与 app 侧 D-Bus/spool 桥接：扩展唯一负责剪贴板捕获与写回
（`St.Clipboard`）以及热键/窗口激活定位；app 导出 `org.clipkit.ClipKit` 并调用扩展
`org.clipkit.ClipKit.Extension`；提供幂等本地安装脚本 `scripts/install-gnome.sh`；隔离 headless GNOME Shell
端到端测试全通过；生产代码无 `wl-copy`/`wl-paste` 调用。

## 2. 范围

### 包含

- 扩展：metadata、`schemas/`、捕获（MIME 优先级/代际/大小/密码提示跳过）、写回、`toggle-panel` 热键、
  `ActivatePanel`（`global.get_window_actors()` + `wm_class` 匹配 + `activate`/`move_frame`）、异常隔离、
  内容不落日志。
- Spool 传输：`$XDG_RUNTIME_DIR/clip-kit/spool` 权限/命名/校验/清理。
- App bridge：zbus 服务、扩展 client、`GetInfo` 握手、离线监测、写回与 WriteGuard 联动、超时处理。
- `scripts/install-gnome.sh`（`--dry-run`/`--uninstall`/冲突只读告警/autostart/enabled-extensions）。
- 隔离测试脚本与 `make test-gnome-isolated`（E1–E10）；安装脚本隔离测试 `make test-install-gnome`。

### 明确不包含

- GPUI 面板 UI 与窗口生命周期（MOD-003）。
- 真实物理热键与用户注销重登验收（MOD-004 Demo）。
- Flatpak/FD passing/其他桌面 backend（M1）。

## 3. 依赖与准备度

- 前置模块：MOD-001（默认要求 verified）。
- 外部依赖：GNOME Shell 51.2（测试用隔离 headless shell）、glib-compile-schemas、PyGObject、Xwayland `xsel`
  （仅测试夹具，不是生产依赖）。
- 阻塞性未知：无（真实物理热键/多屏/大图 30MB 性能在实现与 MOD-004 真机 Demo 中验证；大负载走 spool 文件）。
- 进入 ready 的依据：规格 10/12/70/72 与 spike 备忘；用户架构与“全走扩展、无 wl-copy/wl-paste”决策。

## 4. Demo 契约

### 前置条件

- MOD-001 verified；Phase 3 实现完成。

### 命令或操作步骤

1. `make verify`。
2. `make test-gnome-isolated`（脚本在 `dbus-run-session` 外层导出临时 XDG 目录，启动 headless GNOME Shell 51.2，
   安装真实扩展与 app，运行 E1–E10；PATH 注入失败的 wl-copy/wl-paste stub，测试前后断言真实 dconf 哈希、
   真实 `enabled-extensions`、真实扩展目录不变）。
3. `make test-install-gnome`（隔离验证安装脚本 gsettings 失败保护、dry-run 冲突告警、安装/幂等重装/卸载、
   真实 dconf 不变）。

### 预期可观察结果

- E1–E10 全部 PASS：扩展加载与握手、热键注册、捕获文本/图片、去重顺序、写回与自写回抑制、激活/定位、扩展离线状态、
  spool 清理、单实例、真实环境隔离校验。
- 测试日志与输出不含标记文本内容；生产代码/扩展无 `wl-copy`/`wl-paste` 调用。
- `--dry-run` 输出安装步骤且检测旧配置仅告警不修改；真实用户配置零改动。

### 不适用 UI 时的替代证据

- `make test-gnome-isolated` 输出摘要、真实 dconf 哈希校验输出、安装脚本 dry-run 输出、独立评审记录。

## 5. 验收条件

- [x] AC1：扩展在 GNOME Shell 51.2 加载无 JS 错误；schema 位于 `schemas/` 并编译；E1；证据：E2
- [x] AC2：`toggle-panel` 注册成功（`_allowedKeybindings == 3`）且回调调用 app `Toggle`；E1/E6；证据：E2
- [x] AC3：扩展捕获文本/图片经 spool + D-Bus 入库；去重/顺序正确；E2/E3/E4；证据：E2
- [x] AC4：写回只走 `St.Clipboard.set_content`，写回后历史不新增不重排（WriteGuard/hint）；E5；证据：E2
- [x] AC5：`ActivatePanel` 按 `wm_class == org.clipkit.ClipKit` 找到窗口并 `activate`，将窗口居中到焦点显示器；E6；证据：E2
- [x] AC6：扩展离线/协议不匹配时 app 状态正确、写回失败无回退；spool 校验/清理/隔离断言通过；E7/E8/E10；证据：E2
- [x] AC7：安装脚本幂等、dry-run 安全、冲突只告警、uninstall 可回滚；无 root/旧配置修改；证据：E2
- [x] AC8：`make verify`、`make test-gnome-isolated` 通过；隐私标记不出现在日志；独立评审问题已处置；证据：E2

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-19 — in_progress

- 来源：agent
- 代码版本：dirty working tree（初始仓库尚无 commit）
- 状态变化：ready → in_progress
- Demo 验收变化：无变化（—）
- 用户决定与继续授权：用户 E3 接受 MOD-001 并授权继续 MOD-002
- 命令或操作：开始实现 `extension/clip-kit@local/`、spool、D-Bus bridge/extension client、`scripts/install-gnome.sh` 与隔离 headless GNOME Shell 集成测试
- 预期结果：完成 Phase 3 全部任务并通过隔离测试、`make verify`、独立评审
- 实际结果：进行中
- 质量门禁：待运行
- 独立评审：待阶段完成后执行
- 遗留缺口与下一动作：完成后 Demo 并暂停等待用户验收

### E2 — 2026-12-19 — demo

- 来源：agent
- 代码版本：dirty working tree（初始仓库尚无 commit，全部文件 untracked）
- 状态变化：in_progress → demoable
- Demo 验收变化：— → pending
- 用户决定与继续授权：无（等待用户验收；未授权进入 MOD-003）
- 命令或操作：
  - `make verify`（50 个单测 + 1 ignored 集成测试 + check/fmt/clippy/release build）
  - `make security`
  - `make test-gnome-isolated`（隔离 headless GNOME Shell 51.2 + 真实生产扩展 + 真实生产 bridge/worker + GPUI probe 窗口 + PATH wl-copy/wl-paste stub）
  - `make test-install-gnome`（隔离安装脚本 gsettings 失败保护、dry-run 冲突告警、安装/幂等重装/卸载）
  - 证据输出保留在 `/tmp/gnome-iso-final.out`、`/tmp/install-final.out`、`/tmp/clip-kit-verify-p3b.out`（不进入仓库）
- 预期结果：上述命令全部退出 0；E1–E10 与安装脚本检查通过；真实 dconf/扩展目录/wl-clipboard 隔离断言通过；日志不含标记文本；生产代码无内部 panic/wl-clipboard 调用。
- 实际结果：
  - `make verify` 退出 0：50 passed; 0 failed（含 spool 安全、bridge/spool/worker 单测、CaptureFromSpool）；release build 通过（25.43s）。
  - `make security` 退出 0：`advisories ok, bans ok, licenses ok, sources ok`。
  - `make test-gnome-isolated` 退出 0，全部 PASS：
    - 生产扩展加载；`[clip-kit] extension enabled keybinding=true allowed=3`（E1/AC2）；
    - Rust 集成测试通过：E2 文本捕获与中文、E4 去重/置顶顺序、E3 PNG+JPEG 捕获与 0600 权限/缩略图、E5 写回与自写回抑制（无 HistoryChanged、顺序不变，随后外部复制同内容移到顶部证明 WriteGuard 被消费）、E6 GPU probe 窗口被找到并激活且 `panel activated ... center_requested=true moved=true target=420,106 after=420,106`（移动后坐标与目标一致）、E8 错误大小/越界路径/symlink spool 拒绝、E7 禁用扩展后 watcher 报告 offline、写回失败并 CancelWrite（重新启用后同内容外部复制可正常置顶）、重新启用后捕获恢复、E9 第二个 AppServer 返回 `AlreadyRunning` 且 `toggle_running_app` 送达 Toggle；
    - 生产二进制：启动 D-Bus 服务、`clip-kit toggle` exit 0、重复启动 exit 0 并记录 `already_running`、SIGTERM 优雅退出 exit 0；
    - spool 目录为空；日志/输出无 `SECRET_MARKER_CLIPKIT`；shell 日志无 JS 错误；
    - 真实 dconf 哈希、真实 enabled-extensions、真实扩展目录均未变化；PATH stub 确认未调用 `wl-copy`/`wl-paste`。
  - `make test-install-gnome` 退出 0：`ALL_INSTALL_CHECKS_PASSED`；gsettings 读取失败时拒绝修改配置；dry-run 只读且告警 legacy `clip-board@local` 冲突；安装/幂等重装（enabled-extensions 中 uuid 仅 1 次）/卸载通过；卸载后保留 binary/data；真实 dconf 与 enabled-extensions 不变。
  - 生产代码审计：非测试区无 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`；`src/` 无 `wl-copy`/`wl-paste`/`Command::new`。
  - 独立评审（只读 subagent）报告 P0 0 项、P1 3 项、P2 11 项、P3 5 项；本阶段修复：
    - P1-1 安装脚本 gsettings 读取/解析失败即中止，不再覆盖用户 enabled/disabled 列表（并加失败 stub 测试）；
    - P1-2 扩展移除 `/tmp` 回退，校验 `XDG_RUNTIME_DIR` `spool` 目录属主/0700/非 symlink，不满足拒绝捕获/写回；
    - P1-3 watcher 在 owner 出现时 `GetInfo` 握手，协议不匹配 warn 并报 offline（集成测试验证 online/offline 切换）；
    - P2-1 SetClipboard 独立 Cancellable + 4s 超时 + pending 请求集合，disable 取消并清理 spool/timer；分块限长读取；stat 失败删除 spool；
    - P2-2 capture generation 贯穿 spool 写入/D-Bus 发送；
    - P2-3 spool Rust `O_NOFOLLOW`+fstat+属主/大小校验+失败必删、目录非 symlink/属主/0700 校验、文件名 `s-*.bin` 限制，扩展侧分块限长读取与 canonical 校验；
    - P2-4 移除 D-Bus activation service 安装，扩展 `Toggle` 与 CLI `toggle` 使用 `NO_AUTO_START`，与“未运行不自动拉起”语义一致；
    - P2-5 新增 `write_back_with_guard` 在失败时发送 `CancelWrite` 与 `ExtensionWriteResult`，集成测试验证取消后同内容可正常入库；
    - P2-6 `Capture` D-Bus 线程只做参数/元数据快速校验，`CaptureFromSpool` 交由 worker 读取/解码/删除/入库；
    - P2-7 watcher 返回可关闭句柄（关闭连接+2s join 超时），AppServer 启动/停止超时，main 注册 SIGTERM/SIGINT 优雅关闭并 join drain 线程；
    - P2-8 扩展仅在 `move_frame` 执行后记录实际 `moved/target/after` 坐标，集成测试断言 target==after（420,106）；
    - P2-9 扩展日志输出 `_allowedKeybindings['toggle-panel']` 实际值，隔离测试断言 allowed=3；
    - P2-10 E5 严格断言无 HistoryChanged 且外部同内容复制置顶证明 guard 消费；测试文本改用 `SECRET_MARKER_CLIPKIT_*` 并扫描所有日志；PATH 注入失败的 wl-copy/wl-paste stub 并由 wrapper 断言未调用；
    - P2-11 wrapper 按真实 XDG_CONFIG_HOME 校验 dconf、gsettings 读取失败即失败、比较真实扩展目录哈希、前置检查 cargo/zenity/PyGObject；清理 xsel 夹具；
    - P3 项：扩展日志去除 `e.message`/路径并限流、过期 pendingWrite 清理；安装脚本 Desktop Exec 转义/原子写/临时目录编译后替换/gsettings 写入失败非零/卸载清理 disabled-extensions/dry-run 兼容；spool `InvalidSize`/有效 UID/文件名后缀；AppService 参数校验先于 paused、warn 日志；重复启动 exit 0；扩展不再请求旧式 `TEXT`；E3 增加 JPEG 与 0600 权限、E8 增加 symlink SetClipboard、E9 增加真实二进制 CLI/单实例/SIGTERM 测试、bridge 单元测试环境缺失才跳过；文档/规格/context/lib 注释同步。
  - 遗留（已记录 `93`）：IMP-002 zbus 5.19/6.7 共存；IMP-001 CI apt 列表待真实 Actions；IMP-003 rustsec EOL；IMP-004 清理路径复查；IMP-005 写回读取解码优化；IMP-006 UI 状态归 MOD-003；IMP-007 GJS spool open TOCTOU 残余；IMP-008 disable-during-SetClipboard 时序与真机物理热键/焦点/多屏归 MOD-004。
- 质量门禁：`make verify` 通过；`make security` 通过；`make test-gnome-isolated` 通过；`make test-install-gnome` 通过。
- 独立评审：已执行；所有 P1/P2 与可修 P3 已修复并复测；延期项记入 `93-improvements-review.md`。
- 遗留缺口与下一动作：MOD-002 进入 `demoable + pending`，按交付规则立即停止；已知 headless 无法覆盖物理 `Super+Shift+V` 回调与真实会话焦点（留 MOD-004 真机 Demo）；等待用户验收（接受 / 要求修改），验收并授权后再开始 MOD-003。

### E3 — 2026-12-19 — acceptance

- 来源：user
- 代码版本：同 E2（dirty working tree，初始仓库尚无 commit，全部文件 untracked）
- 状态变化：demoable → verified
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：
  - 接受 MOD-002 E2 Demo，并明确授权继续 Phase 4 / MOD-003（GPUI 面板 UI）；
  - 关于 D-Bus activation service（IMP-009）：决定保持现状、不恢复 D-Bus service，继续采用 `NO_AUTO_START` 与“app 未运行时仅提示服务未运行”的语义。
- 命令或操作：用户审阅 E2 证据并选择“接受并授权继续 MOD-003”与“保持现状（不恢复）”
- 预期结果：MOD-002 关闭（verified），IMP-009 按用户决定关闭，开始 MOD-003 Phase 4 实现
- 实际结果：已接受并授权继续
- 质量门禁：`make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome` 通过（见 E2）
- 独立评审：E2 已记录有效问题修复与延期项
- 遗留缺口与下一动作：MOD-002 verified；开始 Phase 4 / MOD-003；真实物理热键/焦点仍留 MOD-004 真机 Demo

### E4 — 2026-12-25 — zbus 6 migration

- 来源：user（要求将直接依赖 zbus 更新到 6.8 并完成适配）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户要求更新 zbus 并做适配
- 命令或操作：`cargo remove zbus` + `cargo add zbus@6.8.0 --no-default-features --features default-rt,proxy,service,tracing`（兼容更新 `libc 0.2.192`、`thiserror 2.0.24` 一并保留）；适配 `src/bridge.rs`、`src/ui/runtime.rs` 测试与 `tests/gnome_bridge.rs` 到 zbus 6 async API，使用专用线程内 `zbus::block_on` 保持同步桥接口；更新 `docs/specs/11-runtime-core.md`、`99-key-decisions.md` D16、`93-improvements-review.md` IMP-002 与 AI 上下文
- 预期结果：应用直接依赖 zbus 6.8.0，`AppServer`/`ExtensionWatcher`/`ExtensionClient`/`toggle`/写回与隔离测试行为不变；`Cargo.lock` 保留 gpui 依赖链传递的 zbus 5.19 且安全门禁通过
- 实际结果：`make verify` 通过（112 tests，debug/release 构建成功）；`make test-gnome-isolated` 退出 0（全部 PASS，含扩展加载/事件 watcher、Rust bridge 端到端、禁用/重建、CLI/单实例、生产二进制 SIGTERM、日志与隔离断言）；`make security` 输出 `advisories ok, bans ok, licenses ok, sources ok`（zbus 5.19 仅为 gpui 依赖链传递依赖，重复版本仅 warn）
- 质量门禁：`make verify`、`make test-gnome-isolated`、`make security` 通过
- 独立评审：未单独执行（仅依赖版本迁移与等价 API 适配）
- 遗留缺口与下一动作：待上游 gpui 依赖链统一到 zbus 6 后可移除传递的 zbus 5.19；MOD-002 保持 verified
