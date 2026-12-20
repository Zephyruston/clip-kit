# Vendored 参考仓库

本目录存放从上游引入的参考代码，供 `research` skill 阅读和引用。

## 添加

```bash
git submodule add <url> vendors/<name>
git submodule update --init --recursive
git -C vendors/<name> rev-parse HEAD
```

把 commit pin 记录到对应的 `docs/research/` 备忘中。

## 约定

- 不直接修改 vendored 代码；需要补丁时在备忘中说明，并单独维护 patch。
- 引用时使用 `vendors/<name>/路径:行`，让读者可以直接核对。
- 不在备忘正文里大段复制代码；链接到文件位置即可。
