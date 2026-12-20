---
name: research
description: 把参考仓库作为 git submodule 引入到 vendors/，并产出可追溯的研究备忘到 docs/research/，覆盖架构、设计、关键数据结构和承重算法。当用户说“研究一下 X”“看看 Y 是怎么工作的”“把这个仓库 submodule 进来研究”“开始设计前先理解 Z”“对某个假设做个 spike”，或要求在设计/实现前参考 vendors/ 时使用。即使用户没说“research”，只要贴了上游仓库 URL 让 Agent 学习、比较方案或提取模式，也应触发。
---

# Research（前期研究）

严谨地捕获前期实现：把上游代码 vendor 进来，深入阅读，写一份未来的你（以及 spec / impl skill）能依赖的备忘。备忘是承重的；它在写代码前钉住假设，避免之后规格漂移和返工。

## 触发时机

- “对 `<repo>` 做深度研究” / “研究 `<repo>` 是怎么工作的”
- “把 `<urls>` submodule 到 `vendors/`” / “把 `<repo>` vendor 进来参考”
- “设计 X 之前，先看看 `<library>` 怎么做的”
- “对 `<假设>` 做个 spike” —— 单问题、限时的备忘
- 用户贴上游仓库 URL 让 Agent 学习
- spec 或 impl skill 需要前期实现才能继续，但还没有备忘

如果已有相关备忘（`docs/research/`），**先读它**，判断是更新还是新写。不要重复造。

## 文档位置

先运行 `make doc-backend`。本模板默认输出 `local`，研究备忘写在 `docs/research/` 下；上游代码用 git submodule 放在 `vendors/` 下。

- **`local`** —— 写 `docs/research/<kind>-<slug>.md`，并更新 `docs/research/README.md` 的索引（如果项目有独立索引文件，也可以更新它）。
- **`clade`** —— 如果项目另行接入 Clade，按团队约定建 `research` 文档；本模板不预装 Clade。
- **命令失败** —— 说明项目缺少 `doc-backend` target，先把 Makefile 补齐，不要猜一个后端继续。

## 产出什么

每个主题恰好一份备忘。按意图选三种之一：

- **`spike-<slug>.md`** —— 一个尖锐、限时的问题（“这个库在目标版本能组合吗？”“这个 API 在并发下安全吗？”）。用可运行产物验证一个假设。≤ 2 页。
- **`study-<slug>.md`** —— 对一个或多个 vendored 仓库的深潜（“这个框架如何解析配置”“这个数据库如何实现快照读”“比较三个库对未知字段的处理”）。3–10 页，引用文件路径和行号。
- **`survey-<slug>.md`** —— 纯 Web/文档调研，不值得 vendor（“当前主流的重试库”“某个协议的最新稳定版本”）。引用每个来源的最新稳定版本，链接上游文档/博客/RFC，并注明日期——survey 比 spike 或 study 过时得更快。

永远选能装下问题的最窄类型；具体胜过宽泛。

### 图表要求

只要图表能显著提升对架构、数据流、处理流程、组件关系、生命周期或构建顺序的理解，就用围栏式 ASCII 图（` ```text `）。图表是承重文档：标签精确、方向明确，并放在它所解释的正文之前。优先用终端友好的文本图而不是 Mermaid。对非平凡研究，用嵌套框或分组泳道，不要只画裸箭头链；在能解释设计之处展示模块归属、运行时边界、任务/线程、队列/通道、外部系统、存储以及错误/关闭路径。

对于有顺序的协议、请求生命周期、异步交接、重试、关闭或多方握手，用带垂直生命线和编号步骤的时序图。时间从上到下，每个参与者作为一列，并标出持久状态变更、校验、持久化、外部调用和失败分支。

## 工作流

1. **确认范围** —— 用一句话复述这份备忘要回答什么问题。如果太宽（“这个框架是怎么工作的”），逼它变窄，直到点名具体子系统、决策或不变量。没有问题的备忘会变成没人读的 wiki 页。如果问题来自某个交付模块，引用其 Module ID，并在备忘头部或问题章节链接到对应 `docs/delivery/modules/MOD-NNN-<slug>.md`。

2. **Vendor 仓库** —— 对任何会被引用的上游代码：

   ```bash
   git submodule add <url> vendors/<name>
   git submodule update --init --recursive
   ```

   固定到具体 commit（`git -C vendors/<name> rev-parse HEAD`），并记录在备忘里。如果用户指定 tag/分支，先 checkout 再固定。只要需要 grep / Read / git-blame 上游源码，就 vendor；在上游包管理器里能安装不是跳过 vendoring 的理由（读内部实现需要源码）。纯 API 浏览、不需要读内部时，用官方文档或生成的 API 文档就够了。

   对于比较多个方案的宽泛研究，一份备忘里 vendor 多个仓库没问题——在头部写明每个仓库的 pin。

3. **有目的地读** —— 打开 vendored 目录，做三遍：

   - **地图**：项目清单文件、顶层入口、README、架构文档（如果有）。画出模块图。
   - **热路径**：端到端追踪最常走的代码路径（请求、解析、编码、刷盘……）。记录每次分配、锁、原子操作和 I/O。
   - **边界情况**：panic/异常路径、资源释放顺序、异步取消、FFI/外部边界、`unsafe` 或不安全操作。设计的假设就住在这里。

   在备忘里引用真实的 `vendors/<name>/path/to/file:LINE`，让读者不用重新找代码就能验证。

4. **用可运行代码验证 spike** —— 对 `spike-*.md`，写一个很小的独立程序（放在 `/tmp/<repo>-spikes/<slug>/`，不要放进项目仓库），运行它，把输出贴进来。没有可运行产物的 spike 只是猜测。声称延迟/吞吐数字时用可复现的基准命令。

5. **写备忘** —— 用下面的模板。保持简洁：未来的读者（通常是 spec skill）想要的是**决策**和**为什么**，不是导览。

6. **接入索引** —— 把备忘文件名和一句话结论加到 `docs/research/README.md`（或项目已有的研究索引）。

## 与交付台账的关系

- 模块卡片的“阻塞性未知”应链接到对应研究备忘；研究索引保持本 skill 的现有规则。
- `GO` / `NO-GO` / 附带条件的结论必须回写到相关规格和 `99-key-decisions.md`，并提示 **delivery** skill 更新看板的阻塞和下一步。
- `NO-GO` 不得只作为普通备注留在备忘里：受影响模块必须被阻塞并交回 spec 调整。
- research 不直接把模块标记为 `demoable` 或 `verified`；交付状态由 delivery 依据证据维护。

## 备忘模板

Spike（单问题、限时）：

```markdown
# Spike: <问题，一行>

