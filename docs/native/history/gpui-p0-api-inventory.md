# GPUI P0：PionApi 接口盘点

本清单按当前 `src/shared/pion-api.ts` 的公开成员逐项记录，涵盖 `ComputerUseLocalApi` 和全部订阅；参数、返回类型以该文件及 `src/shared/` 中对应类型为准。归属列指当前领域 owner 或宿主职责，GPUI 目标位置仍待 P1 确定。分类按主要意图排列：系统能力、只读数据、持久变更、Agent 控制、事件；一次调用可能跨多类，副作用在说明列注明。

`src/preload/index.ts` 将接口注入 `window.pion`：除窗口三项 `ipcRenderer.send` 与事件订阅外，方法通过 `ipcRenderer.invoke` 转发 `src/shared/ipc.ts` 频道。方法名和 Promise 本身只描述表面调用，底层可能启动进程、写数据、联网或调用模型。IPC 领域注册见 `src/main/ipc/`，其余接线在 `src/main/index.ts`；迁移应保留真实 owner/活主帧、参数校验、操作槽及异步返回复核，详见 [迁移计划](../migration/gpui-migration-plan.md) 和 [功能约束](../../feature-contracts.md)。

## 1. 系统能力

| 接口 | 归属模块 | 调用与迁移注意 |
| --- | --- | --- |
| `openTerminal` | PTY / `terminal-service` | 创建 shell/PTY，绑定创建时 cwd、列数和行数；返回 id、初始输出、sequence，使用系统用户权限。 |
| `writeTerminal` | PTY | 向指定 id 写入终端字节，可能执行任意 shell 命令；明确用户意图。 |
| `resizeTerminal` | PTY | 更新指定 PTY 尺寸；与实例身份绑定。 |
| `closeTerminal` | PTY | 请求关闭并清理所属进程；隐藏面板保持运行，真实收口单独跟踪。 |
| `readClipboardImage` | 系统剪贴板 | 返回 `ImageContent` 或 null；图片为 base64 字节与 MIME，维持大小和来源门。 |
| `pickWorkspace` | 系统文件对话框 | 原生目录选择，取消返回 null；选择本身未添加项目。 |
| `defaultWorkspace` | 系统路径 | 返回用户 home 工作目录建议。 |
| `minimizeWindow` | 窗口 | 单向 `send`，无返回确认；迁移为所属原生窗口意图。 |
| `toggleMaximizeWindow` | 窗口 | 单向 `send`；实际状态由 `getWindowState`/`onWindowState` 表示。 |
| `closeWindow` | 窗口 / 应用生命周期 | 单向 `send`，触发真实关闭与资源收尾，发送成功无完成回执。 |
| `getWindowEffects` | 窗口效果 | 返回启用、支持和平台后端等状态；平台效果与持久偏好分开。 |
| `setWindowEffects` | 窗口效果 / 设置 | 请求启停效果并保存偏好，返回实际状态；不重建窗口，支持平台回退。 |
| `getWindowState` | 窗口 | 返回是否最大化。 |
| `copyLastAssistantText` | Agent 命令 / 剪贴板 | 按 `SessionCommandTarget` 从现有 backend 当前分支取最后助手文本并写剪贴板；返回是否复制，携带选择身份门。 |
| `openModelProviderAuthUrl` | Provider 认证 / 系统外链 | 按所属显式认证流程打开 URL；校验来源及链接，避免敏感参数日志和内嵌网页回退。 |
| `computerUse.getState` | ComputerUse 本地宿主 | 缓存元数据读取，保持惰性，不探测 OS、启动 helper 或捕获。 |
| `computerUse.start` | ComputerUse / Portal | 明确 consent 后选择来源并启动受限本地工作流；capture 必须同意、upload 为 false，control 须 display 与开发门；默认窗口观察。 |
| `computerUse.capture` | ComputerUse | 以当前 `scopeRevision` 捕获，返回状态及独立 PNG 预览或 `previewUnavailable`；预览至多 512 px/边、96 KiB，原图留在后端，失败与实际 pending 分别处理。 |
| `computerUse.act` | ComputerUse / 虚拟输入 | 指定 `scopeRevision`、`frameId` 和 action；真实输入有开发门、许可、来源和单帧 fence，动作扣预算且不重放。 |
| `computerUse.stop` | ComputerUse | 请求撤权和实际释放；停止意图、helper/线程/FD/GPU 收口与未知隔离分别记录。 |

