# MOD-006 — auto-paste-config-ui

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：Post-M0 增量
- 规格：[31-auto-paste.md](../../specs/31-auto-paste.md)、[12-gnome-integration.md](../../specs/12-gnome-integration.md)、
  [30-ui.md](../../specs/30-ui.md)、[70-security.md](../../specs/70-security.md)、[72-testing-strategy.md](../../specs/72-testing-strategy.md)
- 实施计划：[MOD-006 对应 93 IMP-018](../../specs/93-improvements-review.md)
- 创建日期：2026-12-30
- 最近重计划：无

## 1. 可交付结果

用户无需运行 gsettings，可在 clip-kit 面板头部点击 `[配置]` 打开设置浮层，直接切换自动粘贴开关并编辑默认快捷键与
按应用 `WM_CLASS|accelerator` 规则；保存由 GNOME 扩展校验后写入 schema，失败时保留草稿并显示固定错误。
应用侧不直接访问 GSettings/dconf，自动粘贴行为继续完全由扩展执行。

## 2. 范围

### 包含

- 扩展 D-Bus 接口新增 `GetAutoPasteConfig` / `SetAutoPasteConfig`，协议 `PROTOCOL_VERSION` 升级到 2；
  扩展校验默认快捷键与每条 `WM_CLASS|accelerator`，返回 JSON 结果/错误枚举。
- `autopaste.js` 纯函数：绑定项校验/规范化，GJS 单测覆盖。
- Rust bridge 配置类型、客户端方法、错误映射；扩展操作线程的配置读写任务与 UI 结果事件。
- 面板头部 `[配置]` 与设置浮层：自动粘贴开关、默认快捷键按键录制框、按应用快捷键列表（WM_CLASS 输入 +
  录制框 + 添加/重录/删除，底层仍输出 `WM_CLASS|accelerator`）、加载/保存/错误/离线状态、Esc 优先取消录制否则
  仅关闭浮层；列表快捷键在浮层打开时不触发写回/删除。
- 隔离 headless 配置接口用例（读取默认值、保存后读取回显、非法快捷键/非法绑定拒绝且不改 schema）、
  安装脚本断言、组件级 UI 测试以及 00/12/30/31/99/README/context 与交付看板同步。

### 明确不包含

- 修改全局唤起快捷键 `toggle-panel` 的 GUI、功能键/鼠标侧键快捷键录制、多语言/主题配置界面。
- 直接由 App 写 GSettings/dconf、配置导入导出/同步、自动探测终端 `WM_CLASS`。
- 扩展/App 协议向后兼容旧版本（旧扩展握手失败视为离线，需重新安装扩展并注销重登）。

## 3. 依赖与准备度

- 前置模块：MOD-005 auto-paste（verified）、MOD-003 gpui-panel-ui（verified）、MOD-002 gnome-extension-bridge（verified）。
- 外部依赖：GNOME Shell 51 隔离 headless 测试夹具。
- 阻塞性未知：无；既有真实会话自动粘贴行为不改变。
- 进入 ready 的依据：用户明确提出 IMP-018 需求；D21 决策与 12 §3.8 / 31 §5.1 / 30 §3 规格更新完成。

## 4. Demo 契约

### 前置条件

- `make verify`、`make test-gnome-isolated`、`make test-install-gnome` 通过。
- 本机通过 `make update-local`（或等价安装步骤）安装新二进制与扩展；因协议升级/扩展模块缓存，需注销重登一次。

### 命令或操作步骤

1. 自动化：`gjs -m scripts/test_autopaste.js`、`make verify`、`make test-gnome-isolated`、`make test-install-gnome`。
2. 真实会话（用户配合）：
   - `Super+V` 打开面板 → 点击头部 `[配置]`：显示当前 `auto-paste` 状态、默认快捷键、按应用规则；
   - 点击开关切换后保存 → toast `配置已保存`；写回帖子验证自动粘贴关闭/开启行为一致；
   - 点击默认快捷键录制框直接按组合键（如 `Ctrl+V`/`Shift+Insert`）显示为 `Ctrl+V` 并保存成功；按应用列表新增
     一行（输入 `WM_CLASS` + 录制快捷键）或点击已有行重录/删除后保存成功；
   - 输入非法快捷键（如 `bad-shortcut`）或非法绑定（缺少 `|` / 快捷键非法）保存 → 浮层保留草稿并显示固定错误，
     `gsettings --schemadir ... get` 确认 schema 未被修改；
   - 扩展离线时打开浮层显示不可用提示且不能保存；Esc 只关闭浮层，不关闭面板、不触发列表写回。

