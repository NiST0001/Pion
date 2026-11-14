# main → GPUI 同步差异与决策表

> 状态：用户后续已确认“后端采用 main 的新实现与简化语义，保留 GPUI 前端及运行适配”，并要求继续。源码整合与索引冲突处理已完成，三套 TypeScript 类型检查及限定 Node 回归已通过；构建、原生 Rust、GUI 与完整业务继续待验，合并尚未提交。本文前半保留合并前差异评审，实际取舍见第 7 节，授权验证见第 8 节。

P5 浏览器退出、原生商店与外链已交付实现，尚未执行新 types/测试/构建/GUI；本页既有通过计数及构件仅覆盖 P4 冻结快照，详见 [P5 记录](gpui-p5-native-store.md)。

## 1. 固定基线

| 角色 | 提交 | 内容 |
| --- | --- | --- |
| 共同基点 | `3af6c7e572d60ebb41d4130471b9f54e6c2718b1` | v0.1.104 准备提交 |
| GPUI 当前分支 | `9d038715eb5564c5ab57a2a762baf9af3de4de64` | 原生工作台与限定 P4 验收集成 |
| main 待吸收尖端 | `55857cb0df67295151560bed70db53f6b3b91b20` | Agent 生命周期、权限与存储重构 |

审查起点：`feature/gpui-migration` 工作区干净；相对共同基点，GPUI 独有 1 个提交，main 独有 5 个提交。以上 SHA 为本次评审快照；后续分支推进后应重新核差异。

main 待吸收提交：

1. `223296ea`：双平台质量与发行门。
2. `6139dc8c`：Windows 文件系统和路径 fixture 对齐。
3. `83f121ff`：工作流测试等待所属任务实际收口。
4. `b9ff8928`：已结束工具回执回收及 v0.1.106 准备。
5. `55857cb0`：Agent 生命周期、权限、存储与相关界面精简。

## 2. 差异总量与文本冲突

| 口径 | 文件数 | 说明 |
| --- | ---: | --- |
| base → main | 231 | 新增 21、修改 207、删除 3；+12,104 / −10,086 行 |
| base → GPUI | 437 | 新增 360、修改 77；+188,730 / −933 行 |
| 双方共同修改 | 53 | 需要三方整合 |
| main 单侧修改 | 178 | Git 文本层可直接带入，仍有跨模块消费者影响 |
| GPUI 单侧修改 | 384 | 同步时保留；包括原生界面、host、协议及回归 |
| 两侧路径并集 | 615 | 完整清单见附表 |
| 共同修改中的文本冲突预测 | 32 | 19 个源码、11 个测试、2 个约定/协议文档；共 116 个冲突片段 |
| 共同修改中的文本自动拼接预测 | 21 | 其中含实际接口冲突，详见下一节 |

方法：对固定三份 Git blob 在临时目录运行默认 `git merge-file -p`，只统计返回状态和冲突片段；临时文件随分析结束清理。该评审阶段仓库尚未进入 merge 状态。后续实际未提交合并产生 32 个冲突文件，现已全部标记解决；TypeScript 类型检查已通过，构建与运行依赖继续待验证。文本预测与语义评审分别记录。

main 的 231 个路径分布：Node 后端及 Electron 宿主 61；shared/preload 12；React 22；ComputerUse Rust helper 7；测试 111；文档、构建和配置等 18。

**完整逐文件表：** [gpui-main-sync-files.md](gpui-main-sync-files.md)。其中同时列两侧增删行数、文本预测和关联决策编号；GPUI 单侧 384 路径另列保留清单。

## 3. 优先关注：文本预测可通过的实际适配点

| 位置 | 文本状态 | 实际影响 | 必要适配 |
| --- | --- | --- | --- |
| `src/main/process-exit.ts` | 双方修改，文本预测可拼接 | main 的 `processHandle` 仅接纳 3 条 stdio；GPUI 允许 3/4 条，并用 FD3 承载权限/任务/生图私有通道 | 保 3/4 条协议，将 `policyPipes.confirmProcessExit` 纳入新真实退出屏障；D01 |
| `src/main/agent/generated-png-validation-receipt.ts` | main 单侧删除 | GPUI 单侧新增的 `src/host/native-generated-images.ts` 仍导入 `snapshotGeneratedPngBytes`；main 将其改为 `image-generation.ts` 私有函数 | 保留或提取共享纯快照 helper，保原生跨边界完整验证及私有原图链；D14 |
| `src/shared/subagent-sessions.ts` 与 Store/observer | main 单侧修改 | main 删除 admission 类型及 ACK 协议；GPUI 的 Bridge 保留旧准入逻辑；`Store.consume` 的来源回调由布尔值改成真实对象 | Bridge、observer、Store、subagents、shared 成组选择；D10 |
| `src/shared/mcp.ts` | main 单侧修改 | 删除 `projectMcpStatusSnapshot`，当前 Bridge 及 React 消费者仍依赖旧出口 | 生产者、缓存和消费者一起调整；保原生显示预算及来源门；D16 |
| 工具回执 SQLite 组合 | 新模块单侧新增，`main/index.ts` 有冲突 | main 仅 Electron 入口接 `SqliteToolReceiptArchive`；GPUI 使用独立 `openAgentService` | 按需为原生入口装配和关闭归档；核固定 Node 与 Electron 的 `node:sqlite` 支持；D04 |
| `AppSettings` 与原生使用总览 | 双方修改，有文本冲突 | main 的设置重构沿原字段；GPUI 新增 `usageBillingStartDay`、显式文件路径和 guard | 保注入路径、账期 1–31 及成功发布事实；D05/D06 |

