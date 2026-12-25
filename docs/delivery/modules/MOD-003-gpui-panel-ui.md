# MOD-003 — gpui-panel-ui

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：M0
- 规格：[30-ui.md](../../specs/30-ui.md)、[10-data-model.md](../../specs/10-data-model.md)、
  [11-runtime-core.md](../../specs/11-runtime-core.md)、[70-security.md](../../specs/70-security.md)、
  [72-testing-strategy.md](../../specs/72-testing-strategy.md)
- 实施计划：[91-impl-plan.md Phase 4](../../specs/91-impl-plan.md)
- 创建日期：2026-12-19
- 最近重计划：无

## 1. 可交付结果

原生 Wayland GPUI 面板：440×620 无边框透明圆角窗口按需开关、搜索框（`EntityInputHandler` 含 IME preedit）、
虚拟列表、搜索/类型过滤、置顶/删除/两步清空、完整键盘导航（含 Alt+1..9）、缩略图/大图预览、失焦 debounce
自动关闭、toast/空状态/离线横幅；UI 不阻塞 IO，状态逻辑有单测，cua-kit 演示流程有证据。

## 2. 范围

### 包含

- 窗口生命周期（`QuitMode::Explicit`、按需 open/close、handle 清理/兜底、打开时 LoadList/重置/聚焦/请求激活）。
- `SearchInput`：光标/选区/复制粘贴/IME preedit/marked 下划线/清空按钮。
- 面板布局与交互：列表虚拟化、过滤搜索、键盘映射、置顶/删除/清空两步确认、toast、空状态、离线横幅、
  鼠标行/按钮防双命中。
- 图片：后台解码缩略图 LRU 300、原图预览 LRU 6 + 窗口内覆盖层、占位/损坏处理。
- 失焦 debounce 200ms + 复查；写回 in-flight/失败 toast。
- UI 状态机单测、cua-kit 演示脚本/流程、500 条性能测量。

### 明确不包含

- 真实扩展/D-Bus 协议实现（MOD-002）；真机安装与物理热键验收（MOD-004）。
- 自动粘贴、配置 UI、主题切换、多语言框架。

## 3. 依赖与准备度

- 前置模块：MOD-001（默认要求 verified）。
- 外部依赖：GPUI 0.3.0 + gpui_platform 0.3.0（Phase 1 引入）；cua-kit（演示/测试）；fcitx5（IME 真机验证，可恢复状态）。
- 阻塞性未知：无（多屏/HiDPI 在 MOD-004 验证）。
- 进入 ready 的依据：规格 30/11/70/72 与 GPUI spike 备忘；用户确认面板位置/选中行为/功能范围。

## 4. Demo 契约

### 前置条件

- MOD-001 verified；Phase 4 实现完成；`cua-kit doctor` healthy。
- 临时 `XDG_DATA_HOME` 使用 `scripts/demo-seed.py`（Phase 4 创建）或隔离扩展捕获写入合成文本/图片数据；禁止触碰真实用户数据目录。

### 命令或操作步骤

1. `make verify`。
2. 用 `cua-kit app launch --name clipkit-ui`（隔离 XDG 环境、临时数据目录含合成条目与图片缩略图）启动 `clip-kit`，
   打开面板（通过测试/CLI toggle 或 fixture）。
3. `cua-kit screenshot` 目检；`cua-kit key`/`type` 执行：搜索过滤、全部/文本/图片切换、`↑/↓/Home/End/PageUp/PageDown`、
   `Ctrl+P` 置顶、`Del` 删除、清空两步确认等待 3s 复位、图片悬停预览、`Esc`/关闭按钮/失焦关闭。
4. IME：`fcitx5-remote -o` → 输入拼音 → 空格提交 → 截图与日志确认 preedit/commit，随后 `fcitx5-remote -c` 恢复原状态。
5. `cua-kit app stop clipkit-ui` 清理。

### 预期可观察结果

- 面板 440×620 居中、无系统边框、深色圆角、中文正常渲染。
- 搜索/过滤结果数与选中行、置顶/删除/清空/超时复位、图片缩略图与放大预览、toast、离线横幅均符合 `30-ui.md`。
- 中文 IME preedit 下划线/候选与提交文本正确；写回触发 worker/bridge（可用 mock 扩展或集成测试验证）。
- 500 条合成数据滚动/过滤帧时间记录（目标 ≤16 ms，或记录未达标的剩余缺口）。
- 测试结束后无残留进程/窗口；测试日志/截图不写入仓库，测试数据不含真实剪贴板内容。