## 2. 只读数据

“只读”指其查询意图，仍可能读取文件、调用本地进程、更新缓存或产生下述明确的网络/账本副作用；不得统一假定纯函数。

| 接口 | 归属模块 | 调用与迁移注意 |
| --- | --- | --- |
| `getSessionOrganization` | 会话组织存储 | 读取 display-only 文件夹、会话归属及 revision；坏读保源。 |
| `getUsageOverview` | 使用账本 | **读取前会全量采集/补录并持久化账本**，无 Agent 启动；按真实 lineage 去重，筛选范围与全局 coverage 分开。 |
| `getUsageBackgroundCollection` | 应用设置 / 账本 | 读取后台采集开关。 |
| `getRunCheckpoint` | Agent / 检查点 | 返回所选会话当前检查点或 null，含实际变更状态。 |
| `getRunTelemetry` | 运行记录 | 按 cwd、sessionPath、limit、metricsOnly 查询有限窗口；区分累计费用与上下文占用。 |
| `getRunRecoveryCandidates` | 运行恢复 | 查询中断及待用户决策记录；读取本身不恢复执行。 |
| `discoverVerification` | 验证服务 | 扫描项目可用验证步骤，`force` 控制重新发现；查询计划与执行命令分开。 |
| `listVerificationRuns` | 验证服务 | 按 cwd/sessionPath 读取已保存运行快照。 |
| `getVerificationPolicy` | 验证策略 | 读取项目自动验证/修复策略。 |
| `listWorkflows` | 工作流 | 读取工作流快照和 role/worker 状态；不等同实际 worker 已收口。 |
| `getGitStatus` | Git 工作区 | 获取带 `snapshotId` 的本地工作区状态，作为后续变更资格。 |
| `getGitCommitTree` | Git 提交图 | 本地 refs、可达提交和 cursor 分页，不 fetch 或启动 Agent；拒绝旧修订结果。 |
| `getGitDiff` | Git 审查 | 按 cwd、path、staged/unstaged 读取差异，hunk/line ID 与 snapshot 对齐。 |
| `readGitConflict` | Git 冲突 | 读取 base/ours/theirs/working 内容及 binary 标记。 |
| `getState` | Agent / 会话 | 所选 `SessionInfo` 或 null；含 liveState、backend revision、队列、模式及流状态。 |
| `getSessionCommandInfo` | 原生命令 / Agent | 从已运行、匹配 target 的 backend 读取全会话统计；不创建 backend。 |
| `getPiChangelog` | 原生命令 | 读随包 Pi SDK 更新日志，不创建 backend 或读取凭据。 |
| `getSessionForkMessages` | 会话历史 | 按 sessionPath 读取可 fork 的真实用户 entry。 |
| `getEntries` | 会话历史 | 当前完整 branch entries，兼容/诊断用途；长历史使用分页。 |
| `getHistoryIndex` | 会话历史 | 读取 branch 的用户 entry 地标；保留 leafId 与 sessionPath 身份。 |
| `getSessionTaskHistory` | 会话任务 | 读取指定分支任务历史；不转移整个 entries。 |
| `getRunningSessionPaths` | Agent 后端池 | 读取真实活跃运行所属的持久 session path。 |
| `getUnreadSessionPaths` | Agent 后端池 | 读取本窗口尚未打开的完成/失败运行路径。 |
| `getEntriesPage` | 会话历史 | 按 before/limit/sessionPath 取有界分支窗口、跨页 toolResults、最新 taskSnapshot；latest 与旧页分别归并。 |
| `getTree` | 会话历史 | 当前分支树和 leafId；null 保留未知状态。 |
| `getAvailableModels` | Agent / 模型 | 当前可用模型目录，保留精确 provider/id；避免将展示隐藏当 SDK 禁用。 |
| `getSubagentModels` | 子代理设置 | 本地 SDK 可用模型完整目录，独立于当前会话。 |
| `listModelProviders` | Provider 认证 | 读取提供商目录及非秘密认证状态；显示名称、provider ID、API 类型分开。 |
| `getModelProviderAuthState` | Provider 认证 | 非秘密登录进度快照，返回 null 表示当前无状态。 |
| `getSkills` | Agent 能力 | 读取 skill 列表及来源；与能力 desired/可用状态分开。 |
| `getCapabilities` | Agent 能力 | 获取已知 skills 与扩展/自定义 tools；内置工具由界面另行列举。 |
| `getMcpStatus` | MCP 观察 | 仅查询已存在 backend 的有界观察，target 含 cwd/sessionPath/backendId；状态及 toolCount 不构成连接动作或工具授权。 |
| `getCommands` | Agent / 斜杠命令 | 获取 builtin、Pion、extension、prompt、skill 命令目录；原生命令拦截规则保持。 |
| `getPluginCatalog` | 插件商店 / `plugin-manager` | 表面查询会从 `https://pi.dev/packages` 请求 HTML 目录或使用缓存；原生界面只消费解析数据并处理失败/过期。 |
| `getInstalledPlugins` | 插件包管理 | 查询当前 Agent 根关联的 Pi 包配置/包管理结果；失败与空列表分开。 |
| `getTheme` | 主题设置 | 读取主题 ID 或 null，保留已有 ID。 |
| `listSubagentSessions` | 子代理只读投影 | 读取有界内存摘要、revision 和剩余保留时间；不创建 SDK 会话。 |
| `getSubagentSession` | 子代理只读投影 | 用 id + backendId 读取有限文本行；不导航、不执行工具或恢复历史。 |
| `getQuestionSettings` | 提问设置 | 读取 timeoutMinutes，可为 null。 |
| `getCapabilitySettings` | 能力设置 / catalogue | 返回 desired、available、catalogueRevision 和应用状态；目录读取保持惰性，无工厂执行、MCP 连接或认证。 |
| `getSubagentSettings` | 子代理设置 | 读取默认 model、thinking 和执行限制；每批冻结快照。 |
| `getThinkingLevels` | Agent 模型 | 读取当前可选思考等级。 |
| `getCompletionNotificationsEnabled` | 应用设置 / 通知 | 读取完成通知开关。 |
| `getToolPermissionPolicy` | 权限策略 | 读取 cwd 有效策略和来源；继承 deny 与读取错误保守处理。 |
| `getPendingToolPermissionRequests` | 权限队列 | 全局待决请求快照，按 cwd/sessionPath、id、deadline 展示。 |
| `getPendingExtensionUiRequests` | 扩展 UI 队列 | 待决 select/confirm/input/editor，包括全局 provider-auth；区分 secret 与会话请求。 |
| `listProjects` | 项目存储 | 读取项目列表；与磁盘目录和 worktree 存在性分开。 |
| `getProjectTrust` | 项目信任 | 读取 cwd 的有效信任、来源和错误。 |
| `listBranches` | 项目 / Git worktree | 读取真实分支/worktree 映射，保留 cwd 和主工作树标记。 |
| `listSessions` | 会话发现 | 先返回基础列表，可选 token 总量经 `onSessions` 后补；revision、精确 cwd 和错误保源。 |
| `getStderr` | Agent 诊断 | 读取子进程 stderr，注意潜在敏感内容；不当作运行或退出凭证。 |

