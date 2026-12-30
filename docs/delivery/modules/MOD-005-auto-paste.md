# MOD-005 — auto-paste

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：Post-M0 增量
- 规格：[31-auto-paste.md](../../specs/31-auto-paste.md)、[12-gnome-integration.md](../../specs/12-gnome-integration.md)、
  [30-ui.md](../../specs/30-ui.md)、[70-security.md](../../specs/70-security.md)、[72-testing-strategy.md](../../specs/72-testing-strategy.md)
- 实施计划：[31-auto-paste.md §10](../../specs/31-auto-paste.md)（Phase 1–3）
- 创建日期：2026-12-30
- 最近重计划：无

## 1. 可交付结果

点击条目 / `Enter` / `Alt+1..9` 写回剪贴板后，GNOME Shell 扩展恢复先前焦点窗口、严格校验焦点仍是目标窗口，
再用 Clutter 虚拟键盘注入按 `WM_CLASS` 解析的粘贴快捷键，直接在目标应用光标/选区粘贴；任何取消条件成立时
零按键注入并回退手动 `Ctrl+V`，剪贴板保留已写回内容，历史不新增/不重排。`auto-paste=false` 完全恢复 M0 手动粘贴。

## 2. 范围

### 包含

- 扩展 schema 三键：`auto-paste`（默认 `true`）、`default-paste-keybinding`（默认 `<Control>v`）、
  `paste-keybindings`（默认终端 `Shift+Ctrl+V`/`Shift+Insert` 规则）。
- 纯函数模块 `extension/clip-kit@local/autopaste.js`：accelerator 解析、evdev keycode 映射、`WM_CLASS` 匹配、
  按键序列生成；GJS 单测 `scripts/test_autopaste.js`。
- 扩展目标窗口跟踪、`ActivatePanel` 前捕获、pendingPaste/generation、焦点恢复与有界确认、稳定等待、
  同步复核与惰性虚拟键盘注入、取消/清理/日志脱敏。
- 隔离 headless 测试（schema 默认值、`auto-paste=true` 无目标跳过、`auto-paste=false` 现有链路全部通过）、
  安装脚本 schema 默认值断言，以及规格/README/上下文交付同步。

### 明确不包含

- D-Bus 协议变更、`SetClipboard` 签名变更、`PROTOCOL_VERSION` 升级、App 写回/WriteGuard/160 ms 关闭逻辑改动。
- 逐字符虚拟键盘输入、剪贴板文本合成、`notify_keyval`、`ydotool`/`wtype`/uinput/portal/root 权限。
- 配置 UI、非 GNOME 桌面、终端 `WM_CLASS` 自动探测（终端按默认 schema 或用户配置）；GUI 内点击切换/修改
  auto-paste 配置列为后续优化（`93-improvements-review.md` IMP-018）。

## 3. 依赖与准备度

- 前置模块：MOD-001/002/003/004（均 verified）。
- 外部依赖：GNOME Shell 51（真实会话 Demo 需用户配合并先备份/恢复配置；隔离红线见 `AGENTS.md`）。
- 阻塞性未知：headless 无真实 keyboard seat，按键送达与真实终端/焦点竞争必须在真实会话 Demo 验证。
- 进入 ready 的依据：`docs/specs/31-auto-paste.md`（用户确认的权威规格）与 2026-12-30 真实会话虚拟键盘探针。

## 4. Demo 契约

### 前置条件

- `make verify`、`make test-gnome-isolated`、`make test-install-gnome` 通过。
- 真实会话 Demo 前与用户确认，备份并恢复 `enabled-extensions`/`disabled-extensions`/dconf 基线，严格遵守隔离红线。

### 命令或操作步骤

1. 自动化：`make verify`、`make test-gnome-isolated`、`make test-install-gnome`。
2. 真实会话（用户配合，见 31 §9.1）：
   - 普通文本输入框：点击条目 / `Enter` / `Alt+数字` 后内容直接出现在光标处，剪贴板仍为该项，历史不新增不重排；
   - 终端按 `WM_CLASS` 配置 `Shift+Ctrl+V` 成功；
   - `auto-paste=false` 恢复手动 `Ctrl+V`；
   - 目标窗口关闭 / 焦点被第三窗口抢走：不注入、无错误粘贴；
   - 待粘贴期间外部复制：不注入新内容；
   - 写回失败：面板不关闭、toast 正常、无注入；
   - 日志无剪贴板文本/窗口标题；扩展 disable 后无延迟注入；
   - 图片条目粘贴到支持图片粘贴的目标（不支持目标回退手动）。

