# GPUI 迁移 P0 功能矩阵

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

## 范围与判读

本表按当前 worktree 的源码和 [功能约束](../../feature-contracts.md) 做只读盘点，对照 [GPUI 迁移计划](../migration/gpui-migration-plan.md) 的目标。当前客户端仍为 Electron + React；GPUI、Node sidecar、跨语言协议、原生商店和零 WebView 发行均处于计划阶段。本表中的验证栏是**后续验收建议**或既有回归入口，列出文件仅表示文件存在，均非本次执行结果。

分类以迁移处理方式为准：**保留**指沿现有领域语义/服务迁移；**原生替换**指重做界面或平台适配并保留相应能力；**明确删除**指目标主动移除的产品能力；**实验待验收**指现有开发能力及其独立验收状态。单项涉及界面与后端时，界面原生替换、后端按原语义保留。源码列为主要入口，并非完整依赖清单；`src/renderer/src/` 以下简称 `renderer/`。

## 保留：领域服务和安全语义

| 功能 | 当前事实与迁移目标 | 主要源码 | 待验证重点与迁移风险 |
| --- | --- | --- | --- |
| SDK 运行时、扩展与 MCP | 当前由 Node/SDK 会话进程和内置扩展承载；首轮保留 SDK、RPC、配置及工具身份，抽离 Electron 宿主。目录扫描保持只读惰性。 | `src/main/agent-runtime.ts`、`src/main/agent/runtime-host.ts`、`src/main/agent/native-extensions.ts`、`src/main/agent/capability-mcp.ts` | 复用 `tests/unit/capability-mcp.test.ts`；核对 factory 身份、MCP 启停与未知 close 隔离，避免扫描触发认证或连接。 |
| 执行策略、权限、计划与 YOLO | 当前执行层复查 deny、项目信任、计划模式、显式工具集与权限；GPUI 隐藏控件仅表达界面资格。 | `src/main/tool-permissions.ts`、`src/main/agent/plan-mode.ts`、`src/main/agent/tool-permission-request.ts`、`src/main/checkpoints.ts` | 真实派发前完成计划 G3 安全闭环；覆盖不可记住请求、deny 更新、写检查点及策略坏读保源。权限规则属于策略层，系统 shell 保有自身用户权限。 |
| 发送、steer、取消、队列 | 当前本地 FIFO 逐项派发，等待所属 `agent_settled`、实际 RPC、检查点及监听器收口；以真实 run/cwd/session 身份操作队列。 | `src/main/agent/agent-bridge.ts`、`src/main/agent/queue-projection.ts`、`renderer/features/session/QueuedMessagesCard.tsx` | 参考 `tests/unit/agent-bridge-send-queue.test.ts`；覆盖迟到旧 owner、送达未知、失败项及真实收口，断连后防重发和误释放。 |
| 提问与任务计划 | 提问的真实请求、期限和会话归属独立于授权；任务保留目标、ID、依赖和分支快照。 | `src/main/agent/ask-user.ts`、`src/main/agent/pending-requests.ts`、`src/main/agent/task-planning.ts`、`renderer/features/session/TaskPanel.tsx` | 参考 `tests/unit/session-tasks.test.ts`；核对切换会话、原请求自定义回答、deadline 和快照仅显示恢复，避免隐式批准与重复执行。 |
| 子代理与临时子会话 | 当前子代理继承可见内置编码工具及实时权限/检查点；子会话为有界只读内存投影。保默认模型、批次快照和独立计费。 | `src/main/agent/subagents.ts`、`src/main/agent/subagent-session-store.ts`、`src/main/subagent-settings.ts`、`renderer/hooks/useSubagentSessions.ts` | 参考 `tests/unit/subagent-permissions.test.ts`；检查来源、并发写入槽、取消、超期和只读投影，避免重复计费或制造 SDK 会话。 |
| 工具、扩展、MCP、Skill 开关 | 当前独立保存能力偏好；预设是一次性批量写入，运行会话需等真实空闲后应用。 | `src/main/capability-settings.ts`、`src/main/capability-catalogue.ts`、`src/main/agent/capability-policy.ts`、`renderer/features/settings/CapabilitySettingsPage.tsx` | 参考 `tests/unit/capability-bridge.test.ts`；核对 desired/available/applied、来源和 runtime epoch，避免隐藏等同禁用或绕过 SDK ceiling。 |
| 原生斜杠命令 | 当前核心命令在桌面拦截，未接入项明确标记；资源命令仍交 SDK。GPUI 保留该分派与只读惰性边界。 | `src/shared/slash-commands.ts`、`src/main/agent/slash-command-files.ts`、`renderer/hooks/useSlashCommands.ts` | 核对参数错误、附件、待接入命令与准备阶段；避免将 TUI 核心命令落入模型 prompt。 |
| 模型、认证与提供商设置 | 精确 provider/model 身份和显式登录保留；显示偏好只控制列表。凭据继续由用户及 SDK 管理。 | `src/main/provider-auth.ts`、`src/main/provider-config.ts`、`src/main/provider-visibility.ts`、`renderer/features/settings/ModelsPage.tsx` | 用 fixture 验证身份、迟到目录和部分成功；真实登录及凭据源方案另行确认，防止默认 profile 污染、静默刷新或迁移凭据。 |
| 生图及参考图 | 现有内置工具延迟使用所属 Codex OAuth，显式新 PNG 路径、参考原文件上传及 no-replace 事务；订阅兼容和账号权益仍待真实验证。 | `src/main/agent/image-generation.ts`、`src/main/agent/image-inputs.ts`、`src/main/agent/codex-image-transport.ts` | 参考 `tests/unit/image-generation.test.ts`；覆盖授权/参数先行、原图与预览预算、真实文件收口、失败保恢复路径；模型/尺寸是请求值，避免失败自动重试或冒称实际质量。 |
| 项目、Git、worktree、工作流、验证 | 项目及 worktree 按真实 Git 登记和 cwd 归属；删除按合并、clean 和实际生命周期校验，工作流与验证独立持槽。 | `src/main/projects.ts`、`src/main/git-service.ts`、`src/main/git/branch-delete.ts`、`src/main/git/commit-tree.ts`、`src/main/workflow-manager.ts`、`src/main/verification.ts` | 参考 `tests/unit/worktree-location.test.ts`；核对 ignored 文件、独有提交、旧路径、实际进程退出和部分成功。提交图保持本地只读，避免隐式 fetch。 |
| 会话组织、归档与发现 | 虚拟目录/归档独立于 SDK 会话文件；会话基础发现与 Token 后补分开，按真实 cwd/path/revision 接纳。 | `src/main/session-organization.ts`、`src/main/agent/session-discovery.ts`、`src/main/agent/session-token-cache.ts`、`renderer/features/session/SessionFolderTree.tsx` | 参考 `tests/unit/session-organization.test.ts`、`tests/unit/session-discovery.test.ts`；核对同级排序、跨 cwd 拒绝、坏读保源、旧回执及 no-follow/实际 close。 |
| 使用总览和持久账本 | 当前全局账本由 SDK 落盘用量补录并沿真实 lineage 去重，金额为 SDK 估算；保留全历史证据与不同日期口径。 | `src/main/usage-ledger.ts`、`src/main/usage-ledger-store.ts`、`src/main/agent/session-token-total.ts`、`renderer/features/operations/UsageOverviewModal.tsx` | 参考 `tests/unit/usage-ledger.test.ts`、`tests/unit/usage-ledger-period.test.ts`；检查 capture、锁与实际 close、未知覆盖、UTC 账期；避免和上下文占用或远端账单混同。 |
| 配置和数据写入 | 当前项目/设置按原子 JSON 发布，账本和会话有各自更严格的生命周期；目标先用隔离 profile，再经显式流程导入。 | `src/main/atomic-json-file.ts`、`src/main/app-settings.ts`、`src/main/process-exit.ts`、`src/main/usage-ledger-store.ts` | 按计划第 9 节验证全部 writer 的实际路径和跨进程单写者、坏读、manifest 部分成功及回退；仅设环境变量不足以证明路径生效。 |

