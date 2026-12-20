# Agent Skills NOTICE

本目录随模板提供 `spec`、`research`、`impl` 三个上游流程 Skills，以及本模板新增的 `delivery` 交付跟踪 Skill。

## 来源

- 上游项目：https://github.com/tyrchen/rust-lib-template
- 固定提交：`1e0f4d1ddefd35d68fccc8f44eab08f8876cecfd`
- 提交日期：2026-12-01
- 上游路径：`.agents/skills/{spec,research,impl}/SKILL.md`
- 上游基线 SHA-256：
  - `spec`: `c7e5bd4a27a6629b1ec68ec3219e712f09a530fc6d3f129db9afbfefd185900f`
  - `research`: `1f1277537c1e9a71099429b4be930951851aac88e9e115f9c2a9b1b3bacb6776`
  - `impl`: `54bccf8dbe038e4e498981a2375955850becd946ba35eaa0e2b0810cd8f72021`
- 本地文件：`spec/SKILL.md`、`research/SKILL.md`、`impl/SKILL.md`
- 上游许可证：MIT，Copyright (c) 2025 Tyr Chen

上游的 `.agents/skills/` 是 `.claude/skills/` 的 Codex 镜像，由上游 `make check-agent-sync` 保持同步；本模板以 `.agents/` 版本为基线。

## 本地改动

这三份文件是中文改写版，不是逐字复制。保留上游的阶段划分、质量标准、独立评审流程和交接方式；为适配本模板做了以下修改：

- 文档路径改为 `docs/specs/` 和 `docs/research/`
- 参考代码目录改为 `vendors/`
- 文档后端默认 `local`，通过 `make doc-backend` 输出
- 质量门禁改为 `make verify` / `make security`
- 移除 Rust 专属命令和 Clade 强依赖，语言规范统一引用 `AGENTS.md`

## delivery（本地新增）

`delivery` 是本模板新增的本地 Skill，横切 `spec`、`research`、`impl`，在 `docs/delivery/` 维护模块看板、Demo 验收和证据。它没有上游对应文件，因此没有固定的上游提交或基线 SHA-256；修改时直接编辑 `delivery/SKILL.md`，无需与上游对比。

## 同步方式

1. 在上游仓库查看 `.agents/skills/{spec,research,impl}/SKILL.md` 的最新提交。
2. 用本文件的基线 SHA-256 或固定提交对比上游改动。
3. 判断哪些改动需要同步，保留上述本地改动后更新三份文件。`delivery` 为本地新增，不在上游同步范围内。
4. 更新本文件中的提交 ID、日期、基线 SHA-256 和改动说明。
5. 运行 `make verify` 和 `make smoke`。

## License

上游 Skills 采用 MIT 许可证：

```text
MIT License

Copyright (c) 2025 Tyr Chen

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