### 预期可观察结果

- 自动粘贴成功仅记录 `[clip-kit] auto_paste write_id=<n> ok=true reason=injected`；取消记录
  `ok=false reason=<no_target|focus_mismatch|target_minimized|invalid_shortcut|device_unavailable|clipboard_changed|disabled|superseded|panel_opened|inject_failed>`，
  日志不含内容/标题/搜索词/异常明文。
- 取消时零按键注入，剪贴板保留已写回内容；`auto-paste=false` 不创建虚拟键盘、不恢复焦点、不注入。

### 不适用 UI 时的替代证据

- 纯函数 GJS 测试输出、隔离 headless 测试摘要、安装脚本 schema 断言、`make verify` 输出。

## 5. 验收条件

- [x] AC1：schema 三键存在且默认值正确（`auto-paste=true`、`default-paste-keybinding='<Control>v'`、
  `paste-keybindings` 含终端默认规则）；accelerator/keycode/WM_CLASS 解析纯函数与 GJS 单测通过；证据：E1
- [x] AC2：扩展实现目标窗口跟踪、焦点恢复/严格校验、pending/generation、取消清理、惰性虚拟键盘 evdev 注入与
  日志枚举；不新增 D-Bus 方法/不改 `SetClipboard`/不升级协议；隔离 headless 下 `auto-paste=true` 无目标只记
  `no_target` 不崩溃，`auto-paste=false` 现有 E1–E10 全通过且日志无标记内容；证据：E1
- [x] AC3：`make verify`、`make test-gnome-isolated`、`make test-install-gnome` 通过；同步 00/10/11/12/30/70/72/
  99/README/context/交付看板；证据：E1
- [x] AC4：真实会话 Demo（31 §9.1 全部场景）通过；证据：E2/E3/E4（含用户确认的图片粘贴与 `auto-paste=false`
  手动粘贴，以及用户决定不真机实测写回失败、由 Rust mock 与隔离/代码评审覆盖的残余场景）
- [x] AC5：独立评审结论与遗留项处置；证据：E3（审查扩展与 `panel.rs`，修复 2 项有效问题，剩余项记录于 §7/93）

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-30 — verification

- 来源：agent
- 代码版本：dirty working tree（基于 `aa688d6`，保留用户未提交的隔离红线与 31/D20 文档改动）
- 状态变化：ready → in_progress（真实会话 Demo 尚未运行）
- Demo 验收变化：—（未进入 demoable）
- 用户决定与继续授权：用户明确要求按 `docs/specs/31-auto-paste.md` 实现正式功能并同步文档；真实会话 Demo 需另行确认配合
- 命令或操作：
  - `gjs -m scripts/test_autopaste.js`（31 项纯函数断言）
  - `make verify`
  - `make test-gnome-isolated`（含自动粘贴纯函数测试、schema 默认值、`auto-paste=true` 无目标跳过、`auto-paste=false` 下现有完整链路与隔离校验）
  - `make test-install-gnome`（含 schema 三键默认值与隔离校验）
- 预期结果：全部门禁退出 0；无 JS 错误；日志不含标记文本；真实 dconf/enabled-extensions/扩展目录/数据不变
- 实际结果：
  - `gjs -m scripts/test_autopaste.js` 全部 PASS（31/31）。
  - `make verify` 退出 0：112 passed / 0 failed + check/fmt/clippy/release build。
  - `make test-gnome-isolated` 退出 0：`schema_autopaste_defaults` PASS、`autopaste_no_target_skips` PASS
    （`auto_paste write_id=900 ok=false reason=no_target`）、`auto-paste=false` 下现有 E1–E10 全部 PASS、
    `shell_log_no_js_errors` clean、`no_content_in_logs` PASS、真实 dconf/enabled-extensions/扩展目录/clip-kit 数据
    与 no-wl-clipboard 断言均为 yes。
  - `make test-install-gnome` 退出 0：`ALL_INSTALL_CHECKS_PASSED`，真实配置零改动。