### 预期可观察结果

- 保存成功日志无配置内容/错误原文；`gsettings --schemadir <扩展>/schemas get` 的值与 GUI 编辑一致。
- 自动粘贴开关与快捷键规则立即在后续写回中生效（无需刷新 schema 缓存）；扩展重载后值保持。

### 不适用 UI 时的替代证据

- GJS 纯函数测试输出、隔离 headless `GetAutoPasteConfig`/`SetAutoPasteConfig` 断言、组件级 `PanelView` 测试、
  `make verify` 输出。

## 5. 验收条件

- [x] AC1：扩展新增配置 D-Bus 方法并按 D21/12 §3.8 校验写入；`PROTOCOL_VERSION = 2`；
  `GetAutoPasteConfig` 返回当前三键，`SetAutoPasteConfig` 对非法快捷键/绑定返回错误枚举且不修改 schema；证据：E2
- [x] AC2：Rust bridge/扩展操作线程可读写配置并映射错误；面板设置浮层支持开关、默认快捷键、按应用规则编辑与
  加载/保存/取消/Esc/离线/错误状态，列表写回/删除快捷键在浮层打开时被抑制；组件测试覆盖；证据：E2
- [x] AC3：`gjs -m scripts/test_autopaste.js`、`make verify`、`make test-gnome-isolated`、`make test-install-gnome`
  通过；同步 00/12/30/31/70/72/99/README/context/交付看板；证据：E2
- [x] AC4：真实会话与 cua-kit 自动化 Demo（§4）验证通过，用户正式验收；证据：E5/E6/E7/E8
- [x] AC5：独立评审结论与遗留项处置；证据：E2（评审 1 P1 + 3 P2 + 1 P3 全部修复：浮层鼠标穿透/入口守卫、配置请求
  request_id 防过期结果、WM_CLASS/长度校验、GSettings 写入返回值检查与回滚、测试详情脱敏）

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-30 — planning

- 来源：agent
- 代码版本：dirty working tree（基于 `4b01445`）
- 状态变化：ready → in_progress
- Demo 验收变化：—（未进入 demoable）
- 用户决定与继续授权：用户要求「IMP-018 在 GUI 内配置自动粘贴，现在准备做这个吧」
- 命令或操作：无（规格/决策更新：99 D21、00 协议 v2、12 §3.8、31 §5.1、30 §3）
- 预期结果：完成后进入 demoable + pending 等待用户验收
- 实际结果：规格与模块卡片建立，开始实现
- 质量门禁：未运行（文档阶段）
- 独立评审：尚未执行
- 遗留缺口与下一动作：实现扩展配置接口、Rust 桥接与面板浮层，补隔离/组件测试与文档同步

### E2 — 2026-12-30 — verification + review

- 来源：agent
- 代码版本：dirty working tree（基于 `4b01445`）
- 状态变化：in_progress → in_progress（自动化完成；待真实会话 Demo）
- Demo 验收变化：—（未进入 demoable）
- 用户决定与继续授权：用户要求实现 IMP-018；真机 Demo 需用户配合
- 命令或操作：
  - `gjs -m scripts/test_autopaste.js`（新增 normalize/validate 绑定与长度/控制字符/分号拒绝断言，全部 PASS）
  - `make verify`（121 passed / 0 failed + check/fmt/clippy/release build）
  - `make test-gnome-isolated`（含 `extension_protocol_v2`、`config_dbus_get_and_set_roundtrip`、
    `config_dbus_rejects_invalid_without_writing` 全部 PASS；真实 dconf/enabled/扩展目录/data/autostart 不变、无 wl-copy）
  - `make test-install-gnome`（`ALL_INSTALL_CHECKS_PASSED`，真实配置零改动）
  - 独立代码评审（只读）发现 1 P1 + 3 P2 + 1 P3，全部在本阶段修复：浮层背景 `.occlude()` 且行内 pin/delete/关闭
    点击入口加 `settings_open` 守卫（补点击穿透组件测试）；配置加载/保存携带 `request_id` 忽略过期结果（补重开关
    过期 load/save 组件测试）；`autopaste.js` 拒绝含 `;`/控制字符或超长 WM_CLASS 及 >128 字符 accelerator；
    扩展检查 `set_boolean/set_string/set_strv` 返回值并在失败时回滚；隔离测试失败详情不再输出原始配置 JSON。