## 4. 逐域详细决策表

下表保留初始差异、适配点与评审建议。用户后续已统一确认 main 后端语义优先；实际执行记录见第 7 节，覆盖表内原先待选择的语义项。

### A. Agent、生命周期与显示

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D01 | 稳定 stop adapter、`prepareProcessStart` 退休旧成功凭据；真实 stop/exit/stdio 屏障与有界 UI 等待分离；迟到退出按实例回收 | GPUI 有 `runtimeFactory.didNotSpawn`、永久宿主 retirement、policy pipe readiness/exit 和后台未知记录 | **融合**；保 4FD、原 pipe Promise、永久准入及同 cwd 旧实例隔离。依赖 CommandRunner/流程 runner | `src/main/agent/agent-bridge.ts`：`processStopClient/stopBackends/stopHistoryWriter`；`src/main/process-exit.ts`；`src/host/agent-runtime.ts` |
| D02 | 队列准备改为同步，减少准备至派发间微任务窗口 | 原生 Send/取回仍核实际 backend/run/revision 与租约 | **融合**；保真实 `agent_settled`、RPC、checkpoint/完成监听器门 | `agent-bridge.ts`：`prepareQueuedRunForDispatch/dispatchNextQueued/sendQueued` |
| D03 | `projectAgentDisplay` 限制显示正文/details，剥显示 `structuredContent`；React 引入 `partialFields`，同身份完整内容可替换更长裁剪片段 | GPUI 有 `nativeScopedEvents` 后台通道、G1 预算及整行 `truncated`，Rust 字段级恢复需审阅适配 | **融合并适配 Rust**；前台/后台同样投影，保完整空 final 权威和 SDK 原始数据 | `agent-bridge.ts`；`src/renderer/src/agent/{reducer,timeline,types}.ts`；`native/gpui/src/{live_projection,history_projection,chat_state}.rs` |
| D04 | 新增临时 SQLite 完成 ID 索引；384 项起批量回收结束且 usage 已消费的回执；保活动父链/Cua 来源和重放去重 | GPUI 当前保 512 项保守门，策略/生图/子代理仍读取实时真实回执；原生入口缺 archive 装配 | **有条件融合**；支持 `node:sqlite` 的构件、原生实例装配、归档关闭及来源回收一起做；运行验证另行授权 | `src/main/agent/{completed-tool-receipts,tool-receipt-archive}.ts`；Bridge `configureToolReceiptArchive`；`src/host/agent-service.ts` |