## 原生替换：保留能力，重建交互或平台接线

| 功能 | 当前事实与迁移目标 | 主要源码 | 待验证重点与迁移风险 |
| --- | --- | --- | --- |
| 宿主与 IPC | 当前 renderer 经 typed preload/IPC 访问主进程；目标为 GPUI + 版本化私有通道 + Node 领域服务。 | `src/shared/pion-api.ts`、`src/shared/ipc.ts`、`src/preload/index.ts`、`src/main/index.ts`、`src/main/ipc/owner.ts` | 按计划 G1 验证 schema/分帧/版本、真实连接 owner、incarnation、背压、撤权与关闭依赖；防止旧连接回包或 payload 自报身份取得权限。 |
| 聊天、Markdown 与输入 | 当前 React 时间线合并 live/历史，支持 Markdown、代码、附件及受控链接；目标用原生组件维持同样体验。 | `renderer/agent/reducer.ts`、`renderer/agent/timeline.ts`、`renderer/features/chat/ChatTimeline.tsx`、`renderer/features/chat/Markdown.tsx`、`renderer/features/chat/Composer.tsx` | 参考 `tests/renderer/MarkdownProjection.test.tsx`；按同一事件 fixture 核对真实身份、空 final、私有内容、附件顺序，实机检查 IME、跨块选区及 Unicode 索引。 |
| 阅读、分页、布局和动效 | 当前 Dock/阅读位置和草稿按各自身份保留，主动阅读后增量和变高内容遵循阅读意图；目标原生实现相同状态机。 | `renderer/utils/dockLayout.ts`、`renderer/hooks/useDockLayout.ts`、`renderer/hooks/useConversationReadingPosition.ts`、`renderer/hooks/useHistoryPaging.ts` | 参考 `tests/unit/dock-layout.test.ts`；验证前插锚点、A→B→A、浮层避让、增量渐显、减少动效和窗口几何。字体/排版改变可能使旧像素偏移不可达。 |
| 原生插件商店 | 当前已有目录、安装/卸载与网页标签；后端解析 `pi.dev/packages` HTML，网页标签使用独立持久 guest。目标用原生目录、搜索、详情、已安装、手工源及操作替换全部网页 UI。 | `renderer/features/capabilities/PluginStoreModal.tsx`、`src/main/plugin-manager.ts` | 参考 `tests/unit/plugin-manager.test.ts`；计划补齐来源/重定向/响应预算、第三方代码与当前 Agent 根作用域提示、真实操作收口、离线与部分成功。目录 HTML 保持非执行数据；项目级安装需另立协议。 |
| 终端 | 当前 `node-pty` 主进程持有 PTY、打开时绑定真实 cwd；隐藏保进程，终端具系统用户权限。目标替换 xterm UI，暂保 Node PTY。 | `src/main/terminal-service.ts`、`renderer/features/terminal/TerminalPanel.tsx` | 参考 `tests/unit/terminal-service.test.ts`；先评估引擎及许可，再验证 ANSI/VT、Unicode、输入、背压、关闭实际收口和目标 Node ABI。 |
| 主题、焦点、通知及系统能力 | 当前主题与设置分别持久化，窗口材质、剪贴板、文件选择及通知走 Electron；目标由 GPUI 平台端口承载。 | `src/main/theme-settings.ts`、`src/main/window-effects.ts`、`src/main/system-notifications.ts`、`renderer/features/common/PionSelect.tsx` | 核对主题 ID、坏读及迟到保存、键盘/IME/无障碍、减少动效/高对比；通知仅用所属运行有界上下文，真实平台展示与锁屏隐私单独验证。 |
| 普通链接和认证交互 | 当前普通 Markdown 合法链接经 renderer context 导航至内嵌浏览器；目标以用户显式激活交系统浏览器，认证沿提供商流程。 | `renderer/features/chat/Markdown.tsx`、`renderer/features/browser/BrowserNavigationContext.ts`、`src/main/provider-auth.ts` | 参考 `tests/renderer/MarkdownLinks.test.tsx`；核对 HTTP(S)、无内嵌凭据、用户意图、失败提示和只读子会话限制；禁止通过 shell 拼接或网页容器回退。 |
| 发行与平台 | 当前 Electron 构建、node-pty Electron ABI 和 Windows/Linux 发布链存在；目标 Linux 原生 Wayland 首行，Windows 与 macOS 后续分别适配和验收，Windows 质量门保留。 | `package.json`、`scripts/install-local.sh`、`.github/workflows/release.yml`、`src/main/pi-runtime.ts` | 固定 GPUI/Kit/Rust、Node 分发和依赖许可；按源码、配置、依赖、构件、运行五层审计零 WebView，平台安装、升级与真实运行另行授权验收。 |