## 3. 持久变更

| 接口 | 归属模块 | 调用与迁移注意 |
| --- | --- | --- |
| `updateSessionOrganization` | 会话组织存储 | 单次 patch 保存显示组织，图校验、revision、串行事务及坏读保源；完整变体见第 6 节。 |
| `setUsageBackgroundCollection` | 应用设置 / 账本 | 保存开关后应用后台采集；已有真实文件事务继续收口。 |
| `setVerificationPolicy` | 验证策略 | 按 cwd 局部更新自动运行、修复和验证种类；策略保存与运行分开。 |
| `createWorkflow` | 工作流存储 | 为 cwd/goal 创建持久工作流记录；实际 worker 派发由后续操作控制。 |
| `waiveWorkflowTests` | 工作流 | 持久记录验证豁免决定；维持独立用户意图与状态门。 |
| `mergeWorkflow` | 工作流 / Git | 合并候选结果，可能改变目标 Git 工作区和提交；校验原目标与真实状态。 |
| `cleanupWorkflow` | 工作流 / Git | 清理登记的角色 worktree，要求真实登记、clean、非 force；保留独有提交及失败记录。 |
| `stageGitPaths` | Git 工作区 | 将指定路径暂存；cwd、snapshotId、paths 全部校验。 |
| `unstageGitPaths` | Git 工作区 | 对指定路径取消暂存；沿 snapshot 门。 |
| `discardGitPaths` | Git 工作区 | 丢弃指定路径工作区改动，属于破坏性文件变更；沿 snapshot 门。 |
| `applyGitSelection` | Git 工作区 | 以 `GitSelectionRequest` 的 action/hunkId/lineIds 对部分差异 stage、unstage 或 discard；拒绝旧 snapshot。 |
| `commitGit` | Git 工作区 | 基于 snapshot 与 message 创建 Git 提交，返回提交及新快照。 |
| `resolveGitConflict` | Git 工作区 | 以 ours/theirs/content 更新冲突文件及解决状态；snapshot 与路径门。 |
| `continueGitOperation` | Git 工作区 | 继续 merge/rebase/cherry-pick/revert 等当前操作，可能生成提交或修改文件。 |
| `abortGitOperation` | Git 工作区 | 中止当前 Git 操作并可能改写工作区；保留真实 Git 结果。 |
| `migrateSessionToProject` | Agent / 会话迁移 | 将当前会话迁移到目标项目，返回新路径或 null；涉及会话文件与账本 capture、真实 writer 收口。 |
| `exportSessionForCommand` | 原生命令 / 会话 | 显式导出目标分支；默认新 HTML，`.jsonl` 导出当前分支，路径相对 cwd 或 home，已有文件不覆盖。 |
| `forkAt` | Agent / 会话 | 按真实 entry 创建分叉并返回文本/取消状态；保留选择代际。 |
| `revertMessage` | 会话历史 | 依据 sessionPath、sessionId、entryId、expectedLeafId 写入回退历史并返回草稿；旧分支和项目文件保留，先等待实际 writer 停止。 |
| `deleteSession` | 会话历史 | 删除持久 session；先 capture 账本并核真实 writer 收口，可能切换活动会话。 |
| `copySession` | 会话历史 | 复制当前分支到新会话；保留 lineage 和选择意图，拒绝旧回执。 |
| `forkSession` | 会话历史 | 在指定 sessionPath 的用户 entry 前创建新会话；校验真实选择与 entry。 |
| `setModelProviderEnabled` | Provider 显示设置 | 仅保存模型选择器显示偏好，保留 SDK 配置、凭据、当前模型与会话。 |
| `addModelProvider` | Provider 配置 | 写 Pi `models.json`/`auth.json`；input 可含字面 key、环境变量或命令引用，严格保护敏感值与明确动作。 |
| `installPlugin` | 插件包管理 | 显式 source 安装，可能运行第三方代码、CLI/系统包管理并修改 Agent 根包配置；真实进程/stdio/保存收口。 |
| `uninstallPlugin` | 插件包管理 | 按 source 卸载并修改相关配置；部分成功和未知退出单列。 |
| `setTheme` | 主题设置 | 保存精确 ThemeId；失败保源、拒迟到覆盖。 |
| `setQuestionSettings` | 提问设置 | 保存问题等待超时设置，保留未决请求原期限。 |
| `updateCapabilitySettings` | 能力设置 | revision/catalogueRevision 校验的 toggle 或 preset 事务；应用现有 backend 等真实空闲，预设为一次动作。 |
| `setSubagentSettings` | 子代理设置 | 保存默认 model、thinking、并发/预算等；下一批取冻结快照。 |
| `exportSessionHtml` | Agent / 会话 | 显式导出 HTML 并返回路径；文件事务及目标身份独立处理。 |
| `renameSession` | 会话 | 修改名称，可指定 sessionPath；与当前选择和名称代际绑定。 |
| `setCompletionNotificationsEnabled` | 应用设置 / 通知 | 保存通知开关；通知内容使用已有有界上下文。 |
| `setToolPermissionPolicy` | 权限策略 | 按 cwd 部分更新规则，null 为 reset；未改类别保有效继承 deny。 |
| `setProjectTrust` | 项目信任 | 保存或清除 cwd 决定并重载匹配 backend；与工具权限独立。 |
| `deleteBranch` | 项目 / worktree | 真实目录、Git 登记、合并、clean（含 ignored）和生命周期复查后非 force 删除；返回部分结果。 |
| `createBranch` | 项目 / worktree | 从请求工作树 HEAD 创建分支/worktree；固定项目内路径和真实 Git 登记。 |
| `renameBranch` | 项目 / worktree | 修改真实分支名称，维护 cwd/归属。 |
| `addProject` | 项目存储 | 保存项目列表；原子发布后更新内存。 |
| `removeProject` | 项目存储 | 更新项目列表；与删除工作区文件分开。 |