- 预期结果：自动化门禁全绿且无隐私泄露
- 实际结果：全部通过，详见上
- 质量门禁：`make verify`（121 tests）、`gjs -m scripts/test_autopaste.js`、`make test-gnome-isolated`、
  `make test-install-gnome` 均通过
- 独立评审：已完成并修复全部发现问题
- 遗留缺口与下一动作：需更新本机安装（`make update-local`，协议 v2 需重新安装扩展并注销重登）后按 §4 做真实会话
  Demo（配置浮层开关/快捷键/非法输入/离线/Esc），由用户验收后再标记 `demoable`/`verified` 并关闭 `IMP-018`

### E3 — 2026-12-30 — verification（真机反馈修复）

- 来源：用户真实会话截图反馈 + agent 修复
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress
- Demo 验收变化：—（继续等待真实会话复验）
- 用户决定与继续授权：用户反馈配置浮层中快捷键文本过长会穿出输入框容器；未授权验收
- 命令或操作：设置浮层输入框容器与 `SearchInput` 根节点增加 `overflow_hidden`，长文本/占位符裁剪在框内
- 预期结果：长快捷键或按应用规则文本不再溢出边框
- 实际结果：组件测试 `panel_settings*` 通过；`cargo clippy --all-targets --all-features -- -D warnings` 通过
- 质量门禁：`cargo fmt --all`、`panel_settings` 组件测试、clippy 通过（修复后因待复验未重跑完整门禁）
- 独立评审：E2 已完成；本次为单点样式修复
- 遗留缺口与下一动作：运行 `make update-local` 重建并重启后复验浮层显示，再继续 MOD-006 §4 真实会话 Demo

### E4 — 2026-12-30 — verification（真机反馈修复 2）

- 来源：用户真实会话反馈 + agent 修复
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress
- Demo 验收变化：—（继续等待真实会话复验）
- 用户决定与继续授权：用户反馈按应用快捷键输入栏内容过长时按 `End` 后光标移出可视区看不见；未授权验收
- 命令或操作：`SearchInput` 增加单行水平滚动偏移 `scroll_offset`（光标保持距可视边缘 6px，内容移出右侧时偏移、移回左侧或内容变短时回落），文本/选区/光标绘制与鼠标定位均叠加 `last_scroll_x`；新增纯函数单测 `scroll_offset_keeps_caret_visible_and_preserves_stable_offset`
- 预期结果：长文本输入/按 `End`/Home/左右/鼠标点击时当前光标始终在输入框可视区域内
- 实际结果：`scroll_offset` 单测通过；`cargo clippy --all-targets --all-features -- -D warnings` 通过
- 质量门禁：`cargo fmt --all`、相关单测与 clippy 通过（待复验未重跑完整门禁）
- 独立评审：本次为单点输入控件修复
- 遗留缺口与下一动作：`make update-local` 后复验长文本光标跟随，再继续 MOD-006 §4 真实会话 Demo

### E5 — 2026-12-30 — user confirmation（部分）

- 来源：用户真实会话反馈
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress
- Demo 验收变化：—（仍为 pending，未正式验收）
- 用户决定与继续授权：用户确认「关闭自动粘贴」在 GUI 配置浮层中可用；尚未确认快捷键保存/非法输入/离线与整体验收
- 命令或操作：用户真实会话手工点击配置浮层开关并验证关闭自动粘贴生效
- 预期结果：关闭后写回仅进剪贴板、不注入粘贴
- 实际结果：用户确认可用
- 质量门禁：沿用 E2/E3/E4
- 独立评审：已完成（E2）
- 遗留缺口与下一动作：继续验证默认/按应用快捷键编辑保存、非法输入拒绝不落盘、扩展离线禁用与 Esc 仅关浮层，之后由用户验收并标记 `demoable`/`verified`

### E6 — 2026-12-30 — verification（快捷键录入体验优化）

- 来源：用户真实会话反馈（手动输入 `<ctrl>v` 体感反人类）+ agent 实现
- 代码版本：dirty working tree
- 状态变化：in_progress → in_progress
- Demo 验收变化：—（仍为 pending，需复验新交互）
- 用户决定与继续授权：用户要求优化 GUI 快捷键配置体验；未授权验收
- 命令或操作：默认快捷键改为按键录制框（点击后直接按组合键，显示 `Ctrl+V`/`Shift+Insert` 等友好形式，底层存
  accelerator）；按应用规则改为结构化列表（WM_CLASS 输入 + 录制框 + 添加，逐行重录/删除），移除手动输入
  `<Control>v` 与 `;` 分隔文本；录制强制至少一个修饰键，仅支持 Ctrl/Shift/Alt/Super + 字母/数字/Insert，
  Esc 优先取消录制；新增纯函数与组件测试（映射/友好格式/非法按键提示/Esc/重录/删除）