### 不适用 UI 时的替代证据

- UI 状态机单测输出、cua-kit 截图（临时目录）、应用日志元信息、性能计时记录。

## 5. 验收条件

- [x] AC1：窗口配置与生命周期符合 `30-ui.md`；关闭后 handle 清理，可重复 toggle；证据：E2
- [x] AC2：SearchInput 支持 ASCII/中文/IME preedit+commit/Ctrl+V/清除，UTF-16 边界正确；证据：E2
- [x] AC3：虚拟列表在 500 条下仅渲染可见行；文本预览/行数/相对时间/空状态/无结果状态正确；证据：E2
- [x] AC4：搜索/类型过滤语义、键盘映射（含 Alt+1..9）、选中钳制与保留语义符合规格；证据：E2
- [x] AC5：置顶/删除/两步清空（3s 超时复位）/toast 与操作入队安全；证据：E2
- [x] AC6：缩略图后台解码与 LRU 300、原图预览 LRU 6 覆盖层、占位/损坏处理；证据：E2
- [x] AC7：失焦 debounce 200ms + 复查；写回 in-flight 去抖/失败 toast；离线横幅；证据：E2
- [x] AC8：`make verify` 通过、cua-kit Demo 证据完整、独立评审问题已处置；证据：E2

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-19 — in_progress

- 来源：agent
- 代码版本：dirty working tree（初始仓库尚无 commit，全部文件 untracked）
- 状态变化：ready → in_progress
- Demo 验收变化：无变化（—）
- 用户决定与继续授权：用户 E3 接受 MOD-002 并明确授权继续 Phase 4 / MOD-003
- 命令或操作：开始实现 Phase 4 任务 4.1–4.5（窗口生命周期、SearchInput、面板布局与交互、图片预览、失焦/写回状态与测试/Demo 脚本）
- 预期结果：完成 Phase 4 全部任务并通过 `make verify`、cua-kit 演示流程与独立评审
- 实际结果：进行中
- 质量门禁：待运行
- 独立评审：待阶段完成后执行
- 遗留缺口与下一动作：完成后按 Demo 契约运行并暂停等待用户验收

### E2 — 2026-12-19 — demo

- 来源：agent
- 代码版本：dirty working tree（初始仓库尚无 commit，全部文件 untracked）
- 状态变化：in_progress → demoable
- Demo 验收变化：— → pending
- 用户决定与继续授权：无（等待用户验收；未授权进入 MOD-004）
- 命令或操作：
  - `make verify`（82 个单测 + 1 ignored 集成测试 + check/fmt/clippy `-D warnings`/release build）
  - `make security`（依赖/许可证审计）
  - `make test-gnome-isolated`（隔离 headless GNOME Shell 51.2 + 真实扩展 + 真实生产二进制 GPUI 运行时）
  - `make test-install-gnome`（安装脚本隔离检查）
  - `CLIPKIT_DEMO_BIN=target/release/clip-kit bash scripts/demo-ui-cua-kit.sh`（隔离 XDG 数据目录 + `scripts/demo-seed.py` 合成 500 条/5 张图 + 真实 cua-kit 键鼠/截图/IME 驱动）
  - 证据截图保留在 `/tmp/clip-kit-ui-demo-DtpLhl/`（21 张，不进入仓库）；日志在 `$XDG_RUNTIME_DIR/cua-kit/apps/clipkit-ui/app.log`；输出保存在 `/tmp/clip-kit-demo-ui-final.out`、`/tmp/clip-kit-verify-p4b.out`、`/tmp/clip-kit-security-p4b.out`、`/tmp/clip-kit-gnome-p4b.out`、`/tmp/clip-kit-install-p4b.out`
