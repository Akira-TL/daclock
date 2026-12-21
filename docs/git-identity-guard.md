# Git 提交与推送身份防串号门禁

本仓库固定归属于 GitHub 账号 `Akira-TL`，所有提交与推送必须严格使用身份 `Akira-TL <Akira.TL.code@outlook.com>`，防止在多账号开发环境中混入其他账号身份。

## 启用方式

首次克隆或重置本地配置后，在仓库根目录执行：

```bash
./scripts/setup-hooks.sh
```

该脚本会将仓库本地 `core.hooksPath` 指向版本化的 `.githooks`，并将仓库级 `user.name` 与 `user.email` 固定为 `Akira-TL <Akira.TL.code@outlook.com>`。

## 双重拦截机制

1. **提交前检查（`.githooks/pre-commit`）**：通过 `git var GIT_AUTHOR_IDENT` 与 `git var GIT_COMMITTER_IDENT` 读取 Git 最终解析出的作者与提交者身份（涵盖环境变量覆盖场景），任一字段不等于 `Akira-TL <Akira.TL.code@outlook.com>` 时立即中止提交。
2. **推送前检查（`.githooks/pre-push`）**：校验目标远端地址必须包含 `Akira-TL/daclock`，并逐条扫描待推送范围内的全部历史提交，若发现任意提交的作者或提交者不匹配则拒绝推送。
