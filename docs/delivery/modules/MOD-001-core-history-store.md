# MOD-001 — core-history-store

> 当前状态、Demo 验收、阻塞和下一步以 `../README.md` 的模块看板为准。
> 本文件拥有模块范围、Demo 契约、验收条件和证据历史。

- 里程碑：M0
- 规格：[10-data-model.md](../../specs/10-data-model.md)、[11-runtime-core.md](../../specs/11-runtime-core.md)、
  [70-security.md](../../specs/70-security.md)、[72-testing-strategy.md](../../specs/72-testing-strategy.md)
- 实施计划：[91-impl-plan.md Phase 2](../../specs/91-impl-plan.md)
- 创建日期：2026-12-19
- 最近重计划：无

## 1. 可交付结果

`clip_kit` 库中具备经过校验的内容模型、SQLite 历史存储、图片/缩略图持久化、核心 worker 线程与 WriteGuard：
能接收捕获内容、去重/置顶排序、执行 500 条上限与 pinned 保护、删除/清空未置顶、读取内容，并以可匹配错误类型
返回失败；不包含 UI、D-Bus 与系统扩展。

## 2. 范围

### 包含

- `Content`/`ImageMime` 校验、大小/像素上限、脱敏 `Debug`；`HistoryItem`、`FilterState`、`InsertOutcome`、`WriteGuard`。
- 数据目录权限 0700/文件 0600、SQLite WAL schema v1、插入去重/淘汰/孤儿清理、图片原图与 320px 缩略图、
  删除/清空/置顶/读取内容。
- 核心 worker 线程：`CoreCommand`/`CoreEvent` 通道、异步边界、Shutdown、错误事件、写回内容读取与 WriteGuard。
- 搜索/过滤/键盘选择基础纯逻辑状态机（导航、过滤、after_delete、index_of_id）与对应单元测试；
  两步清空 3 秒超时与写回 in-flight 去抖属 MOD-003 UI 状态（见 `93-improvements-review.md` IMP-006）。

### 明确不包含

- GPUI 窗口/控件、D-Bus 服务、spool 文件协议（MOD-002/MOD-003）。
- 从旧 `clip-board` 迁移数据；全文按需加载优化（记录 93）。

## 3. 依赖与准备度

- 前置模块：无（Phase 1 工程骨架不是交付模块）。
- 外部依赖：Rust stable、SQLite bundled（rusqlite）、image crate。
- 阻塞性未知：无。
- 进入 ready 的依据：规格 `10`/`11`/`70`/`72` 完成；研究 spike 支撑；用户确认架构与范围。

## 4. Demo 契约

### 前置条件

- 完成 Phase 1/Phase 2 实现；记录当前代码版本（commit 或 dirty/untracked 说明）；`make setup` 已执行。

### 命令或操作步骤

1. `make verify`。
2. `cargo test --locked --all-targets`（覆盖 content/store/worker/selection/cli；测试使用临时目录，不读写真实用户数据）。
3. 扫描测试输出确认不含 `SECRET_MARKER_` / 测试文本内容。

### 预期可观察结果

- `make verify` 退出 0（check/fmt-check/lint/test/build）。
- 测试全部通过，输出包含权限 0700/0600（含 WAL/SHM）、去重/置顶/500 淘汰/置顶满额、缩略图尺寸、损坏/路径穿越拒绝、
  WriteGuard、脱敏 Debug、日志捕获脱敏等用例；日志/stdout/stderr 不含 `SECRET_MARKER_` 或测试文本内容。

### 不适用 UI 时的替代证据

- 自动化测试输出、临时目录权限检查断言、独立评审记录。

## 5. 验收条件

- [x] AC1：Content 校验覆盖空文本、trim、1 MB/30 MB 边界、MIME 白名单、图片像素上限与解码失败；证据：E2
- [x] AC2：Content/Item 的 Debug 与错误/日志不含内容（标记文本断言）；证据：E2
- [x] AC3：数据目录 0700、DB/图片 0600；SQLite WAL 与 schema v1，未知版本拒绝；证据：E2
- [x] AC4：插入/去重（New/MovedTop/Suppressed）、pinned 排序、500 条淘汰、孤儿清理、删除/清空未置顶符合规格；证据：E2
- [x] AC5：图片原图落盘、缩略图最长边 ≤320、损坏/缺失读取返回可匹配错误；证据：E2
- [x] AC6：worker 线程命令/事件、WriteGuard 抑制、Shutdown 清理、无 `unwrap`/`expect` 业务路径；证据：E2
- [x] AC7：`make verify` 通过且独立评审有效问题已处置；证据：E2

## 6. 证据日志

证据按时间追加，不删除失败、验收或修改要求记录。ID 在模块内稳定，使用 E1、E2……。

### E1 — 2026-12-19 — in_progress

- 来源：agent
- 代码版本：dirty working tree（初始未提交仓库）
- 状态变化：ready → in_progress
- Demo 验收变化：无变化（—）
- 用户决定与继续授权：用户确认 M0 规格并授权开始 Phase 1 + Phase 2（MOD-001）
- 命令或操作：开始实现 Phase 1 工程骨架与 Phase 2 核心存储
- 预期结果：完成依赖引入、模块骨架、Content/Store/worker/选择状态机与核心测试
- 实际结果：进行中
- 质量门禁：待运行
- 独立评审：待阶段完成后执行
- 遗留缺口与下一动作：完成实现后运行 `make verify` 并记录 Demo 证据