- 质量门禁：`make verify` / `make test-gnome-isolated` / `make test-install-gnome` 通过
- 独立评审：尚未执行
- 遗留缺口与下一动作：真实会话 Demo（AC4）需用户确认后在备份/恢复流程下执行 31 §9.1 清单；随后补独立评审（AC5）并等待用户验收

### E2 — 2026-12-30 — verification（真实会话反馈修复）

- 来源：用户真实会话反馈 + agent 修复
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress（真实会话 Demo 尚待复验）
- Demo 验收变化：—（未进入 demoable）
- 用户决定与继续授权：用户反馈 kitty/firefox/wechat 自动粘贴正常、`Alt+1/2` 只进剪贴板不粘贴、随后一次 `modifier_held` 回归导致 Enter 也失效；授权继续修复与安装
- 命令或操作：
  - 日志检查：`write_id=15/16/17` 对应用户 Alt+1 重试，写回成功且 `auto_paste ok=true reason=injected`；`write_id=13` 为 `auto-paste=false` 测试（无 auto_paste 行，符合预期）
  - 隔离 headless 探测 `global.display.get_compositor_modifiers()`：恒返回 `0x40`（MOD4_MASK），与真实按键状态无关；据此移除扩展侧修饰键检测（该检测曾误报 `modifier_held`）
  - 面板 UI 修复：`PanelView` 在 `Alt+1..9` 快选时若 `window.modifiers().modified()` 为真，暂存待写回条目并在 `on_modifiers_changed` 检测修饰键全部释放后再 `start_write_back`；新增组件测试 `panel_quick_select_waits_for_modifiers_release`
  - `make verify`：113 passed / 0 failed + check/fmt/clippy/release build；重新安装最新二进制与扩展
- 预期结果：Enter/点击恢复正常自动粘贴；`Alt+1..9` 在 Alt 释放后写回，自动粘贴注入不再叠加修饰键
- 实际结果：自动化门禁通过；安装完成（扩展已回退错误检测、UI 等待修饰键释放）；用户注销重登后真实会话复验正常（当前会话 `write_id=1..5` 全部 `ok=true reason=injected`，无 `modifier_held`、无 JS 错误，Enter/点击/`Alt+1..9` 均可自动粘贴）
- 质量门禁：`make verify`（113 tests）通过；隔离探测真实 dconf/enabled-extensions 未变化
- 独立评审：尚未执行
- 遗留缺口与下一动作：见 §7（真机剩余取消场景、独立评审与用户验收）

### E3 — 2026-12-30 — verification + review

- 来源：agent（隔离测试补齐、代码评审修复、真机 no_target 验证）
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress（AC5 完成；AC4 仍缺部分真机场景与用户验收）
- Demo 验收变化：—（未进入 demoable）
- 用户决定与继续授权：用户要求继续收尾 MOD-005 按 `docs/ai/next-session-prompt.md` 推进
- 命令或操作：
  - 隔离 headless 测试新增 4 条自动粘贴取消路径：
    - `autopaste_invalid_shortcut_skips`：临时 XDG/schema 设置非法 `default-paste-keybinding`，通过
      `ActivatePanel('zenity')` 聚焦目标后 `SetClipboard`，断言 `auto_paste write_id=903 ok=false reason=invalid_shortcut`、
      无 `ok=true`、spool 清理；
    - `autopaste_disable_cancels_pending`：pending 期间通过 D-Bus `DisableExtension`，断言
      `write_id=904 ok=false reason=disabled`、无注入、重新启用成功；
    - `autopaste_clipboard_changed_skips`：pending 期间用 Xwayland `xsel` 外部写剪贴板，断言
      `write_id=905 ok=false reason=clipboard_changed`、无注入；
    - `autopaste_panel_opened_cancels_pending`：pending 期间再次 `ActivatePanel`，断言
      `write_id=906 ok=false reason=panel_opened`、无注入；
    - `no_content_in_logs` 增加上述合成标记（均未出现在日志中）。
  - 真机隔离合成数据实例（cua-kit 隔离 XDG，先停止真实 clip-kit、测试后通过 systemd 用户瞬态单元恢复；
    未修改真实 `enabled-extensions`/dconf）：`zenity --entry --timeout=3` 作为焦点目标 → 打开面板 → 等待目标关闭 →
    Enter 写回，日志 `writeback ok=true`、`panel_closed`，shell 日志 `auto_paste write_id=1 ok=false reason=no_target`；
    测试前后真实 dconf 哈希与 `enabled-extensions` 均未变化，真实 clip-kit 进程已恢复。
  - 代码评审（扩展 `extension.js`/`autopaste.js` + `src/ui/panel.rs`）发现并修复：
    1. `PanelView::pending_quick_select` 在 `Alt+数字` 暂存后，若用户改走其它写回/搜索/过滤/多选 Esc 路径，
       修饰键释放时会触发过期写回；现于 `start_write_back`、`on_query_changed`、`set_kind_and_focus`、
       `close_action` 清理 pending，新增组件测试 `panel_other_activation_cancels_pending_quick_select`；
    2. 扩展虚拟键盘 `notify_key` 注入异常后未清空缓存设备引用，后续尝试会复用失效设备；现在异常时置空
       `_virtualKeyboard` 以允许下次惰性重建。
  - `make verify`（114 passed / 0 failed + check/fmt/clippy/release build）；
    `make test-gnome-isolated`（全部自动粘贴新增用例 PASS，真实 dconf/enabled-extensions/扩展目录/数据/
    no-wl-clipboard 断言不变）。