### B. 设置、权限、能力与会话

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D05 | AppSettings own-key/空原型解析；设置读改写串行；明确已收口失读可在修复源后显式重读；更多 setter 加 guard | 原生 Store 显式根、真实 pending、unknown 隔离、revision 拒迟到及账期字段已接入 | **融合解析/队列优化**；保显式根、账期字段、FD 真实收尾及成功 rename 事实 | `src/main/{app-settings,provider-visibility,question-settings,theme-settings,subagent-settings,capability-settings}.ts` |
| D06 | `writeAtomicJson` 新增 rename 前 `beforePublish` | GPUI 已有该回调及 `AtomicJsonPrecommitError`，阅读/草稿按明确未发布类别恢复 | **保 GPUI 接口并复用**；回调时机、错误类型和实际 FS 槽保留 | `src/main/atomic-json-file.ts`；`src/host/native-reading-store.ts` |
| D07 | 权限局部修改/reset/批准共享队列；写入重新采用源策略，成功发布后提交内存；坏源修复后可重读 | GPUI 有 owner/intentRevision、执行租约、收紧策略等待及同步发布 guard | **融合明确失败恢复，保 GPUI 执行层**；真实租约及 pipe 协议是原生依赖 | `src/main/tool-permissions.ts`；`src/host/{policy-pipe,policy-client}.ts` |
| D08 | shell 高风险关键词从 `destructive-command` 风险标记改为详情提示；审批按 shell/network 等实际策略；已核 model-only Cua root 省通用重复确认 | GPUI 保关键词风险请求与长期允许限制，Cua 原生服务保持关闭 | **需选择 main 或 GPUI 语义**；涉及确认频率、记住授权与真实来源前提，和纯性能项分开 | `src/main/tool-permissions.ts` 的生成 gate/classify；功能约束“工具权限” |
| D09 | 完整能力目录参与加载/过滤，4096 仅限显示；模式取真实分支，共享 plan ceiling；matcher 对齐锁定 SDK；本地模型偏好保存失败降 warning | GPUI 有显式 userData、冻结 SDK 补丁、任务真实 factory/append、policyEpoch 及租约 | **融合完整目录/模式修复**；工具 pattern 和 warning 语义显式记录；保 FD3 私有任务/生图通道与显式工具子集 | `src/main/agent/{capability-policy,capability-state,plan-mode,runtime-host,native-extensions}.ts`；`src/main/capability-catalogue.ts`；`src/shared/capabilities.ts` |
| D10 | 子会话删除显示容量预留和同步 ACK；首个 starting widget 最佳努力接纳；显示失败降批次摘要，任务仍可执行；保主进程 256 条记录和 runtime 本地 256 槽，移除旧 tombstone/累计批次/退休数量门；首包 starting 绑定当前 activeRun 中运行的根级 `pion_subagents` 真实回执，去重随来源对象存续 | GPUI 沿旧 admission/容量协议；原生 Tasks 页消费 Bridge 子会话投影；旧限定收据对应旧机制 | **需整链选择**；采用 main 可减少显示门对任务的阻塞，同时接受显示饱和时仍有模型用量。容量/TTL/来源/权限/预算继续核 | `src/main/agent/{subagents,subagent-session-observer,subagent-session-store,agent-bridge}.ts`；`src/shared/subagent-sessions.ts`；`src/host/native-p4-tasks.ts` |
| D11 | 复制/分叉取消创建前 usage capture，成功后采源和副本；统计失败返回 `warning?`，保副本与选择 | GPUI 有 SDK snapshot/no-replace 发布、私有 journal、目标采用/ACK 和独立 ledger Promise | **需选择失败语义**；可把已创建副本事实投影为 warning；保原生提交/采用/计费分层，删除/迁移仍先 capture | Bridge `copySession/forkSession/createPublishedSessionBranch`；`src/shared/pion-api.ts`；`src/host/native-p4-session-{source,effects}.ts` |
| D12 | SessionDiscovery 健康文件继续更新、坏文件保旧；Token 已核缓存以一次路径 stamp 命中，变化后再完整 no-follow/FD/header 重读；普通 close 拒绝允许显式重读 | GPUI 沿每次命中仍重开 FD 的旧规则；原生侧栏/历史依赖共享发现服务 | **需选性能与复核策略**；推荐先取逐文件故障隔离，缓存命中及 close 恢复单列批准 | `src/main/agent/{session-discovery,session-list-cache,session-token-cache,session-token-total}.ts` |
| D13 | 账本缓存目录 proof、批量核来源、后台未变跳过聚合；扩展字段/旧 checksum opaque 保留，停止强校验和新写 checksum；缩小祖先目录检查；普通 close/锁清理恢复规则调整 | GPUI 账本文件沿 base，旧 reader 强校验 checksum，unknown/poison 隔离；原生使用总览直接消费 | **先拆性能项；格式/恢复语义需选择**。新建无 checksum 账本会被旧 reader 拒读；已有账本 dirty 写入保留旧 checksum，data/revision 变化会使旧 reader 校验失败；扩展字段也可能触发旧 reader 白名单拒绝；固定隔离 profile 继续保留 | `src/main/{usage-ledger-store,usage-ledger}.ts`；`src/host/native-p4-usage.ts` |
| D30 | `ProviderAuthService.refreshForRead` 仅退休已完成缓存，多入口共享实际初始化 | GPUI 全局认证独立 owner、显式认证根及真实 operation/link，普通状态仅读缓存 | **融合元数据 singleflight**；保显式准备和登录意图，实际认证/原源访问继续另行授权 | `src/main/provider-auth.ts`；`src/host/native-p4-auth-source.ts` |

