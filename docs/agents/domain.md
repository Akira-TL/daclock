# Domain Docs

本文件规定工程技能在探索与修改 `daclock` 代码库时消费领域文档的规则。

## 探索代码前必读

- 仓库根目录的 **`CONTEXT.md`**：定义了 `DacLock`、`daclock-ipc`、音频源客户端、音乐主时钟流、系统回环副流及四种运行模式的标准术语。
- **`docs/adr/`** 下的架构决策记录：修改涉及相关架构边界时先阅读对应的决策记录。

若某个可选文件尚不存在，静默继续，不主动报错或提前创建空模板；新术语与新架构决策由 `/domain-modeling`（或经 `/grill-with-docs`、`/improve-codebase-architecture`）在实际形成决定时按需写入。

## 架构决策记录（ADR）约定

- **权威路径与命名**：`docs/adr/`，按四位序号递增命名 `NNNN-slug.md`（例如 `0001-user-mode-host-with-signed-virtual-cable.md`）。
- **正文格式**：中文简洁决策格式——一级标题直接写出决策结论，首段 1–3 句概括上下文与决定，随后列出核心原因编号列表。

## 目录结构（单上下文）

```text
/
├── CONTEXT.md
├── docs/
│   ├── adr/
│   │   ├── 0001-user-mode-host-with-signed-virtual-cable.md
│   │   └── 0002-named-pipe-and-shared-memory-audio-ipc.md
│   └── research/
│       └── windows-wasapi-dynamic-sample-rate.md
└── crates/
    ├── daclock/
    └── daclock-ipc/
```

## 严格复用词汇表术语与冲突显式标记

- 在议题标题、规格书、重构提案、测试命名与假设推导中提及领域概念时，统一采用 `CONTEXT.md` 定义的规范术语，不使用词汇表中已明确标注“避免混用”的近义词。
- 当提案或输出与既有 ADR 存在冲突时，必须显式标出（例如：“_与 ADR-0001 冲突，但值得重新讨论，原因是……_”），不得静默覆盖既有架构决定。
