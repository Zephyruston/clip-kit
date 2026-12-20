# 架构决策记录（ADR）

本目录保存对架构、技术选型、公共契约或长期维护有影响的决策。

## 约定

- 文件名使用递增编号：`0001-<kebab-slug>.md`、`0002-...`。
- 新决策追加新文件，不修改已被取代的历史记录；用 `Superseded by ADR-XXXX` 标注取代关系。
- 决策变化时同步 `docs/ai/context.md`、`AGENTS.md` 和相关规格。

## ADR 模板

```text
# ADR-NNNN：<决策标题>

- 状态：Proposed | Accepted | Deprecated | Superseded by ADR-XXXX
- 日期：YYYY-MM-DD
- 决策者：<角色或维护者>

## 背景

<forces、约束、现状。>

## 决策

<选择及理由。>

## 备选方案

<至少一个真正考虑过的替代项及不选的原因。>

## 后果

<优点、代价、运维影响。>

## 验证与回滚

<如何证明有效，如何撤销。>
```
