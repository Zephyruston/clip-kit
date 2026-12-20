# 命中后的处置

扫描报告只负责“发现”，这里说明每类命中该怎么收尾。原则：**先判断真假，再改代码，最后轮换**；历史清理永远排在轮换之后。

## 第一步：定性

| 类型 | 特征 | 处置 |
|---|---|---|
| 真凭据 | 值能直接用于认证；来自真实账号、生产或测试环境 | 从代码移除，改环境变量，并轮换该凭据 |
| 测试假值 | 明显伪造：`AKIA...EXAMPLE`、`sk-test-0000`、长度不足、固定字符串 | 替换成更明显的假值（如 `test-not-a-real-key`）或加 `.secretscanignore` |
| 环境引用 | 值本身是 `process.env.X`、`${VAR}`、`getenv("X")` | 无需处理；脚本通常已过滤，命中说明写法不规范，可改成标准引用 |
| 文档示例 | README、教程里的演示 key | 确认为官方示例值可保留；不确定就按真凭据处理 |

拿不准时按真凭据处理，并让用户决定。

## 第二步：处理未提交的改动

1. 把值从源码里删掉，改成环境变量或密钥管理服务读取：
   ```diff
   -api_key = "sk-proj-xxxx"
   +api_key = os.environ["API_KEY"]
   ```
2. 同步更新 `.env.example`，只放占位值。
3. 如果值曾经写进过 `.env` 等未跟踪文件，确认该文件在 `.gitignore` 里。
4. `git add` 修改后的文件，再跑一遍扫描，直到通过。

不要用 `git commit --no-verify` 或其他方式跳过检查；不要为了让报告变绿去改扫描规则。

## 第三步：处理已进入提交历史的泄露

**代码删除不能撤销泄露。** 只要凭据进过任何一次 commit（哪怕没 push），都应视为已暴露：

1. 立即在服务方控制台**吊销并轮换**该凭据，这是唯一有效的补救。
2. 再决定是否清理历史：
   ```bash
   # 需要用户明确同意后执行；会重写历史
   git filter-repo --path-glob '.env' --invert-paths
   # 或使用 BFG：
   bfg --delete-files .env
   ```
3. 已推送的仓库需要 force push，且所有协作者必须重新克隆；这一步必须由用户确认，不要自行执行。
4. 检查 CI 日志、构建产物、镜像层里是否也带了该值。

轮换优先级：生产环境凭据 > 有写权限的 token > 只读 token > 个人隐私项（改文档即可，不涉及轮换）。

## 第四步：处理假阳性

按稳定性从高到低选择：

1. **改值**：把测试假值改得更假（`test-not-a-real-key`），脚本自然不再命中，也不影响其他人。
2. **行内忽略**：`# secretscan:ignore`（TS/JS 用 `// secretscan:ignore`；扫描器只看该行是否包含 `secretscan:ignore`），跳过该行全部规则，包括高熵检测；范围最小，但必须逐行确认。
3. **路径忽略**：在 `.secretscanignore` 加 glob，例如 `fixtures/**`。影响面最大，加之前要确认该目录全是假数据，并让用户知情。
4. **调规则**：只有确认规则本身设计有问题时才改 `RULES`，例如阈值过松。

不要因为“这条看起来没问题”就批量忽略整个目录，那等于让扫描失效。

## 可选：装成 pre-commit 钩子

在仓库里执行即可（需要用户同意写 `.git/hooks`）。`SKILL_DIR` 按实际安装位置修改；Claude Code 全局安装通常在 `$HOME/.claude/skills/secret-scan`：

```bash
cat > .git/hooks/pre-commit <<'EOF'
#!/bin/sh
SKILL_DIR="${SKILL_DIR:-$HOME/.claude/skills/secret-scan}"
python3 -B "$SKILL_DIR/scripts/secret_scan.py" || {
  echo "提交被 secret-scan 拦截：请先处理上面的命中项"
  exit 1
}
EOF
chmod +x .git/hooks/pre-commit
```

钩子只能防住“本机提交”，不能阻止他人推送已有历史，也不能替代服务端的推送保护。