Status: <Done|In progress> · Owner: <团队> · Date: <YYYY-MM-DD> · Outcome: **<PASS|FAIL|PASS-with-caveat>**

## Question

被测试的规格/设计假设，原文照抄或给精确引用。说明如果假设错了会失败什么。

## Method

可运行产物：程序路径、解析出的依赖和版本、环境、具体测了什么。一段话可复现。

## Findings

编号、简洁、有证据。每条发现引用 `vendors/<repo>/path:LINE` 或贴输出。用 ✅ / ⚠ / ❌ 标记方便扫读。

## Decision

**GO / NO-GO / GO-with-amendments**，以及规格必须因此采用的*实现规则*。这是承重章节。

## Risks identified

还可能咬我们的地方，附后续计划或 pin 住假设的 CI 门禁，做回归测试。
```

Study（宽泛的架构深潜）：

```markdown
# Study: <repo 中的子系统>

Status: <Done|In progress> · Owner: <团队> · Date: <YYYY-MM-DD> · Vendor pin: `vendors/<repo>` @ `<sha>`

## Why this study

哪些下游设计/规格/代码需要这些知识。如果没人需要，就不要写。

## Architecture map

带框 ASCII 模块图、架构图或时序流图（有用时）。点名承重类型、运行时边界、队列/通道、外部系统、状态转换和接口边界。

## Hot path walkthrough

用 `vendors/<repo>/path:LINE` 引用逐步追踪主代码路径。指出每次分配、锁、原子操作、异步边界和 I/O。

## Key data structures

每个结构：形态、不变量、谁修改、谁读取、为什么选它而不是备选。每个一段。

## Key algorithms

每个算法：输入/输出、复杂度、正确性论证。不明显时给一个小追踪示例。

## What we will adopt

我们会复制或改造的具体模式、类型、接口形态。引用确切的上游行号。

## What we will avoid

看起来诱人但不符合我们约束的模式，以及*为什么*。未来评审者会问；在这里一次回答。

## Open questions

任何需要后续 spike 的问题。每项给一个 `spike-<slug>.md` 文件名，方便以后接手。
```

## 质量标准

- 备忘**完成**的标准是：一个没打开过 vendored 仓库的同事，能回答备忘的问题，并引用支撑答案的上游行号。
- 每条关于行为的断言都引用文件路径 + 行号，而不是模糊引用。
- 每条关于性能的断言都有带单位的数字和所用基准命令。
- **备忘正文里不要整段复制 vendored 代码**——链接到 `vendors/<repo>/...:LINE`。结构本身就是重点时，引用 ≤ 5 行可以。
- 备忘里不要写 TODO。如果某点未知，写“开放问题” + 一个 spike 文件名，让它被追踪，而不是被埋掉。

## 反模式

- **名为“研究文档”、实际是重新设计** —— 如果你开始提出自己的架构，停下；那属于 spec（**spec** skill），不属于研究备忘。
- **Vendor 10 个仓库，每个都浅尝辄止。** 选一个，深读，写备忘，然后继续。
- **结论是“需要更多调查”却不点名具体是什么的备忘。** 永远给出下一个具体产物。

## 交接

当备忘提交后，向用户（以及下一个 skill）指出：

- 备忘路径，
- 上游 commit pin（spike/study）或来源 + 日期（survey），
- 一句话核心结论——spike 是 GO/NO-GO 决策；study 是采纳/避免的模式；survey 是推荐方案。

spec skill 会按路径引用这份备忘；impl skill 会依赖其中的决策/模式；**delivery** skill 用它更新受影响的模块阻塞和下一动作。