### C. 图像、MCP 与程序化结果

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D14 | 内建 transport 已验证 PNG 直接交工具；注入生成器仍复制快照并完整验证；删旧验证回执模块 | GPUI 的 `onGeneratedImage`→runtime→FD3→Bridge claim→私有 Store 留原图，Store 导入被删快照 helper | **融合验证去重并修复共享 helper**；保每个真实跨边界完整验证和私有源身份、预览/引用 | `src/main/agent/{image-generation,runtime-host,generated-png-validation-receipt}.ts`；`src/host/native-generated-images.ts` |
| D15 | 工具/transport `inFlight` 等真实 OAuth/read/cancel 收口；参考图完整验证移到认证前上传快照；减少重复 FD 检查；普通 close 拒绝后可再读；DTO descriptor 校验简化 | GPUI 保旧严格 readerQuarantined/数据属性检查；P4 JPEG/附件私有链另有独立边界 | **融合真实 pending**；参考图复核/close 恢复/对象属性接受范围独立选择，保 OAuth 前预算及原图快照 | `src/main/agent/{codex-image-transport,image-inputs,image-generation}.ts` |
| D16 | MCP nativeGeneration 拒迟到；状态接收时规范化一次并省重复投影；observer Proxy 改普通最小 context；SDK 程序化结果保 `structuredContent`，显示口剥离 | GPUI 仍沿旧 shared snapshot 出口和 context 防写门；后台显示/任务/费用有独立私有消费者 | **融合 generation 修复**；投影删除须连消费者；context/structuredContent 的信任边界变化需明确选择，取消后迟到结果仍省略 | `src/main/agent/{mcp-status-observer,mcp-status-bridge,native-extensions}.ts`；`src/shared/mcp.ts`；React MCP 页 |

### D. 命令、Git、工作流、插件及终端

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D17 | `spawnNotExecuted` 严核 errno/argv/无输出；exit 与 Windows taskkill 收口参与 closeConfirmed | GPUI 有有界 stdin、隔离 env、无输出捕获选项、`closeReceipt` 及 callback/child/stdio 等待 | **融合**；保原生 Git/URL/工作树 helper 的收据接口及真实 Promise | `src/main/command-runner.ts`；`src/host/native-p4-{git-source,worktree-helper}.ts`；`src/host/native-system-url.ts` |
| D18 | Workflow `changePhase` 对派发前明确收口保存失败有限回滚；worker `exitConfirmed` 持久化和迟到回收；Verification policy/run 串行成功后提交；Git 已有 exclude 允许稳定硬链接读取 | GPUI 有 HostEventSink、runtimeFactory/FD3、私有 FD sync/close 持槽、receipt-only 重建及 NativeWorktreeHooks | **融合**；保 GPUI FS 收尾、执行租约及退出管道；硬链接读取兼容可单独取。依赖 D01/D06/D17 | `src/main/{verification,workflow-manager,git}.ts`；`src/main/workflow/runners.ts`；`src/shared/workflows.ts` |
| D19 | 插件目录响应 ≤4 MiB、≤2000 项、字段/URL/安装源校验及请求合流 | GPUI 已有固定 Node/agentDir、实际 CLI callback+close 和 shutdown/pending；原生商店沿 P5 | **融合目录限制/合流**；保请求 controller/槽与固定路径；安装操作授权另计 | `src/main/plugin-manager.ts`；`src/host/node-runtime-paths.ts` |
| D20 | PTY 配额含 closing，已退出快照独立 LRU；owner 关闭可等退出；退出后释放相关删除阻挡 | GPUI 有 opening/owned/shutdown 门，真实 PTY 原生接线沿 P6，当前 VT 为诊断原型 | **融合配额/LRU**；退出后解除隔离规则单独确认；真实 PTY 使用原生阶段门 | `src/main/terminal-service.ts` |

### E. React、Electron 与共享协议

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D21 | 共享 React modal 键盘/焦点生命周期；提问保存跨卸载保稿及 Promise；子模型目录等 mutation 收口；MCP 页面局部读取槽 | GPUI 使用常驻 Rust Entity；React 代码留作 Electron 对照，显示体验由 Rust 独立实现 | **可同步 Electron 对照修复**；对应 GPUI 交互按需移植；MCP 跨重开实际读取槽规则另评 | `src/renderer/src/hooks/useModalLifecycle.ts`、`utils/dialogFocus.ts`、settings/MCP 页 |
| D22 | 删除旧 HTML 导出 IPC，统一捕获 target 的 `exportSessionForCommand`；组织 `applyValidatedSessionOrganizationChange` 减重复解析；对象字段改 `Object.entries` | 原生命令已走受控导出；组织仍守完整成员/revision CAS，typed IPC policy owner guard 已增强 | **融合统一导出与内部 typed patch 优化**；外部 descriptor/原型校验接受面需单独选择，保真实成员门 | `src/shared/{ipc,pion-api,session-organization}.ts`；`src/preload/index.ts`；`src/main/ipc/agent.ts`；`src/host/native-p4-sessions.ts` |

### F. ComputerUse：保持独立选择与开发门

本域 base→GPUI 无改动，Git 文本层会直接带入 main 新规则；GPUI sidecar 当前未装配 ComputerUseService，Agent 开发能力保持关闭。旧 Electron 真实观察证据只对应旧快照。以下取舍即使写入源码，也继续遵守逐次选源、观察/输入/外发授权及后续实际验证门。

