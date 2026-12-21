# DacLock Agent 规范

## 账号与边界约束

1. 本仓库固定归属于 GitHub 账号 `Akira-TL`（`Akira-TL <Akira.TL.code@outlook.com>`）。克隆或初始化后须执行 `./scripts/setup-hooks.sh` 激活 `.githooks/` 身份门禁；本机全局 `gh` 默认账号固定保持为 `Akira-TL`（严禁调用 `gh auth switch` 切换全局账号），操作 GitHub 时优先通过 `./scripts/gh.sh <subcommand>`（或显式传入 `GH_TOKEN="$(gh auth token -u Akira-TL)"`）固定凭证。
2. `DacLock` 与 `daclock-ipc` 定位为通用、中立的 Windows 动态采样率音频宿主与开放本地进程间通信协议，代码、注释、文档与议题中不得耦合或提及特定非官方流媒体客户端实现。

## Agent skills

### Issue tracker

议题与规格书通过 GitHub Issues（`Akira-TL/daclock`，使用 `gh` 命令）追踪管理。详见 `docs/agents/issue-tracker.md`。

### Workflow roles

使用全部 10 个标准工作流角色标签名（`wayfinder`、`spec`、`ready-for-agent`、`doing`、`needs-triage`、`needs-info`、`ready-for-human`、`bug`、`enhancement`、`wontfix`）。详见 `docs/agents/triage-labels.md`。

### Domain docs

单上下文布局（`single-context`）：根目录 `CONTEXT.md` 与 `docs/adr/` 下的顺序编号架构决策记录。详见 `docs/agents/domain.md`。