- 预期结果：四条隔离取消路径日志枚举精确且零注入；真机关闭目标只记 `no_target`；评审发现问题修复且不回归
- 实际结果：全部通过，详见上；评审未发现其它有效功能缺陷（`focus_mismatch` 真机时序尝试 2 次均在焦点切换前
  完成注入，未作为已验证证据）
- 质量门禁：`make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome`
  （`ALL_INSTALL_CHECKS_PASSED`，真实 dconf/enabled/数据/autostart 不变）均通过
- 独立评审：已完成（审查范围：焦点/目标校验、pending/generation、owner-changed、定时器清理、日志脱敏、
  修饰键延后写回与资源释放）；修复项见上，无新增延期项
- 遗留缺口与下一动作：见 §7（真机 `focus_mismatch`/`target_minimized`/写回失败/图片粘贴/用户验收）

### E4 — 2026-12-30 — user confirmation

- 来源：用户真实会话反馈与决定
- 代码版本：dirty working tree（E3 之后无代码改动，仅文档更新）
- 状态变化：in_progress → demoable
- Demo 验收变化：— → pending（停止并等待用户验收，不自行标记 verified）
- 用户决定与继续授权：
  - 用户确认「图片条目粘贴到支持图片的目标」已实际验证可用；
  - 用户确认「`auto-paste=false` 手动粘贴体验」已实际验证可用；
  - 用户明确决定不单独真机测试「写回失败/扩展离线」场景（该场景由 Rust mock 测试覆盖面板保持打开、错误 toast、
    无注入；扩展离线时不参与写回也不会有 `auto_paste` 日志）。
- 命令或操作：用户真实会话手工验证（图片条目粘贴、`auto-paste=false` 手动 `Ctrl+V`）
- 预期结果：图片直接粘贴且剪贴板/历史不变；`auto-paste=false` 写回后仅进剪贴板、需手动 `Ctrl+V`，日志无 `auto_paste` 行
- 实际结果：用户确认两项均符合预期；写回失败真机场景经用户决定不测，以现有 mock/评审证据记录残余风险
- 质量门禁：沿用 E3 通过的 `make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome`
- 独立评审：AC5 已完成（见 E3）；P2 延期项 `IMP-016` 关闭、`IMP-017` 仅余用户验收
- 遗留缺口与下一动作：Demo 验收设为 `pending` 并停止；等待用户正式接受或提出修改；`IMP-018`（GUI 内配置
  auto-paste）保持 open，另行设计

### E5 — 2026-12-30 — user acceptance

- 来源：用户明确验收决定
- 代码版本：dirty working tree（E3 之后无代码改动，仅文档更新）
- 状态变化：demoable → verified
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：用户明确「确认接受 MOD-005 并标记 verified」
- 命令或操作：用户审阅 MOD-005 E1–E4 证据后确认接受
- 预期结果：全部 AC 有证据、门禁通过、独立评审完成、用户接受 Demo
- 实际结果：AC1–AC5 全部满足；`make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome`
  通过；用户接受 Demo；MOD-005 标记 verified
