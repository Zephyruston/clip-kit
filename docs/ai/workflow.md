# AI 协作开发流程

目标不是让 AI 一次生成更多代码，而是让需求、约束、实现和验证都可追溯。

## 新会话开场

新开 AI 会话时，不依赖聊天记忆，先让 AI 从仓库恢复上下文：

```text
先读 AGENTS.md、docs/ai/context.md、docs/ai/workflow.md，
再看 docs/specs/index.md 和 docs/delivery/README.md，
告诉我项目当前状态、下一步建议和需要确认的问题，先不要改代码。
```

下文用 `.agents/skills` 指代当前安装的 skills 目录；如果项目还要让其他 Agent 发现 Skills（例如 Claude Code 读取 `.claude/skills`），用 `dev-template skills <agent>` 或 `dev-template workflow . --agent <agent>` 安装副本，并保持与源目录同步。

## 1. 明确任务

小修可以直接进行。涉及公共契约、多个模块或新基础设施时，先复制 `docs/specs/feature-template.md` 并确认：

- 用户问题和可验收结果；
- 范围内与明确不做的事项；
- 技术栈未定时先比较候选方案并记录决策，不凭空假设框架或依赖；
- 配置、兼容性、安全和失败语义；
- 如何观察上线后的行为，如何回滚。

## 2. 建立最小上下文

推荐给 AI 的输入顺序：

1. 本功能规格或明确任务；
2. `AGENTS.md` 与 `docs/ai/context.md`；
3. 直接相关模块及其测试；
4. 相关 ADR、接口契约与使用文档；
5. 完整错误日志，而不是脱离上下文的截图描述。

不要无差别粘贴整个仓库、锁文件或构建产物。

## 3. 使用四个 Agent Skills

跨模块、公共契约变化、新基础设施或多阶段功能，按职责使用本地 Skill。规格、研究、实现并非只能严格单向执行：研究和 Demo 的发现可以反向修正计划，但实质改变要回到 spec 确认。

1. **spec**：读取 `.agents/skills/spec/SKILL.md`，在 `docs/specs/` 产出 PRD、设计、路线图和 `91-impl-plan.md`。先不要写代码。
2. **research**：遇到未验证的技术假设时，读取 `.agents/skills/research/SKILL.md`，在 `docs/research/` 写一份带证据的备忘；上游代码 vendor 到 `vendors/`。
3. **impl**：按 `docs/specs/91-impl-plan.md` 一次实现一个 Phase，读取 `.agents/skills/impl/SKILL.md`；完成后用全新上下文的 subagent 做独立评审。
4. **delivery**：读取 `.agents/skills/delivery/SKILL.md`，在 `docs/delivery/` 维护模块看板和证据，追踪每个交付模块的 Demo、用户验收、阻塞和下一步。它是横切能力：可随时查询进度、记录 Demo 或重排交付，不必等 impl 全部结束。

多模块项目用 `docs/delivery/README.md` 记录当前状态，用 `modules/MOD-NNN-*.md` 记录范围、Demo 契约和证据。每个模块 Demo 后必须暂停，由用户验收并明确授权继续；Phase/M0 的批量目标不能跳过逐模块验收。

小功能仍可直接使用 `docs/specs/feature-template.md`，无需建立交付台账。`make doc-backend` 当前输出 `local`（若项目使用其他命令，按 `AGENTS.md` 约定执行）。

## 4. 先约定验证，再实现

在修改前列出需要通过的命令和关键测试场景。模板项目的默认门禁为：

```bash
make verify
```

依赖安全扫描独立执行：

```bash
make security
```

已有项目请以 `AGENTS.md` 中约定的实际命令为准。

## 5. 小步实现与审查

- 一个变更只解决一个核心问题，重构与功能修改尽量分开。
- 保持公共契约、配置和日志字段稳定；破坏性变化必须显式说明。
- 优先审查边界条件、错误路径、资源释放和秘密泄漏，而不仅是代码风格。
- AI 不得声称未执行的测试已通过，也不得为追求通过而删除有效断言。

## 6. 固化项目记忆

完成后只更新有长期价值的信息：

- 稳定架构和当前状态：`docs/ai/context.md`；
- 重要技术取舍：新增 ADR；
- 公共行为与接口契约：使用文档与规格；
- 重复出现的协作约束：`AGENTS.md`。

## 按任务类型怎么开口

- 小修 / 单点改动：直接描述问题、边界和验证方式，不需要写规格。
- 新需求 / 跨模块 / 新模块：先让 Agent 使用 spec Skill 写规格并确认 M0、范围和非目标，再按 Phase 实现。
- 不确定的技术假设：先用 research Skill 做带证据的调研，再回写规格和决策。
- 查询进度 / 记录 Demo / 重排交付：使用 delivery Skill，默认只读；每个模块 Demo 后停下等待用户验收。

## 可复用任务提示

```text
目标：<可验收结果>
范围：<允许修改的模块；明确不做什么>
约束：遵守 AGENTS.md、现有 ADR 和接口契约；不引入不必要依赖
验收：<关键场景>，并执行 make verify
交付：说明变更、实际验证、剩余风险，以及需要更新的文档

如果这是多阶段功能：
先使用 spec skill 产出 docs/specs 规格集和 docs/delivery 模块看板；
遇到未验证假设时使用 research skill；
按 docs/specs/91-impl-plan.md 使用 impl skill，一次一个 Phase，每个模块 Demo 后停下等待用户验收；
随时用 delivery skill 查询当前进度、记录 Demo 或重排交付。
```