## 4. Agent 控制与运行态变更

| 接口 | 归属模块 | 调用与迁移注意 |
| --- | --- | --- |
| `startAgent` | AgentBridge / 项目 | 选择 cwd，所选 session backend 按需加载；还会 touch 项目并推送项目列表，实际启动状态按后端回执。 |
| `stopAgent` | AgentBridge | 停止所有保留的 agent subprocess；等待真实进程、stdio 和请求收口。 |
| `send` | Agent / 队列 | 空闲派 prompt、忙时 steer；可能调用模型和工具，图片随消息提交，执行权限独立校验。 |
| `queue` | Agent / 队列 | 创建 follow-up；按 FIFO 等真实本轮收口后逐条派发，可能持久化记录并最终调用模型。 |
| `sendQueuedMessage` | Agent / 队列 | 依据 runId、cwd、sessionFile 提前发送真实未派发本地项；禁止按位置猜目标。 |
| `removeQueuedMessage` | Agent / 队列 | 按真实身份移除未派发本地项；原生 Pi 项拒绝。 |
| `editQueuedMessage` | Agent / 队列 | 原子取回未派发本地消息和图片；草稿写入前重核当前选择。 |
| `abort` | Agent | 请求中止当前运行；实际 RPC、模型底层请求及费用状态继续单独跟踪。 |
| `rollbackRunCheckpoint` | Agent / 检查点 | 恢复本轮工作区 Git 检查点，可能改写文件；与会话消息撤销分开。 |
| `resumeRun` | 运行恢复 | 将中断运行作为关联新运行继续，可能调用模型/工具；明确用户决定。 |
| `discardRunRecovery` | 运行恢复 | 持久决议丢弃候选，读取/决议本身不派发模型。 |
| `restoreRecoveredCheckpoint` | 运行恢复 / Git | 恢复历史运行检查点，可能改写工作区。 |
| `startVerification` | 验证服务 | 启动选定 typecheck/lint/test/build 命令，可能执行项目代码；options 可关联会话、来源运行和修复次数。 |
| `rerunVerification` | 验证服务 | 对 runId 重新执行验证命令；保留真实 worker/stdio 收口。 |
| `cancelVerification` | 验证服务 | 取消意图贯穿验证及修复派发，实际 worker 未收口继续持槽。 |
| `startWorkflow` | 工作流 | 开始规划/准备，可能创建角色 worktree、启动 worker/模型；权限包络与实际资源分别跟踪。 |
| `approveWorkflowPlan` | 工作流 | 明确批准计划，推进后续角色执行，可能调用模型与修改文件。 |
| `repairWorkflow` | 工作流 | 启动受限修复，可能调用模型、执行工具及写文件。 |
| `resumeWorkflow` | 工作流 | 按现有状态与权限门继续工作流，可能派发 worker。 |
| `cancelWorkflow` | 工作流 | 请求取消，保留 worker、RPC、进程及 stdio 实际持槽。 |
| `newSession` | Agent / 会话 | 同 cwd 创建新会话并初始化 backend；保持选择身份及生命周期。 |
| `switchSession` | Agent / 会话 | 切换并加载或复用 backend；返回 cancelled，旧结果退休。 |
| `loginModelProvider` | Provider 认证 | 明确触发 API key/OAuth 交互及可能网络/凭据写入；独立进度与取消，禁止后台自动登录。 |
| `logoutModelProvider` | Provider 认证 | 明确登出并可能修改认证存储；与显示隐藏分离。 |
| `cancelModelProviderAuth` | Provider 认证 | 取消所属认证意图；底层请求/回调真实收口另记。 |
| `setMode` | Agent 模式 | build/plan 切换；执行层重新施加计划白名单和显式工具子集。 |
| `setYoloMode` | Agent 权限模式 | 设置所选会话自动批准意图；deny 等执行层检查继续独立生效。 |
| `setSubagentsMode` | Agent / 子代理 | 按当前 sessionId 设置运行时开关；重建 backend 会重置，拒旧 session 操作。 |
| `setModel` | Agent 模型 | 使用精确 provider/modelId 切换；可能影响会话配置，拒自动回退。 |
| `setThinkingLevel` | Agent 模型 | 设置当前会话思考等级；按真实模型支持及所属 backend 应用。 |
| `setAutoCompaction` | Agent 设置 | 设置自动压缩行为，SDK 配置和后续压缩副作用独立跟踪。 |
| `setAutoRetry` | Agent 设置 | 设置自动重试行为；不得将 UI 重连当请求重试。 |
| `compactNow` | Agent 压缩 | 显式压缩上下文，会触发 LLM 摘要及会话更新；需要模型授权与真实收口。 |
| `setSteeringMode` | Agent 设置 | 设置 all/one-at-a-time steer 模式，按所属会话生效。 |
| `setFollowUpMode` | Agent 设置 | 设置 all/one-at-a-time follow-up 模式，仍保 Pion FIFO 门。 |
| `resolveToolPermission` | 权限队列 | 决议 allow-once/session/project 或 deny；可能保存项目规则，风险和 `canRemember` 后端校验，按请求 id/期限处理。 |
| `resolveExtensionUiRequest` | 扩展 UI / 认证 | 对所属请求提交 value/customAnswer/confirmed/cancelled；可能继续认证或工具流程，问答与权限授权分开。 |