### E2 — 2026-12-19 — demo

- 来源：agent
- 代码版本：dirty working tree（初始仓库尚无 commit，全部文件为 untracked）
- 状态变化：in_progress → demoable
- Demo 验收变化：— → pending
- 用户决定与继续授权：无（等待用户验收；未授权进入 MOD-002）
- 命令或操作：
  - `make verify`
  - `./target/release/clip-kit --version`、`./target/release/clip-kit --help`、`./target/release/clip-kit bogus`
  - `rg -n "SECRET_MARKER|SECRET_ITEM|SECRET_QUERY|SECRET_WORKER|SECRET_MARKER_LOG" /tmp/clip-kit-verify.out`
  - 生产代码 panic/wl-clipboard 审计：扫描 `src/` 非 `#[cfg(test)]` 区域
  - `make security`（依赖变化：新增 gpui/rusqlite/image 等）
- 预期结果：check/fmt-check/clippy `-D warnings`/37 个测试/release build 与 security 审计通过；测试覆盖权限 0700/0600（含 WAL/SHM）、去重/置顶/500 淘汰/置顶满额、缩略图、损坏/路径穿越拒绝、WriteGuard、脱敏 Debug 与日志捕获脱敏；未知参数退出码 2 并打印 usage；日志/输出不含标记文本或剪贴板内容。
- 实际结果：
  - `make verify` 退出 0：check 通过（0.55s）、fmt-check 通过、clippy `-D warnings` 通过、`37 passed; 0 failed`、release build 通过（17.94s）。
  - `make security` 退出 0：`advisories ok, bans ok, licenses ok, sources ok`（cargo-deny 对 zbus 5.19/6.7 等重复仅 warn；5.19 本已由 gpui 传递依赖 accesskit/ashpd 引入）。
  - 标记文本扫描：`/tmp/clip-kit-verify.out` 无匹配；测试内 tracing 捕获测试确认日志含 `event=capture` 且不含 `SECRET_MARKER_LOG_TEXT`。
  - 生产代码审计：非测试区域无 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`；`src/` 无 `wl-copy`/`wl-paste`/`Command::new`。
  - CLI：`bogus` 退出码 2 并输出 usage（`--daemon`/`toggle` 行为按规格，`toggle` 的 D-Bus 转发在 Phase 5 接入）。
  - 独立评审（只读 subagent）发现 P0-1、P1-1~P1-3、P2-1~P2-8、P3-1~P3-10；本阶段已修复：
    P0-1 孤儿清理查询失败不再删文件并加回归测试；
    P1-1 预创建 0600 DB/在版本校验前收敛权限/补 WAL+SHM 测试；
    P1-2 `Store::content` 校验路径、大小、hash 与解码，新增 `ContentCorrupt`；
    P1-3 worker `shutdown` 2s 超时、`Drop` 非阻塞并把超时作为可匹配错误；
    P2-1 插入/去重/淘汰使用单个 IMMEDIATE 事务，并测双 Store 同目录；
    P2-2 重复顶部项刷新 `created_at_ms`；P2-3 500 置顶满额返回 `Suppressed`；
    P2-4 构造校验拆分 header/full decode，直接构造非法内容在 Store 边界防御性抑制；
    P2-5 单次完整解码（worker 预计算 hash 传入 Store）；P2-6 补齐弱断言/占位断言/像素上限/JPEG/孤儿/损坏/日志捕获/WAL 权限测试；
    P2-7 `--daemon`、尾随参数、退出码 2 与 usage；P2-8 CI security job 补 `checks/issues: write`；
    P3 项中日志 outcome 字段、脱敏 Debug、跨重启单调时间戳、`index_of_id`、temp 清理、`InvalidRowData`、去除未使用 anyhow 等已修；zbus 版本共存/rustsec EOL/读取校验解码优化/UI 状态归属记录到 `93` 的 IMP-002~006。
- 质量门禁：`make verify` 通过；`make security` 通过。
- 独立评审：已执行并完成有效问题修复；阶段外/优化项见 `docs/specs/93-improvements-review.md`（IMP-001~006）。
- 遗留缺口与下一动作：MOD-001 进入 `demoable + pending`，按交付规则立即停止；等待用户验收（接受 / 要求修改）；验收并授权后再开始 MOD-002。

### E3 — 2026-12-19 — acceptance

- 来源：user
- 代码版本：同 E2（dirty working tree，初始未提交仓库）
- 状态变化：demoable → verified
- Demo 验收变化：pending → accepted
- 用户决定与继续授权：接受 MOD-001 Demo，并明确授权继续 Phase 3 / MOD-002（GNOME 扩展桥接与安装）
- 命令或操作：用户审阅 E2 证据并选择“接受并授权继续 MOD-002”
- 预期结果：MOD-001 关闭，开始 MOD-002
- 实际结果：已接受并授权继续
- 质量门禁：`make verify` 通过；`make security` 通过（见 E2）
- 独立评审：E2 已记录有效问题修复
- 遗留缺口与下一动作：MOD-001 verified；进入 Phase 3 MOD-002