| 编号 | main 的实际改动与收益 | GPUI/旧规则及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D23 | PNG 私有快照完整验证一次后派生；复用 base64；对象校验从 descriptor/prototype 转普通字段，InputPolicy 减内部复验 | 沿 base 严格对象校验；真实 JSON/typed IO 前提与内部调用需区分 | **可取已校验快照去重**；对象接受范围单列选择 | `src/main/agent/computer-use-bridge.ts`；`src/shared/computer-use*.ts`；`src/main/computer-use/{input-policy,recovery,recovery-io}.ts` |
| D24 | 只读观察跳过全账户 marker，跨实例可独立选源，已有控制或未知 marker 亦由观察路径绕过；控制实例之间仍经 marker 排他；capture-accounting 由可选变必需，argv 八组变四组 | 旧规则全部 Start 先 claim marker，兼容可选 accounting | **需独立批准策略与协议**；若取，Node/helper/文档成套，保持默认关闭 | `src/main/computer-use/{service,helper-client}.ts`；`native/computer-use/src/main.rs`；`src/shared/computer-use.ts` |
| D25 | 未知产图统计阻当前 driver 后续捕获；Service 失败后 Stop，实际关闭成功可进入 stopped 并释放本地租约，后续显式 Start 创建新 driver，缺失统计仍保失败事实；PNG 改实际有界编码；GPU context loss 仅借用 buffer pending 期间锁存未知，减额外 Finish | 旧规则未知统计阻 clean close、前置上界及更宽 context-loss 锁存；硬像素/内存/实际字节上限仍各有门；main 的 pending 同步未知持续锁存，cleanup 失败仍拒 clean ACK | **统计、编码预算、GPU 三项分别决定**；旧实机释放结论保原范围 | `src/main/computer-use/wayland-driver.ts`；`native/computer-use/src/{capture,pixels,gpu_readback}.rs` |
| D26 | unwatch 等真实 ACK、阻新准入；Portal 撤权事件唤醒；纯文本 fork/摘要可判 clean；虚拟输入忽略无关 global 变化 | 旧 taint/history、撤权和拓扑策略沿 base；原生未接真实模型/输入闭环 | **ACK/撤权修复可融合**；历史 clean 和拓扑过滤另审，依赖 D01 与相关宿主链 | `src/main/agent/{computer-use-model-gate,computer-use}.ts`；`native/computer-use/src/{portal,virtual_input}.rs` |

### G. 构建、测试与协议文档

| 编号 | main 的实际改动与收益 | GPUI 现状及影响 | 建议与依赖 | 主要路径/符号 |
| --- | --- | --- | --- | --- |
| D27 | Windows Node24 完整 types/tests、JSON 失败摘要/artifact；release 等同 SHA 双平台质量；移除重复检查 | GPUI 的 postinstall SDK patches、固定 Node/sidecar 构件会进入 npm ci/build 链；原生 Rust/离线验证独立 | **融合 CI 增强**；保原生入口与构件门，执行和发行另获授权 | `.github/workflows/{quality,release}.yml`；`scripts/{report-vitest-failures,vitest-failure-reporter}.mjs` |
| D28 | 版本 0.1.104→0.1.106；lock 仅两处版本字段，SDK 仍 1.4.0；维护 CLI 强制 LF；移除安装时整个 `@narumitw` namespace 清理 | GPUI 新增 `dev:native`、postinstall patch、Node beforePack 及多入口导出；dev.sh 原生分流已有 | **版本/锁字段与 LF 可融合**；完整保原生脚本；安装目录清理变更单列选择，留意残留第三方包进入复制集合 | `package*.json`、`.gitattributes`、`scripts/install-local.sh`；GPUI `electron.vite.config.ts`、`electron-builder.yml` |
| D29 | 测试新增13/修改96/删除2；删旧 coverage 聚合与恢复横幅源码断言；UI 源码断言减少；协议文档同步多项边界变化 | GPUI 另有 host/native/SDK 补丁回归及 P0–P4 证据，旧集中收据对应旧源码 | **逐实现合并回归与文档**；保原生用例、阶段记录及 G4 待签收；Windows fixture 的模拟目录 sync/close 只记测试模型 | `tests/**`、`scripts/ui-change-test.mjs`、`AGENTS.md`、`docs/feature-contracts.md`、新增 `docs/native-tool-receipt-lifecycle.md` |

## 5. 用户决策入口

当前确认：共同后端采用 main 新实现及简化规则，保留 GPUI 前端与迁移运行接线；普通冲突由助手处理。子会话、权限提示、缓存、账本及 ComputerUse 源码新规则均在该授权内，实际认证/模型/观察/输入/收费仍各自准入。用户先前的 D 选择已由本次确认覆盖。