## 5. 事件订阅与释放

每项由 preload 的 `subscribe` 创建独立 wrapper，调用 `ipcRenderer.on(channel, wrapped)`，返回的零参函数通过 `ipcRenderer.off(channel, wrapped)` 只移除此监听器。订阅本身无初始快照、无自动取消业务、无资源停止承诺；组件/窗口退休时调用各自 unsubscribe。GPUI 需要显式订阅句柄、断连清理与快照/增量接纳，继续处理原 owner 的内部收尾和 ACK。表中频道为 `IPC_EVENTS` 常量名，实际字符串见 `src/shared/ipc.ts`。

| 接口 | 频道 / 归属 | 载荷及迁移注意 |
| --- | --- | --- |
| `computerUse.onState` | `ComputerUseState` / ComputerUse | 有界 `ComputerUseStatus`；revision/scopeRevision、actualPending，状态投影移除 owner/receipt，原图不经 UI。 |
| `onTerminalData` | `TerminalData` / PTY | `TerminalUpdate`：id、sequence、data、reset、可选 exitCode；按实例排序，隐藏继续消费或恢复。 |
| `onSubagentSessions` | `SubagentSessions` / 子代理 | 有界内存摘要 list/revision；来源与 backend 校验，非持久会话或授权。 |
| `onWindowEffects` | `WindowEffects` / 窗口 | `WindowEffectsState`，真实平台效果状态。 |
| `onWindowState` | `WindowState` / 窗口 | boolean 最大化状态。 |
| `onEvent` | `AgentEvent` / Agent | `WireEventInput` 开放联合，含生命周期、消息、工具、队列、压缩等；见第 6 节，保真实来源与顺序。 |
| `onStatus` | `AgentStatus` / Agent | phase stopped/ready/starting/running/error，含可选 cwd/error；逻辑 phase 与真实退出分开。 |
| `onMcpStatus` | `AgentMcpStatus` / MCP | `McpStatusSnapshot` 私有观察投影，带 backend/runtime/revision；无聊天事件或工具可用性授权。 |
| `onRunCheckpoint` | `AgentRunCheckpoint` / 检查点 | 当前所选会话 checkpoint 或 null；切换后拒旧来源。 |
| `onRunTelemetry` | `AgentRunTelemetry` / 运行统计 | 节流的 `RunTelemetryUpdate`，含 runs/revision、用量及任务状态；非完整长期账本。 |
| `onVerificationRuns` | `VerificationRuns` / 验证 | `VerificationSnapshotUpdate` 运行集合；终态与实际 worker 收口分别判定。 |
| `onVerificationLog` | `VerificationLog` / 验证 | runId、stepId、sequence、stdout/stderr、text；按所属运行有序接纳。 |
| `onWorkflowUpdate` | `WorkflowUpdated` / 工作流 | 单个 `WorkflowSnapshot`，以 id/cwd/revision 核对。 |
| `onGitSnapshot` | `GitSnapshot` / Git | 包装的 `GitWorkspaceSnapshot`，按 root/snapshot 和请求代际核对。 |
| `onState` | `AgentState` / 会话 | `SessionInfo` 或 null；其中 liveState 可含事件快照，快照仅恢复显示。 |
| `onSessions` | `AgentSessions` / 会话发现 | `SessionMeta[]`，非空行可含 projectCwd；后台 cwd、sidebarRevision 与 token 后补须核对，空数组缺 cwd 语义需保持。 |
| `onRunningSessionPaths` | `AgentRunningSessions` / Agent | 当前保留 backend 正运行会话路径数组。 |
| `onUnreadSessions` | `AgentUnreadSessions` / Agent | 尚未打开的已完成/失败会话路径数组；权限/提问蓝点另按请求处理。 |
| `onTree` | `AgentTree` / 会话 | 分支树 + leafId 或 null；归属所选会话。 |
| `onProjects` | `Projects` / 项目 | 项目列表快照。 |
| `onToolPermissionRequests` | `ToolPermissionRequests` / 权限 | 全局待决请求快照；保 id、cwd/sessionPath、风险、可记住资格及期限。 |
| `onExtensionUiRequests` | `ExtensionUiRequests` / 扩展交互 | 全局请求快照；workspace/global、认证、secret、期限各自处理。 |
| `onModelProviderAuthState` | `ModelProviderAuthState` / Provider 认证 | 非秘密登录进度或 null；按 operationId/providerId 区分迟到状态。 |