- 预期结果：用户无需记忆 accelerator 语法即可完成开关与快捷键配置
- 实际结果：`panel_settings*` 组件测试、快捷键录制辅助单测通过；`cargo clippy --all-targets --all-features -- -D warnings` 通过
- 质量门禁：`cargo fmt --all`、相关测试与 clippy 通过
- 独立评审：E2 已完成；本次为交互优化，待复验
- 遗留缺口与下一动作：`make update-local` 后复验录制/新增/重录/删除/非法按键/Esc，再继续 MOD-006 §4 真实会话 Demo

### E7 — 2026-12-30 — verification（cua-kit 自动化）

- 来源：agent（用户要求用 cua-kit CLI 自动化测试）
- 代码版本：`target/release/clip-kit`（dirty working tree，含 E6 录制交互）、`/tmp/clipkit-config-test/` 临时夹具
- 状态变化：in_progress → in_progress
- Demo 验收变化：—（仍为 pending）
- 用户决定与继续授权：用户要求用 cua-kit cli 自动化测试配置 GUI；未授权验收
- 命令或操作：cua-kit 驱动真实 Wayland 会话，但被测隔离实例使用私有 session bus（`dbus-daemon --session`）+
  模拟扩展 D-Bus 服务（内存配置/校验/日志，不接触真实扩展与 dconf）+ cua-kit `--fresh` 隔离 XDG 数据目录；
  真实 `~/.local/bin/clip-kit` 进程保持运行未受影响。步骤：打开面板→点击 `[配置]`→切换开关→点击默认
  快捷键录制框按 `shift+ctrl+v`→输入 `myterm`、点击录制框按 `shift+insert`、点击「添加」→保存→重开浮层核对
  持久化→再次进入录制按裸键 `a` 验证错误提示→`Esc` 仅取消录制→删除 `myterm` 行→保存→停掉模拟扩展验证离线
  禁用界面。
- 预期结果：录制/保存后模拟扩展收到正确配置且重开回显；非法按键有固定提示；Esc 仅取消录制；删除/离线生效
- 实际结果：全部符合预期，模拟扩展日志显示 `SetAutoPasteConfig(auto_paste=false,
  default=<Shift><Control>v, bindings=[...xterm|<Shift><Insert>, myterm|<Shift><Insert>])`；重开显示新值；裸键
  提示`快捷键需包含修饰键（Ctrl/Shift/Alt/Super）`；Esc 取消录制后浮层仍在；删除后保存回写 5 条；停扩展后
  显示`扩展未连接，无法读取或修改配置`。真实 dconf 用户文件 mtime 早于本次实验（未改动）、真实
  `enabled-extensions` 与 schema 配置复读不变（`auto-paste=true`、`default-paste-keybinding='<Control>v'`）。
  截图与日志保留在 `/tmp/clipkit-config-test/run/`，不进入仓库。
- 质量门禁：cua-kit 交互自动化通过；真实会话配置零改动；临时应用/模拟扩展/私有 bus 已清理
- 独立评审：E2 已完成；E6 为交互优化；本次为自动化验证
- 遗留缺口与下一动作：等待用户确认是否接受 MOD-006；接受后更新看板与 AC4 并关闭 `IMP-018`

### E8 — 2026-12-30 — user acceptance

- 来源：用户明确验收决定
- 代码版本：dirty working tree
- 状态变化：in_progress → verified（经 E5/E6/E7 验证）
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：用户确认自动粘贴开关可用、认可按键录制交互与 cua-kit 自动化结果，明确要求「确认并关闭 IMP-018」
- 命令或操作：用户真实会话验证开关（E5）、观察 E6/E7 修复与自动化证据后接受
- 预期结果：AC1–AC5 均有证据，用户接受 Demo
- 实际结果：AC1–AC5 满足（E2 自动化/独立评审、E5 真实开关、E6 录制交互、E7 cua-kit 自动化）；MOD-006 标记 `verified`，`93 IMP-018` 关闭
- 质量门禁：沿用 E2（`make verify` 121 tests、`make test-gnome-isolated`、`make test-install-gnome`）与 E6（录制交互后 `make verify`、clippy）通过记录
- 独立评审：E2 已完成并修复全部有效问题
- 遗留缺口与下一动作：无；M1 保持 draft，待另行评估排期