### 评审阶段备选策略（留档）

| 策略 | 同步范围 | 说明 |
| --- | --- | --- |
| A：原评审保守融合方案 | 融合通用修复、性能去重、真实 pending/退出与 CI；完整保原生接线。带“需选择”的语义项暂保 GPUI；ComputerUse 仅按单项明确决定 | 收益和策略变更分开，仍需处理 32 个文本冲突及跨模块适配。D04 运行时支持待核，D03 Rust 字段级投影需实现 |
| B：main 新语义优先 | 吸收 main 的新行为规则，同时重接 GPUI owner/路径/FD3/界面消费链 | 需明确批准 D08、D10–D13、D15–D16、D20、D22–D26 等策略子项；旧验收范围保持原快照。最终仍维护原生授权与真实收尾底线 |
| C：逐项指定 | 按 D01–D30 选择融合/main/GPUI/暂缓 | 可分多批；共享协议、生产者和消费者作为一个依赖组处理 |
| D：仅保留报告 | 本轮交付差异与建议 | 合并任务继续等待后续选择 |

回复示例：`按 A；D10 采用 main；D13 保 GPUI；ComputerUse 全部暂缓；Electron 对照修复保留。`

**已确认的语义变化：** D08、D10–D13、D15–D16、D20、D22–D26 随 main 采用。原生 host/路径/第四条管道、真实私有来源以及前端功能接线继续适配，避免重建主线已删除的重复检查。

## 6. 确认后的实施顺序与验证门

1. 再核固定提交与工作区，记录用户选择；若尖端变化，增量更新本表。
2. 先整合底层 helper：D01/D06/D17、共享 schema 与快照 helper；保原生 4FD/路径/guard 协议。
3. 成组整合 Agent、Store、权限、流程与 sidecar；子会话、MCP、生图分别核全部生产者/消费者。
4. 处理显示/Rust partial 适配、Electron 对照、CI/包版本与文档；同步保全部原生阶段和剩余验收门。
5. 汇报实际源码 diff、仍存风险及回归变更；提交、测试、类型检查、构建、GUI、SDK/认证/模型/收费、真实 Git/工作流业务、安装和发布按各自明确授权执行。

评审阶段已做：固定 Git 历史及干净状态核对、逐路径/行数盘点、临时文本三方探测、七域源码/协议静态评审及关键跨模块事实复核。CodeGraph 明示命中主工作树索引；GPUI 专属证据以本工作树读取和固定提交 `git show/diff` 为准。

评审阶段未做实际合并或运行验证。后续实施状态如下；GPUI P4/G4 继续待签收，旧构件和限定进程/GUI 证据仍保所属原快照范围。

## 7. 已批准取舍与源码整合结果

固定输入仍为 GPUI `9d038715` 与 main `55857cb0`。已进行 `--no-commit --no-ff` 合并并解决全部 32 个冲突文件，索引中无未合并条目。HEAD 仍为原 GPUI 提交，MERGE_HEAD 指向该 main 提交；合并尚未提交；后续已获准的运行证据分层见第 8、9 节。原生独有路径保持，主线 React/Electron 对照实现与 CI 更改同时带入。

| 评审项 | 实际源码取舍 | 原生适配 |
| --- | --- | --- |
| D01–D02 | 采用主线真实退出屏障、实例级迟到回收与同步 FIFO 准备 | 接纳 3/4 条 stdio，保固定 runtimeFactory、启动 preflight 退休、FD3 policy pipe 的实际退出确认 |
| D03 | 采用主线有界显示投影及真实字段裁剪标记 | 原生前台/后台统一投影；Rust history/live 分别保 text/thinking 的完整性及真正空 final，保消息实际 append 身份 |
| D04 | 采用主线临时 SQLite 完成 ID 去重及回执回收 | Electron 与 interactive Node sidecar 均显式装配、关闭归档，数据库惰性开启；默认只读 sidecar 保原行为，归档保持未装配 |
| D05–D07、D30 | 采用主线 Store 队列、解析、明确失败恢复及认证元数据 singleflight | 保显式 profile/SDK 根、账期起始日、owner 发布回调与原生明确未发布错误类别；应用内认证动作仍须明确意图 |
| D08–D10 | 采用主线 shell 关键词提示、能力/plan 逻辑与子会话最佳努力显示 | Bridge 使用真实 root 回执对象的新来源接口，移除旧显示预留 ACK；保原生任务 factory、时钟和私有通道 |
| D11–D13 | 采用主线副本成功后采集/warning、缓存 stamp 命中与账本新格式/恢复语义 | 保原生会话文件发布及 Root 采用事实；账本 warning 经 private hooks→G1 receipt→Rust Sessions 提示，保成功和后续接管 |
| D14–D16 | 采用主线图片验证去重、真实 inFlight、参考图与 MCP/结构化结果新语义 | 共享纯字节快照 helper 移至 `src/main/agent/generated-image-bytes.ts`；保原生跨进程生图来源、独立预览验证及消费者 |
| D17–D20 | 采用主线 spawn/close 分类、流程恢复与持久化、插件目录合流和 PTY 配额/回收 | 保 CommandRunner 原生 stdin/env/output/closeReceipt、事件 sink、固定 Node、workflow policy pipe 和 receipt-only 维护接口；已收口只读失败沿普通错误处理 |
| D21–D22 | React/Electron 生命周期修复、统一导出、组织 typed patch 与共享协议随 main | 保 GPUI 常驻界面、草稿/阅读/布局与原生组织成员/选择意图；原生前端消费新的显示及 warning 数据 |
| D23–D26 | ComputerUse 源码完整采用主线新协议、观察/控制策略、统计/关闭分层和 GPU 判定范围 | GPUI 相关服务与开发能力仍沿既有关闭状态，未执行 Portal、捕获、输入或模型链路 |
| D27–D29 | 双平台质量门、失败摘要、版本/锁文件、安装脚本及对应回归/文档随 main | 保 GPUI dev 分流、SDK host patch、ESM 多入口、固定 Node manifest/hash 门与全部原生阶段记录 |