## 6. 复合及开放接口的完整范围

- `updateSessionOrganization(change)` 的 `SessionOrganizationChange` 共有 `createFolder`、`renameFolder`、`moveFolder`、`reorderFolders`、`reorderItems`、`deleteFolder`、`setFolderCollapsed`、`setSession`。`setSession` 覆盖归属、归档、标题局部补丁；`reorderItems` 带 expectedRevision 和 folder/session 混合身份。删除文件夹提升直属内容，归档保留会话数据，均为显示组织而非 SDK 会话改写。
- `updateCapabilitySettings` 接受 `toggle {id, enabled}` 或 `preset {minimal|standard|no-skills}`；范围含 tool、MCP、skill、extension、subagent，实际源 ID 不透明。快照分别提供 desired、available、application（applied/pending/applying/failed/no-backend）。信任、权限、plan、显式工具范围继续取交集。
- `WireEventInput` 的已声明 `WireEvent`：`agent_start`、`agent_settled`、`agent_end`、`message_start`、`message_end`、`message_update`、`tool_execution_start`、`tool_execution_update`、`tool_execution_end`、`queue_update`、`compaction_start`、`compaction_end`、`session_info_changed`、`thinking_level_changed`、`entry_appended`。另允许 `{type: string}` 的未建模 Pi 事件及任意字段，现 reducer 默认忽略；`_pionLive` 可携 backendId/revision/cwd/sessionPath。迁移 schema 需保留安全的未知事件处理，避免把该联合错误封闭为上述枚举。私有 widget 和计费按真实来源先消费，快照不重放执行。
- `SessionInfo.liveState.events` 与 `onEvent` 同属 live 投影，`getEntriesPage` 的 entries/toolResults/taskSnapshot 与 `getHistoryIndex` 是历史视图；按真实 entry/backend/revision 合并，空 final 保权威，不凭文本或位置去重。`queue_update`/`queuedMessages` 的 steering、followUp、nativeFollowUpCount、可选 followUpRunIds、admissionErrors、queueScope 共同表达队列，null ID 的原生项仅显示。
- `computerUse.act` 的 action 为左键 `click`、白名单 `key`、`type`、`scroll`；坐标受所属 frame 校验。`ComputerUseStatus` 含 state、revision、scopeRevision、actualPending、budget、可选 capability/frame/diagnostics 等，UI 投影移除 owner 和 receipt。配置标志只表开发配置，非硬件能力或许可；捕获、upload、control/display 分别授权。
- `resolveExtensionUiRequest` 的 `{value}`、`{customAnswer}`、`{confirmed}`、`{cancelled:true}` 随请求方法及原生提问语义匹配；custom answer 的本地返回选项不应自动提交或重置期限。`resolveToolPermission` 的四种 resolution 分开处理，后端独立验证风险与 `canRemember`。
- `GitSelectionRequest` 支持完整路径、hunk 或 line 选择；`BranchDeleteRequest`、`MessageRevertRequest`、`QueuedMessageEditRequest` 各自包含真实身份与并发门，应保留各自 target，而非合并为无 target 的通用 mutation。`VerificationPlan` 有 typecheck/lint/test/build、可执行文件、argv、cwd、timeout；workflow 角色为 planner/implementer/reviewer/tester，各状态、worktree 和 permission envelope 独立。
- `UsageOverviewQuery` 支持 year/month/date 互斥及 startDay；读取会采集持久账本，返回跨项目/模型/日期汇总、coverage 与 warnings，属于 SDK 估算，非发票。`AddModelProviderInput` 的 API 类型限定四种，包含 endpoint、模型列表和可含秘密的凭据字段；provider 可视性、凭据和登录流程互不混淆。
- `ImageContent` 是 MIME + base64，`WireMessage` 内容与 `WireEntry` 均允许额外字段。`TerminalSnapshot`/`TerminalUpdate` 使用 id 和 sequence；订阅断开、状态查询、取消请求或 UI 关闭均独立于真实执行资源结束。

## 7. 协议提炼待决

1. 跨语言 schema 如何表达开放事件、未知字段、null/缺省值、UTF 索引、大整数、路径与图片预算，同时双端运行时校验。
2. 事件快照与增量如何携带真实 owner/incarnation、cwd、session/backend/run/revision；尤其空 `onSessions` 数组和当前所选会话专属事件的归属，需结合发布端定义新协议，保留现有兼容语义。
3. 订阅、断连、背压、控制 ACK 和实际资源收尾的独立通道及公平进度；重连仅恢复显示，副作用送达未知时禁止自动重试。
4. 原生宿主与 Node 的系统能力归属、provider OAuth 回调、插件目录网络预算、PTY 引擎与 ABI，以及 ComputerUse 许可绑定均待各工作包评审；浏览器面板按既定计划退出，普通链接和商店走系统外链/原生 UI。
5. 本清单描述现有 API 表面及关键契约，未为每个方法定义 GPUI 新协议字段、实现或验收结论。变更前继续联查对应领域实现与功能约束；测试、构建、GUI、认证和模型实测均另需授权。
