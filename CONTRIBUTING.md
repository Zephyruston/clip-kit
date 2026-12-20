# 贡献指南

## 开始开发

```bash
make setup
make dev
```

## 提交前

1. 阅读 `AGENTS.md`，功能变化遵循 `docs/ai/workflow.md`。
2. 保持变更聚焦，并覆盖关键成功和失败路径。
3. 执行 `make verify`；定期执行 `make security`。
4. 同步规格、使用文档、ADR 和项目上下文中受影响的部分。
5. 不提交 `.env`、密钥、构建目录、覆盖率产物或本地缓存。

提交信息建议采用 `<type>: <summary>`，例如 `feat: add readiness dependency check`。类型可使用 `feat`、`fix`、`refactor`、`test`、`docs`、`build`、`ci`、`chore`。

## 代码审查重点

- 行为是否符合规格和公共契约；
- 错误路径、超时、资源释放与敏感信息处理；
- 测试是否验证行为，而非仅追求覆盖率；
- 新依赖和抽象是否必要；
- 文档是否真实反映当前实现。
