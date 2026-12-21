# Issue tracker: GitHub

本仓库的议题与规格书统一托管于 GitHub Issues（`Akira-TL/daclock`），所有操作通过 `gh` 命令执行。

## 账号身份门禁

本机全局 `gh` 默认账号固定保持为 `Akira-TL`（严禁使用 `gh auth switch` 修改全局激活账号，以免影响并发会话）。执行任何 `gh` 读写命令时，统一通过仓库脚本 `./scripts/gh.sh ...`（或单条命令前附加 `GH_TOKEN="$(gh auth token -u Akira-TL)" gh ...`）固定使用 `Akira-TL` 令牌，严禁使用其他账号操作本仓库。

## 操作约定

- **创建议题**：`gh issue create --title "..." --body "..."`（多行正文使用 heredoc）。
- **读取议题**：`gh issue view <number> --comments`，结合 `jq` 提取评论与标签。
- **列出议题**：`gh issue list --state open --json number,title,body,labels,comments --jq '[.[] | {number, title, body, labels: [.labels[].name], comments: [.comments[].body]}]'`，按需附加 `--label` 与 `--state` 过滤。
- **评论议题**：`gh issue comment <number> --body "..."`
- **增删标签**：`gh issue edit <number> --add-label "..."` / `--remove-label "..."`
- **列出仓库标签**：`gh label list --limit 1000 --json name,color,description`
- **创建缺失标签**：`gh label create "<name>" --color "<hex>" --description "<meaning>"`（色值取自 `triage-labels.md`，不含前导 `#`）。
- **更新既有标签**：`gh label edit "<name>" --color "<hex>" --description "<meaning>"`；色值与描述已一致时跳过。
- **删除未用默认标签**：`gh label delete "<name>" --yes`，仅限 `triage-labels.md` 所列默认标签且仅在初始化批准后执行。
- **关闭议题**：`gh issue close <number> --comment "..."`

仓库坐标由克隆目录内的 `git remote -v` 自动推断。

## Pull requests as a triage surface

**PRs as a request surface: no.** _（若将外部 PR 纳入需求分流队列可改为 `yes`；`/triage` 读取此标志。）_

当设为 `yes` 时，外部 PR 使用与议题一致的标签与状态机，并通过 `gh pr view`、`gh pr diff`、`gh api --paginate 'repos/<owner>/<repo>/pulls?state=open&per_page=100'`（筛选非 `OWNER` / `MEMBER` / `COLLABORATOR`）、`gh pr comment`、`gh pr edit`、`gh pr close` 操作。裸编号 `#42` 先尝试 `gh pr view 42`，再回退至 `gh issue view 42`。

## 当技能要求“发布到议题追踪器（publish to the issue tracker）”时

创建 GitHub Issue。由 `to-spec` 发布的规格书附加 `spec` 标签：`gh issue create --label "spec"`。

## 当技能要求“拉取相关任务单（fetch the relevant ticket）”时

执行 `gh issue view <number> --comments`。

## 工作项流转操作

**先探测本机 `gh` 实际能力，不凭版本号或在线文档猜测**：使用原生议题依赖或子议题参数/JSON 字段前，先检查 `gh issue create --help`、`gh issue edit --help` 及无副作用探针 `gh issue list --limit 1 --json <field>`。

- **阻塞关系（Blocking）**：以 GitHub 原生议题依赖（native issue dependencies）为权威表示。若本机 `gh` 支持 `--blocked-by` / `--add-blocked-by` 与 `blockedBy` 字段则直接使用；否则通过 `gh api` 调用 REST 接口：先以 `gh api 'repos/{owner}/{repo}/issues/<blocker>' --jq .id` 解析阻塞议题数据库 ID，再执行 `gh api --method POST 'repos/{owner}/{repo}/issues/<child>/dependencies/blocked_by' -F issue_id=<blocker-id>` 建立依赖，并以 `gh api --paginate 'repos/{owner}/{repo}/issues/<child>/dependencies/blocked_by'` 读取阻塞项。仅当仓库不支持原生依赖 API 时才回退至正文顶部 `Blocked by: #<n>, #<n>` 行。所有阻塞项均已关闭时该工作项解除阻塞。
- **可执行前沿查询（Frontier query）**：列出打开的工作项，按可用的最强能力解析阻塞边，剔除仍有未关闭阻塞项或已被认领（带 `doing` 标签）的条目，保留所属工作流原有顺序。
- **认领（Claim）**：执行 `gh issue edit <n> --add-assignee @me --remove-label "ready-for-agent" --add-label "doing"`。携带 `doing` 标签视为活跃认领；多 Agent 共享同一 GitHub 身份并发协作时，由单一协调者统一认领派工或遵循对应并行协议的确定性互斥机制。
- **完成并解决实现任务单（Complete / Resolve）**：重新核对议题正文中的每条验收标准与最终已提交代码、验证及审查证据；仅勾选已满足的复选框，补充简洁证据评论，移除 `ready-for-agent` 与 `doing` 阶段标签使已关闭议题不残留阶段标签，再执行 `gh issue close <n> --comment "<完成摘要>"`。任一验收标准未满足时保持议题打开并报告缺口；严禁因关闭单个子任务单而顺带关闭父级规格书（Spec）议题。

## Wayfinding 操作

供 `/wayfinder` 使用：一张顶层地图（Map）议题挂载若干子议题（Child ticket），子议题复用上述阻塞、前沿与认领操作。

- **地图（Map）**：无父议题的独立议题，附加 `wayfinder` 标签（`gh issue create --label "wayfinder"`），正文承载 Notes / Decisions-so-far / Fog。
- **子任务单（Child ticket）**：探测确认 `gh` 支持原生父子议题参数时直接使用；否则创建议题后以 `gh api 'repos/{owner}/{repo}/issues/<child>' --jq .id` 获取数据库 ID，再调用 `gh api --method POST 'repos/{owner}/{repo}/issues/<map>/sub_issues' -F sub_issue_id=<child-id>` 挂载（API 不可用时回退至地图任务列表 + 子议题顶部 `Part of #<map>`）。附加 `wayfinder` 标签，并在正文顶部以 `Type:` 行记录类型（`research` / `prototype` / `grilling` / `task`）。
- **结项（Resolve）**：`gh issue comment <n> --body "<结论>"`，随后 `gh issue close <n>`，并在地图议题的 Decisions-so-far 追加要点与链接。
