# 研究备忘

本目录存放前期研究备忘，由 `.agents/skills/research/SKILL.md` 产出。

## 文件命名

- `spike-<slug>.md`：单问题、限时验证，≤ 2 页。
- `study-<slug>.md`：对一个或多个 vendored 仓库的深潜，3–10 页。
- `survey-<slug>.md`：纯 Web/文档调研，注明来源日期。

## 索引

| 备忘 | 结论 | 日期 |
| ---- | ---- | ---- |
| [spike-gpui-wayland-window.md](spike-gpui-wayland-window.md) | GO-with-amendments：GPUI 0.3 原生 Wayland 可用（透明面板/CJK/IME/按需开窗/失焦），需处理窗口句柄清理与失焦 debounce | 2026-12-19 |
| [spike-gnome-extension-bridge.md](spike-gnome-extension-bridge.md) | GO-with-amendments：薄扩展可注册热键、`activate`/`move_frame` GPUI 窗口、捕获文本与图片并经 D-Bus 写回；真实物理热键与大图传输待后续验证 | 2026-12-19 |
| [study-legacy-clip-board.md](study-legacy-clip-board.md) | 旧项目 `clip-board` 文档蒸馏：GNOME 剪贴板机制、方案一/二实现与坑、隔离测试方法、E2E 诊断 | 2026-12-20 |

## 约定

- 每条行为断言引用 `vendors/<repo>/路径:行` 或可复现的输出。
- 每条性能断言带数字、单位和基准命令。
- 备忘结论要能落到规格或决策里；不要只写“需要更多调查”。
- 上游代码放在仓库根目录 `vendors/`，固定 commit，不直接修改。
