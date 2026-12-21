# Workflow Role Mapping

本文件将已安装的 Matt 工程技能所使用的工作流角色映射为本仓库 GitHub Issues 的实际标签字面量。

| Workflow role | Value in our tracker | Color | Used by | Meaning |
| --- | --- | --- | --- | --- |
| `wayfinder` | `wayfinder` | `#e8d85d` | `wayfinder` | Wayfinder map or decision ticket; the ticket type is a `Type:` line in the body, not a label |
| `spec` | `spec` | `#ef7a35` | `to-spec` | Spec issue published by `to-spec`; implementation tickets hang under it |
| `ready-for-agent` | `ready-for-agent` | `#62d3a2` | `to-tickets`, `triage` | Work is fully specified, has acceptance criteria and is available for Agent execution |
| `doing` | `doing` | `#54b0f0` | `implement`, `to-tickets`, `triage` | Work item has been claimed and is in progress; replaces `ready-for-agent` on claim |
| `needs-triage` | `needs-triage` | `#9c96f4` | `triage` | Maintainer still needs to evaluate the request |
| `needs-info` | `needs-info` | `#88dbdc` | `triage` | Waiting for information from the reporter |
| `ready-for-human` | `ready-for-human` | `#eb77ea` | `triage` | Work requires human implementation or judgement |
| `bug` | `bug` | `#d9303e` | `triage` | Defect |
| `enhancement` | `enhancement` | `#b5dd47` | `triage` | New feature or improvement |
| `wontfix` | `wontfix` | `#bebebe` | `triage` | Will not be actioned, or duplicate |

下游技能以工作流角色通信时，统一读取上表 `Value in our tracker` 列对应的实际标签值。

## 使用规则

- **类型（Type）**：规格书携带 `spec`，Wayfinder 地图与决策单携带 `wayfinder`，普通实现工作项按性质携带 `bug` 或 `enhancement`。
- **阶段（Stage）**：打开的可执行工作项仅有两个阶段标签 `ready-for-agent`（待认领）与 `doing`（进行中），认领时以 `doing` 替换 `ready-for-agent`；关闭即代表完成，已关闭议题不保留任何阶段标签。尚未就绪的议题使用 `needs-triage`、`needs-info` 或 `ready-for-human`。
- **里程碑与拆分**：归属明确里程碑的工作项挂载对应 Milestone；任务拆分优先并行化，仅在存在真实先后门禁处添加阻塞边，并以独立的端到端验收任务单收尾。

## 标签维护

初始化批准后将核验并创建缺失标签（同步色值与描述），同时删除 GitHub 新仓未使用的默认标签：`documentation`、`duplicate`、`good first issue`、`help wanted`、`invalid`、`question`。