- 质量门禁：沿用 E3 通过的 `make verify`（114 tests）、`make test-gnome-isolated`、`make test-install-gnome`
- 独立评审：AC5 已完成（见 E3）；`93 IMP-016`、`IMP-017` 关闭
- 遗留缺口与下一动作：无；`IMP-018`（GUI 内配置 auto-paste）保持 open，另行设计排期

## 7. 遗留事项（截至 2026-12-30）

已由用户真机验证：
- kitty / Firefox / WeChat 普通自动粘贴正常（`write_id=1..5` 均 `ok=true reason=injected`）；
- Enter / 点击 / `Alt+1..9` 在修复 Alt 未释放叠加问题后复验正常（最新会话 `write_id=1..5` 全部
  `ok=true reason=injected`，无 `modifier_held`、无 JS 错误）；
- `auto-paste=false` 手动粘贴体验由用户确认真机可用（写回成功且未产生 `auto_paste` 行，需手动 `Ctrl+V`）；
- 图片条目粘贴到支持图片的目标由用户确认真机可用（E4）。

已完成/补充验证（E3）：
1. `invalid_shortcut`：隔离 headless 用临时 XDG + 非法 `default-paste-keybinding` 覆盖，断言
   `reason=invalid_shortcut`、无注入（`autopaste_invalid_shortcut_skips`）。
2. `clipboard_changed`：隔离 headless 待粘贴期间用 Xwayland `xsel` 外部复制，断言
   `reason=clipboard_changed`、无注入（`autopaste_clipboard_changed_skips`）。
3. 扩展 disable pending：隔离 headless pending 期间 `DisableExtension`，断言 `reason=disabled`、
   无注入、可重新启用（`autopaste_disable_cancels_pending`）。
4. `panel_opened`：隔离 headless pending 期间再次 `ActivatePanel`，断言 `reason=panel_opened`、
   无注入（`autopaste_panel_opened_cancels_pending`）。
5. 目标关闭（真机）：cua-kit 隔离合成数据实例 + `zenity --entry --timeout=3` 目标自动关闭后写回，
   日志 `auto_paste write_id=1 ok=false reason=no_target`，写回成功、面板正常关闭，真实 dconf/
   `enabled-extensions` 不变，真实 clip-kit 进程恢复。
6. AC5 独立评审：已完成，修复 `pending_quick_select` 过期路径与虚拟键盘异常后缓存失效两项，见 E3。

残余场景处置（E4/E5，用户确认/决定并接受验收；Demo 验收 accepted，状态 verified）：
1. 真机写回失败/扩展离线：用户明确决定不单独真机测试；Rust mock 覆盖面板保持打开、`写回失败：扩展未连接`
   toast 与无注入，扩展离线不参与写回也不会产生 `auto_paste` 行。
2. 真机 `focus_mismatch` / `target_minimized`：由代码评审与隔离取消路径（`panel_opened`/`invalid_shortcut`/
   `clipboard_changed`/`disabled`）覆盖；真机时序尝试 2 次均在焦点切换生效前完成注入，不作为已验证据。
3. 取消路径日志隐私：隔离测试检查 `no_target`/`invalid_shortcut`/`disabled`/`clipboard_changed`/`panel_opened`
   合成标记均未落入 shell/probe/zenity/test/service 日志，只记录 `write_id`/`ok`/`reason`。
4. AC4 / Demo：用户已接受 Demo（E5），MOD-005 标记 verified；`IMP-018`（GUI 内配置 auto-paste）保持 open，
   需另行设计 app↔extension 配置接口。

自动化测试补充建议（后续恢复时）：
- 若用 cua-kit 真机自动化，务必使用隔离 `XDG_DATA_HOME` 的合成数据实例（`scripts/demo-seed.py`），临时停止
  真实 clip-kit 进程后在结束后恢复，测试用合成剪贴板标记（会临时覆盖系统剪贴板）；禁止修改真实
  `org.gnome.shell enabled-extensions`/`disabled-extensions`/dconf（遵守 AGENTS 隔离红线）。