### 初轮静态核对与当时剩余门

以下保留第 8 节前的历史状态；后续完整 coverage、Rust、Node 构件和限定业务进程已执行，当前结论见第 9 节。

- 已核：两侧固定 SHA、原生路径保留、全部冲突标记及索引清理、`git diff --check`；关键旧接口/被删模块的源码与测试引用已清理。
- 已核：多项精简模块与 main 完全一致；有差异的共享模块集中在显式 host/路径/FD3/事件、字节快照、显示和会话效果适配。
- 回归源码已调整：四管道退出、旧回执接口、显式路径、主线提问队列/普通失败恢复、已收口共享保存错误退出及原生 ledger warning。旧永久锁存/额外准入专属断言随对应实现调整；实际执行的限定子集见第 8 节，其余用例保持未执行。
- 尚未执行：完整测试/coverage、原生 Rust 检查、构建、E2E/GUI、应用内 SDK/认证/真实模型、观察/输入、真实 Git/工作流业务、安装与发布。
- `node:sqlite` 为新运行时需求；当前选用的固定 Node/Electron、跨平台打包及 ESM 构件仍待实际兼容验证。
- 旧隔离构件、source/hash seal、SDK/faux 与 GUI 收据保持原文件和原快照范围。本次同步尚未生成新构件或完整业务验收凭证，G4 继续待签收。

## 8. 获准的类型检查与最小定向回归（初轮快照）

用户另行批准“类型检查和最小定向回归，暂不构建或提交”。以下均在当前 GPUI 工作树执行；应用内认证/模型/收费、Portal/输入、GUI、构建、安装及发布保持原授权边界。

### 初轮失败与修复

1. 首轮 `npm run typecheck` 在 Node 配置报告 `ProfileWriter` 仍导入主线已移除的 `directoryChain`，以及入口未使用的 owner helper。修复为复用 main 的 `directoryProof/checkDirectories` 和移除未用导入，保本 profile marker 的实际身份/排空逻辑。
2. 首轮 6 文件定向回归为 57 通过、1 失败：原子发布回归仍断言直接抛原 Error，原生适配已使用 `AtomicJsonPrecommitError`。修复断言核对明确未发布类别及原 `cause`；随后该文件与 ProfileWriter 关联回归合计 8 项通过。
3. 第二轮类型检查已通过 Node/renderer 配置，test 配置继续发现合并残留的 fixture 问题：样本 content 类型、未用 import、显式 Store 路径、HostEventSink、旧 workflow helper/FD mock 与未定义 prepare。逐项适配；主线已移除的 storageOpen/finalFlush 永久隔离断言，替换为明确已收口失败后的显式重试/保源回归，保原生角色维护相关覆盖。
4. 修复后的精确执行结果如下。重复运行计入对应检查历史，覆盖范围按最终唯一用例计数。

### 最终收据

| 检查 | 实际命令/范围 | 结果 |
| --- | --- | --- |
| TypeScript | `npm run typecheck`：`tsconfig.node.json` → `tsconfig.web.json` → `tsconfig.test.json`，均为 noEmit | 退出码 0，三套通过 |
| 定向 Node 回归 | 下列 7 个完整测试文件，`--maxWorkers=2` | 7 文件、62 项通过 |
| 工作流最小回归 | `tests/unit/workflow-manager.test.ts`，筛选 `allows an explicit (role-policy write|storage) retry`，`--maxWorkers=1` | 2 项通过，另 28 项按筛选跳过 |
| 静态 Git 复核 | 冲突标记/未合并索引扫描、`git diff --check`、暂存 diff 检查 | 已清冲突；最终代码与文档暂存，合并未提交 |