- 预期结果：上述命令全部退出 0；面板 440×620 居中、无边框、深色圆角、中文正常；搜索/过滤/导航/置顶/删除/两步清空 3s 复位/置顶项保留/空状态/无匹配/hover 预览/失焦关闭/Esc+关闭按钮/IME preedit+commit 流程通过；写回路径经 mock 扩展与离线失败路径验证；500 条性能在 16ms 预算内且仅渲染可见行；隔离与隐私断言通过。
- 实际结果：
  - `make verify` 退出 0：`82 passed; 0 failed`，check/fmt-check/clippy `-D warnings`/release build 通过。
  - `make security` 退出 0：`advisories ok, bans ok, licenses ok, sources ok`。
  - `make test-gnome-isolated` 退出 0：全部检查 PASS（扩展加载/热键、rust_bridge 集成、probe 激活居中、生产二进制 D-Bus 启动、CLI toggle、第二实例 exit 0、SIGTERM 优雅退出 exit 0、日志无标记文本、shell 无 JS 错误、spool 为空；真实 dconf/enabled-extensions/扩展目录不变；未调用 wl-copy/wl-paste）。
  - `make test-install-gnome` 退出 0：`ALL_INSTALL_CHECKS_PASSED`，真实 dconf/enabled-extensions 不变。
  - cua-kit Demo 退出 0：`DEMO_UI_CHECKS_PASSED`，21 张截图输出到 `/tmp/clip-kit-ui-demo-DtpLhl/`：
    - 初始/自动聚焦：`01-initial.png` 显示 440×620 居中无边框深色圆角面板、中文、离线横幅、5 张图片缩略图行与文本行；日志 `panel_activation active=true`、`search_input_focused`、`ui_list_loaded items=500 matched=500`。
    - 搜索/过滤：`02-search-hello.png`（hello 匹配 1/500）、`02b-no-match.png`（zzz 匹配 0/500，显示“无匹配结果”）、`03-filter-images.png`（图片过滤 5/500）；文本过滤匹配 495/500；搜索框 × 清除恢复 500。
    - 导航：Down×2 选中第 3 行（`04-nav-down.png`）；End 滚动到底选中最后一行并显示多行行数/相对时间（`05-nav-end.png`）；Home/PageUp/PageDown/Up 正常。
    - 图片预览：悬停图片行显示 1024×768 放大覆盖层与尺寸/大小元数据（`06-hover-preview.png`，日志 `ui_image_ready kind=Preview`）；移开后覆盖层隐藏（`07-hover-cleared.png`）。
    - 行按钮防双命中：点击第 2 行星标按钮后 500×500 置顶到首行并显示 toast“已置顶”（`08-pin-button.png`），日志无 writeback，证明按钮未触发行激活。
    - 写回：demo 会话无扩展，`Alt+1` 后日志 `writeback write_id=1 ok=false`、面板保持打开并显示“写回失败：扩展未连接”toast（`09-writeback-offline.png`）；`ui::runtime::tests::write_back_with_mock_extension_success_rejection_and_offline` 通过私有 D-Bus + mock 扩展验证成功/拒绝/离线/取消路径与 spool 清理。
    - 删除/清空：Delete 删除选中项（`10-delete.png`，items=499）；清空首次点击“确认清空”（`11-clear-armed.png`）、3s 超时复位（`12-clear-reset.png`）、再次两步确认后保留置顶项并显示“已清空未置顶项”（`13-clear-confirmed.png`，items=1）；删除剩余置顶项进入空状态（`14-empty.png`，items=0）。
    - 关闭路径：带 query 按 Esc 关闭（`15-esc-closed.png`）；关闭按钮关闭（`16-close-button.png`）；zenity 抢焦点后失焦自动关闭（`17-blur-closed.png`，日志 `panel_activation active=false`）；脚本均校验 `panel_closed` 计数增加。
    - IME：`fcitx5-remote -o` 后输入 `nihao`，截图为带下划线的 `ni'hao` preedit 与 fcitx5 候选窗（`18-ime-preedit.png`，日志 `search_input_mark marked_chars=1..6`）；空格提交后显示“你好”（`19-ime-commit.png`，日志 `search_input_commit had_mark=true chars=2 changed=true`）；随后 `fcitx5-remote -c` 恢复 fcitx 状态 1；Esc 关闭（`20-ime-closed.png`）。
    - 500 条性能（release 二进制，解析日志）：filter_count=22，`filter_us_max=93` / `p95=31`；render_count=160，`render_build_us_max=54` / `p95=40`；`row_build_us_max=77` / `p95=58`；`rendered_rows_max=10`（虚拟列表仅渲染可见行）。指标覆盖 UI 线程过滤/元素树构建/可见行构建与虚拟化行数，未计入 GPU 呈现时间（见 IMP-012）。
  - 隐私/安全：demo 应用日志及脚本输出无标记文本；生产 `src/` 无 `wl-copy`/`wl-paste`/外部命令调用；生产路径无 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`；`SearchCore`/`FilterState`/`Item` Debug 均脱敏；`demo-seed.py` 默认拒绝真实 XDG 数据目录、`--fresh` 覆盖既有 history.db 需 `--force`、文件以 0600/0700 创建；demo 脚本检测扩展在线时跳过写回测试，避免覆盖真实剪贴板。
  - 独立评审（只读 subagent）报告 P0 0 项、P1 1 项、P2 10 项、P3 5 项；本阶段修复：
    - P1-1 `write_id` 提升为进程级原子单调计数（`next_write_id`，跳过 0），避免重开面板后旧写回结果误匹配新面板；
    - P2-2/P2-3 `ExtensionHandle`/`CancelSet` 支持取消队列与进行中的写回；面板关闭（`PanelView::drop`）、超时、无窗口/失效 handle 的 `ContentForWrite` 均发送 `CancelWrite` 并标记取消；`ExtensionWorker` 在写 spool 前后与 D-Bus 前检查取消，取消时不写剪贴板/不发失败结果；
    - P2-4 demo 脚本统一 `--state-dir`、检测扩展在线并跳过离线写回测试、校验 `panel_closed` 计数覆盖 Esc/关闭按钮/失焦/IME 关闭；
    - P2-5 `demo-seed.py` 依据 `XDG_DATA_HOME` 解析真实数据目录并拒绝，`--fresh` 遇已有 history.db 需 `--force`，文件 `O_EXCL`+0600/NOFOLLOW 创建并设置 umask；
    - P2-6 `SearchCore` 手写脱敏 Debug 并加单测；
    - P2-7 过滤缓存 lowercase 文本（按需构建，复用）；行渲染改用轻量 `RowData` + 按 id 缓存的预览/行数，避免每帧复制完整文本；
    - P2-8 图片解码队列改为有界(2048)优先级队列（preview 优先并合并旧请求、epoch 清除过期请求、`cancel_preview`），spawn/shutdown 失败日志；
    - P2-9 预览覆盖层增加命中框并消费点击，避免点击穿透到下方隐藏行；
    - P2-10 demo 性能指标改为 Python 解析并校验缺失/阈值，输出 max/p95/计数/虚拟化行数，增加行构建 16ms 检查与滚动/过滤序列；
    - P2-11 新增 `CoreEvent::ContentWriteFailed { write_id }` 按 write_id 清理写回状态；`set_items` 仅在列表反映 pending pin/delete/clear 时消费意图并弹 toast，stale ListLoaded 保留 pending；
    - P3-12 在 `30-ui.md` 明确 Home/End 与 Del 在搜索框/面板间的优先级；P3-13 混合行高使用过滤项平均高度 hint；P3-14/15 脚本与 seed 修复；P3-16 补充 cached filter、Debug 脱敏、CancelSet/next_write_id、mock 取消、图片大小上限、stale reload、ContentWriteFailed 等测试；其余项记录 `93` IMP-010（Store 图片 O_NOFOLLOW 既有边界）、IMP-011（搜索框 Ctrl+C/V/X 与扩展通道口径）、IMP-012（GPU 呈现帧时间未计入）、IMP-013（GPUI 组件级 test-support 测试）。
- 质量门禁：`make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome`、cua-kit demo 全部通过。
- 独立评审：已执行；P0/P1/P2 与可修 P3 已修复并复测；延期项记入 `docs/specs/93-improvements-review.md`（IMP-010~013）。
- 遗留缺口与下一动作：MOD-003 进入 `demoable + pending`，按交付规则立即停止；已知 headless/demo 未覆盖真实物理 `Super+Shift+V`/真实焦点/多屏/HiDPI 与真实扩展写回成功后的关闭行为（mock 测试覆盖写回成功路径），留 MOD-004 真机 Demo；等待用户验收（接受 / 要求修改），验收并授权后再开始 MOD-004。

### E3 — 2026-12-19 — acceptance

- 来源：user
- 代码版本：同 E2（dirty working tree，初始仓库尚无 commit，全部文件 untracked）
- 状态变化：demoable → verified
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：接受 MOD-003 E2 Demo，并明确授权继续 Phase 5 / MOD-004（app-integration-setup，端到端集成与真机验收）
- 命令或操作：用户审阅 E2 证据并选择“接受并授权继续 MOD-004”
- 预期结果：MOD-003 关闭（verified），进入 MOD-004
- 实际结果：已接受并授权继续
- 质量门禁：`make verify`、`make security`、`make test-gnome-isolated`、`make test-install-gnome`、cua-kit Demo 通过（见 E2）
- 独立评审：E2 已记录有效问题修复与延期项
- 遗留缺口与下一动作：MOD-003 verified；新会话按 Phase 5 / MOD-004 开始端到端集成、文档收尾与真机 Demo（需用户配合注销重登与物理按键验收）；Demo 后暂停等待用户验收

### E4 — 2026-12-20 — post-verification UI restyle

- 来源：agent
- 代码版本：当前工作区（含未提交的 `docs/design/ui-candidates/` 候选原型与本次 UI 改动）
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户选定设计候选 E（高密度等宽 / 终端风）并要求开工重绘面板 UI
- 命令或操作：修改 `src/ui/{panel,input,state,icons}.rs`；同步 `docs/specs/30-ui.md`、`README.md`、`scripts/demo-ui-cua-kit.sh` 坐标；执行 `make verify`
- 预期结果：480×620 高密度等宽面板与候选 E 一致，交互语义（导航/快选/写回/置顶/删除/两步清空/失焦）不变，门禁通过
- 实际结果：`make verify` 退出 0（99 tests；check/fmt-check/clippy `-D warnings`/release build 通过）；隔离 XDG + 合成数据截图验证列表/类型标签/快选序号/紧凑元数据/过滤计数/离线横幅/搜索高亮/悬停预览布局；随后修复真机反馈的下箭头滚到底部后选中项消失问题（GPUI 首次布局宽度变化丢弃 uniform size hint → 未测量行高度 0；改用按 `ROW_HEIGHT` 计算滚动锚点 + 首次布局后重写 uniform hint 并保留锚点），补充 2 个列表滚动回归测试，`make verify`（101 tests）通过并重新安装/重启服务（PID 180572）
- 质量门禁：`make verify` 通过
- 独立评审：未单独执行（UI 渲染重绘，未改状态机/协议/存储边界）
- 遗留缺口与下一动作：真实 GNOME 会话视觉与 cua-kit Demo 复验待用户确认；`scripts/` 坐标已按 480×620 重算但未重跑完整 Demo

### E5 — 2026-12-20 — hover preview enlargement

- 来源：agent
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户真机复验新 UI 与 `Super+V` 基本通过，反馈图片悬停预览偏小并要求完善；用户选定“自适应放大”方案
- 命令或操作：修改 `src/ui/panel.rs`（`PreviewLayout` 按原图宽高比自适应卡片尺寸，按悬停行上/下可用空间选边并收缩图片高度）；新增 2 个布局单测与 1 个悬停组件测试；同步 `docs/specs/30-ui.md`；执行 `make verify`
- 预期结果：预览卡最大外框宽 420px、图片区最大高 340px，宽图/竖图/方图按原图比例显示，且任何位置都不遮住悬停行与操作按钮
- 实际结果：`make verify` 退出 0（104 tests；check/fmt-check/clippy `-D warnings`/release build 通过）
- 质量门禁：`make verify` 通过
- 独立评审：未单独执行（仅预览尺寸/布局渲染调整，未改状态机/协议/存储边界）
- 遗留缺口与下一动作：真实 GNOME 会话视觉复验待用户确认

### E6 — 2026-12-20 — hover preview real-session verification

- 来源：user
- 代码版本：同 E5（当前工作区）
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户确认真实 GNOME 会话复验自适应放大图片悬停预览通过，明确表示“可以”
- 命令或操作：用户在真实会话中查看图片悬停预览
- 预期结果：预览按原图比例自适应放大，且不遮挡悬停行与操作按钮
- 实际结果：用户复验通过，E5 待确认项关闭
- 质量门禁：`make verify`（104 tests，见 E5）
- 独立评审：未单独执行（仅布局渲染调整）
- 遗留缺口与下一动作：无；MOD-003 保持 verified

### E7 — 2026-12-20 — window title for GNOME window list

- 来源：user（反馈 Super+V 打开面板后窗口列表项空白、无程序名）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户反馈面板窗口在 GNOME 窗口列表中无标题/名称，要求补齐
- 命令或操作：`PanelView::new` 调用 `window.set_window_title("clip-kit")`；新增组件测试 `panel_sets_wayland_window_title`；同步 `docs/specs/30-ui.md`
- 预期结果：Wayland `xdg_toplevel` 标题为 `clip-kit`，窗口列表/切换器不再显示空标题
- 实际结果：`make verify` 退出 0（105 tests）；重装并重启 `clip-kit`（PID 278266）后真实会话打开面板，底部窗口列表显示剪贴板图标与 `clip-kit` 名称
- 质量门禁：`make verify` 通过
- 独立评审：未单独执行（仅窗口标题设置与单测）
- 遗留缺口与下一动作：无；MOD-003 保持 verified

### E8 — 2026-12-21 — scoped clear and multi-select batch delete

- 来源：user（要求清空键按当前过滤区清空文本/图片/全部，并支持多选条目删除）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户确认清空保留置顶项、只看过滤区（不受搜索关键词影响），多选采用 Ctrl/Shift 修饰键点击
- 命令或操作：`Store::clear_unpinned(Option<ItemKind>)` 与 `Store::delete_many` 单事务批量删除；worker 增加 `DeleteMany` 与带作用域的 `ClearUnpinned`；`PanelUiState` 增加多选状态/范围选择/批量删除 pending 与按过滤区清空；面板行支持 Ctrl+点击/Shift+点击、`●` 多选标记、`已选 N 项` 状态与按钮/确认文案随过滤区变化、Esc 先取消多选；同步 `30-ui.md`、`11-runtime-core.md`、`99-key-decisions.md` D17、README；新增存储/worker/状态机/面板组件测试
- 预期结果：文本区清空仅删未置顶文本、图片区仅删未置顶图片、全部区清空全部未置顶项；多选条目 `Del` 单事务批量删除并 toast `已删除 N 项`；切换过滤区/搜索词取消武装确认与多选
- 实际结果：`make verify` 退出 0（110 tests；check/fmt-check/clippy `-D warnings`/release build 通过）；重新安装并在真实 GNOME 会话由用户实测，用户反馈多选未激活行底纹过淡，随后将底纹提高到 `rgba(0xffb86c4d)` 并同步规格，重新构建安装后用户复测确认验收通过
- 质量门禁：`make verify` 通过（110 tests）
- 独立评审：未单独执行
- 遗留缺口与下一动作：无；MOD-003 保持 verified

### E9 — 2026-12-25 — long text hover preview

- 来源：user（反馈复制长文本后希望悬停行即可看到更多内容）
- 代码版本：当前工作区
- 状态变化：verified（不变）
- Demo 验收变化：accepted（不变）
- 用户决定与继续授权：用户要求为长文本行补齐与图片一致的悬停展开预览
- 命令或操作：`src/ui/state.rs` 增加行预览溢出判定（多行或超约 30 等宽列）、保留换行的原文摘录裁剪（最多 1200 字符/32 行）与折行行数估算；`src/ui/panel.rs` 将悬停预览扩展到多行/被截断文本行，渲染 TUI 风格文本预览卡（宽 420px、正文最多 18 行 324px、超限标记 `已截断`），复用上/下可用空间布局避免遮挡悬停行与操作按钮，点击覆盖层等价行激活；同步 `docs/specs/30-ui.md`、README 与 AI 上下文
- 预期结果：悬停多行或被截断文本行显示保留换行的更多原文且不遮住行；短单行文本不触发；离开行后预览消失
- 实际结果：`make verify` 退出 0（112 tests；check/fmt-check/clippy `-D warnings`/release build 通过），新增状态摘录/折行测试、文本预览布局单测与悬停组件测试
- 质量门禁：`make verify` 通过（112 tests）
- 独立评审：未单独执行（仅悬停预览渲染与纯辅助函数）
- 遗留缺口与下一动作：真实 GNOME 会话视觉复验待用户确认；MOD-003 保持 verified