## 明确删除：内嵌浏览器产品能力

| 范围 | 当前事实与迁移目标 | 主要源码 | 待验证重点与迁移风险 |
| --- | --- | --- | --- |
| 浏览器面板与所有网页容器入口 | 当前浏览器是 `pion-browser` 非持久 Electron guest，显式导航；计划删除浏览器面板、地址栏、入口、快捷入口、Dock 叶及专属设置。最终 GPUI 构件覆盖商店、认证、帮助、隐藏页和错误回退的零 WebView。 | `renderer/features/browser/BrowserPanel.tsx`、`renderer/App.tsx`、`renderer/styles/browser.css`、`src/main/browser-security.ts`、`src/shared/browser.ts` | 参考 `tests/unit/browser-security.test.ts`；删除/改写依赖 guest 的旧断言并审查全部入口。保留通用 URL 校验；独立 Electron 对照可暂留，最终构件需单独验证。 |
| 旧布局中的浏览器叶与 guest 数据 | 当前布局可能含浏览器叶，商店有独立持久 partition；目标迁移时剪枝 browser 并折叠单子树，保留其他面板、顺序及比例。 | `renderer/utils/dockLayout.ts`、`renderer/hooks/usePanelLayout.ts`、`src/main/browser-security.ts` | 对 v1/v2、缺叶、非法和重复导入做幂等/保源验证；旧 cookie、缓存和 profile 留原处，清理另行确认。 |