7 个完整测试文件：

- `tests/unit/atomic-json-file.test.ts`
- `tests/unit/agent-bridge-shutdown.test.ts`
- `tests/unit/native-display-payload.test.ts`
- `tests/unit/native-generated-images.test.ts`
- `tests/unit/native-p4-session-source.test.ts`
- `tests/unit/question-settings-pending.test.ts`
- `tests/unit/host-profile-writer.test.ts`

合计为 8 个文件中的 64 项唯一限定用例。四管道退出使用 mock Child/stdio，显示/图片/会话使用受控 fixture，ProfileWriter 只操作测试临时根；工作流筛选仅覆盖本地临时配置与明确已收口保存失败重试。此范围未运行完整 Agent/Workflow SDK 进程、真实模型、原生窗口或跨平台系统链路。

npm 输出既有 `electron_mirror` 配置弃用提示，检查退出码如上；该轮保持安装/依赖配置原样。当时尚缺的 Rust、Node 构件/SQLite 和限定进程证据已在后续补充，完整 Electron/跨平台、GUI 与 G4 仍沿各自门。

## 9. 同步后集中验证与源码收敛

main 合并与本轮 narrow 生产修复尚未提交；源码与非 GUI 集中验证已收敛。详细路径、计数及 raw/qualified 差分集中见 [P4 当前证据](gpui-p4-business-workbench.md#同步后当前源码与非-gui-集中收敛)，审计交接为 `$HOME/.cache/pion/gpui-migration/node/p4-final-audit-20261113/audit-handoff.md`，最新子代理交接单列其中。

- 当前 canonical full 为383 files /8142 tests 全通过、coverage producer0/lcov 已输出、extraUnhandled0；三套 types0、native MJS5 files/13 passed。Rust all-target build0/test0、311 passed/7 ignored，outer owner rc 未捕获，保留该缺口；source/SDK/Node/harness 按各收据前后相同。
- Bridge child-exit observer 真实3/4 FD 与原 stop 屏障分责；ToolPermissionStore 注入 provider ENOENT 拒绝/deny 快照，真实文件 ENOENT 默认及显式恢复；八 Store 共用 settleJsonQueue，普通 closed failure 可 retry、explicit closeUnknown 锁存原原因、actual pending 持续 hold，独立 tail 收口无 unhandled。Capability post-publication guard/cache unknown 与显式重读仍随 main，未强改缓存语义；上述修复已纳入当前 full。
- raw offline dual-module/Web Storage/unpatched SDK 与后续69 mocks 失败各保 scope；private SDK copy1279/exact patch 两文件、internal deps1783只读，仅隔离副本，无安装或项目依赖修改。
- 原 Node compile 成功、postcompile scanner 误读 Undici JSDoc 目录导致 builder1 保留；独立 postpublication qualification0 与新辅助11-entry/17-output fixture 构件分开记账。196 production inputs 不变、24 registry sources/39 consumer reachability、policy one-claim/syntax/SQLite 及新 owner 收据正面；旧 v15b 继续只签旧快照，发行门保留。
- 当前 models/cap/mode/Usage/冷目录及只读拒绝、合成仓库 Git 实写、Session copy/fork/migrate effects 与独立 active-delete/CAS/Root2 重启、Workflow shell-allow 维护及正确 partial cleanup 已有限定实际收据。人工 interrupted resume 保人工来源；Reviewer EIO/未 merge candidate/warning/无 cleanupCompletedAt、旧 operation-failed 与未知 owner 均保留。
- checkpoint/steer/listener 三 case 证实原 gate 占槽、release 后单项 FIFO、所属 SDK/owner 实际收口，仅同进程 direct composition/local faux，非 GUI。当前 main 子代理已核最佳努力 starting、真实 parent2/child6 callbacks、实际 child read/write bytes 与 exact root/run；gen0→agent_start gen1 被 fixture 误断言恒等的原 false 保留，后续 stale/foreign 负例未执行，旧 source04 仅保原快照。

本节为既有证据静态同步，本次无新 tests/types/build/SDK/GUI 执行。新 qualified close 按实例记账，旧 unknown/marker/observer 保留，无全局释放结论。按用户最新决定，P4 实现任务 #5 已完成，G4 留待后续 UI 迭代联合验收；A/B/JPEG 目视恢复、八域完整 UI、混排/编号/Markdown 真 paint、子会话 inert 及原后台/几何门待恢复后逐域签收。Auth、真实模型/费用、公网生图/资源及 OS clipboard 实写独立准入，P5–P7 原范围保持。