## 实验待验收：ComputerUse

| 功能 | 当前事实与迁移目标 | 主要源码 | 待验证重点与迁移风险 |
| --- | --- | --- | --- |
| 本地观察 / DMA-BUF | 当前限非打包 Linux Wayland 开发宿主，默认手动单窗口、逐次 Portal 选源；默认 CPU，DMA-BUF 仅显式开发开关。既有隔离 capture-only 实机记录：一次 GPU 原尺寸帧及独立预览，同帧预览的四色/方向检查通过，后续 Stop、同账户竞争、文档 reload 与来源 Closed 收尾有各自记录；静态无 heartbeat 新鲜帧待验。 | `src/main/computer-use/service.ts`、`src/main/computer-use/coordination.ts`、`src/main/computer-use/wayland-driver.ts`、`native/computer-use/src/gpu_readback.rs` | 保持窗口 incarnation、独立预览 ≤512 px/边及 96 KiB、帧先记账、真实 helper/FD/GPU 收口和未知隔离；GPUI 接线逐项验收前保持关闭。既有单机记录仅覆盖其来源与环境，实际 GPU/driver、其他缩放和静态来源另验。 |
| Agent 观察与历史图 egress | 开发开关独立；代码含精确模型/SSE gate、交图前 taint、真实 SDK append 后私有 ACK 与后续 egress 审批。已有文档记录真实模型接线验收进行中，尚未登录、请求或交图；认证方案待用户选择。 | `src/main/agent/computer-use.ts`、`src/main/agent/computer-use-bridge.ts`、`src/main/agent/computer-use-model-gate.ts` | 参考 `tests/unit/computer-use-model-gate.test.ts`；保实际 factory/client/run 来源与每次 provider 请求 gate，模型请求、认证源和真实图片外发均须单独授权，未知历史继续保守拒绝。 |
| 虚拟输入与恢复 | 通用 Wayland 虚拟输入源码受独立开发门及单独显示/控制许可约束；Agent act 缺可信焦点、禁止目标和物理接管 guard 时 fail-closed。真实键鼠、模型控制闭环、跨进程崩溃恢复及打包发布仍待完成。 | `src/main/computer-use/input-policy.ts`、`src/main/computer-use/helper-client.ts`、`native/computer-use/src/virtual_input.rs` | 参考 `tests/unit/computer-use-input-policy.test.ts`；逐项核对几何、单用 fence、撤权、按键释放、线程/FD 和协调 marker 收口；协议提交或 mock 回归仅证明各自边界。 |

ComputerUse 的详细历史与限制以 [功能约束](../../feature-contracts.md) 和 [实施说明](../../computer-use-implementation.md) 为准。原图和模型图由受控后端处理，模型外发需独立许可；新 UI 仅接收经预算校验的独立预览。系统账户协调 marker 保持原共享独占作用域，数据 profile 隔离须与之区分。

## P0 仍需完成与本次检查

- 本矩阵覆盖 P0 功能盘点；[`PionApi` 方法清单](gpui-p0-api-inventory.md)已单独整理。GPUI/Kit/Rust 与平台 features、依赖及许可、Node 分发和平台范围、性能基线与 fixture、IME/选区/终端候选方案仍待完成。G0 按计划需可追踪的依赖组合、负责人、候选实现及风险验证方法。
- 高风险前置项：安全闭环先于真实派发；profile/认证/全部派生 writer 的实际路径先于数据接入；阅读和终端原型先于全面 UI；构件和运行检查先于零 WebView 发布结论。
- 本次仅读取计划、功能约束与代表性源码/测试路径，并查看 Git 状态；未执行测试、类型检查、构建、安装、GUI、认证或模型请求。既有实机记录引用自功能约束，非本次重验。
