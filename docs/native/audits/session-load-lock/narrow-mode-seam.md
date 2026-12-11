# SDK 恢复模式窄事实接缝核查

范围：只读源码核查与进程内 mock；仅新增本报告。生产接线由父任务决定，以下建议均未实现。未启动真实 SDK、用户资料、GUI、网络或提供商请求。

## 结论

1. `prepareNativeConversation()` 的恢复模式观察确实执行 `await client.getEntries()`，随后只找当前分支最后一个 `plan-mode-state`。SDK 的 `get_entries` 返回**整棵树的所有 entry**及 leaf；为一个 Build/Plan 值付出了整树 JSON 编码、stdio、解码和重建分支的代价。SDK JSONL 加载复杂度另归生产修复，本报告未改动。
2. **实际模式在 SDK 内早已恢复，但当前没有已传出、仅待 Bridge 采用的 Build/Plan 窄事实。** `plan-mode.ts` 的 `enabled` 闭包是精确事实源；`session_start` / `session_tree` 在真实 manager 上完成 `restore(ctx)` 并应用工具集。现有 capability notice、FD3 task/image receipt、SDK State 均未携此值。
3. 可以复用现有接缝，省去该整树 RPC：将第一方 plan factory 的恢复结果用**私有函数回调**交给 `runtime-host`，再选择扩展现有可信 capability notice，或沿现有 FD3 publish/cache 路径传窄 receipt。无需 prompt、额外 SDK 启动、额外认证或新框架。
4. **最小首选为扩展现有 capability notice**：启动流程本来已经 `getState()` → `readCapabilityCommands()`；plan CLI hook 排在 inline capability hook 前。补齐私有结果来源后，这次现成读取可顺带带回 mode。若要求同 client 的任意后续 tree/reload 立即同步 Bridge，则 FD3 窄发布更直接；现有 notice 在 Bridge 缓存后并无每次 tree 的 push。两种方案均需改生产，当前状态尚未接入。

## 核查依据与真实调用链

已读 `docs/feature-contracts.md`：当前 GPUI 首阶段、会话加载收口、Agent sidecar/第四 pipe、SDK 与原生扩展、工具与能力开关、原生斜杠命令章节。约束包括：模式来自实际分支；notice 以真实命令来源核 client/cwd/path/revision/runtimeId；FD3 以捕获的 pipe/backend 为软件归属；权限、信任、ceiling 及真实 pending 沿原路径。

### A. Bridge 当前慢路径

- `src/host/agent-service.ts:427,443`：Send/Resume 经同一 `prepareNativeConversation`。
- `src/main/agent/agent-bridge.ts:7420–7528`：选择 → `ensureActiveBackend` → 实际 State 身份核验 → Resume 下 `modePrimed === undefined` → 检查 capability notice/client/epoch 与 `/plan` 的真实 CLI 来源 → `client.getEntries()` → `sessionBranch(entries, leafId)` → 最后一个模式 marker → `modePrimed` / `desiredModes` / 同次返回 `info.nativeControls.mode`。
- 本地 SDK `node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-mode.js:503–513`：`get_entries` 调 `session.sessionManager.getEntries()`，默认返回全树，并非当前 branch，也非窄状态读取。
- `agent-bridge.ts:3975–4000`：现有启动就绪顺序已有一次成功 State round trip，以及 capability notice 的 `getCommands()` 读取。扩展这次 notice 无需新增树读取。

### B. SDK 里模式何时成为事实

- `src/main/agent/plan-mode.ts:43–116`：`enabled`、`toolsBeforePlanMode` 为 factory 闭包状态；`restore(ctx)` 遍历 **ctx 当前实际 manager 的 getBranch()**，恢复最后模式 marker，并调用 `enableTools` / `restoreTools`。
- `plan-mode.ts:184–193`：`session_start` 和 `session_tree` 都先 restore，再执行计划工具集应用；当前无 mode callback、无 mode notice、无 FD3 发布。启动 restore 不调用 notify；命令 notify 是人类文案，缺结构化身份。
- `runtime-host.ts:57–85,116–123,171–186,211–235`：每个实际 SDK runtime 有独立 `epoch` 与 `runtimeId=randomUUID()`；`sessionManager` 由实际 SDK factory 参数捕获；`createAgentSessionFromServices` 创建后 `parent=created.session`，然后 attach 现有 receipts；这一刻尚未调用生命周期 hook。
- SDK `dist/core/agent-session.js:2660–2682`：`bindExtensions()` 应用绑定，然后 **await runner.emit(session_start)**；后续才扩展资源。
- SDK `dist/core/extensions/runner.js:810–840`：emit 对 extension 列表及各 handler 顺序 await；handler 抛错转 `extension_error` 后继续。因此发布点应在第一方 restore 及工具应用成功之后，缺少发布保持 unknown。仅看到 State 成功或 session_start 事件名，尚缺 restore 成功事实。
- SDK `runner.js:630–640`：`ctx.sessionManager` 返回 runner 实际持有的 manager，有 runner 活性检查；可在私有回调中按对象与 `parent.sessionManager` 对齐，沿已有 receipt 的对象身份接缝复用。

### C. Hook 顺序的确有可复用窗口

- `runtime-host.ts:176–186`：plan 当前作为 `additionalExtensionPaths` 的 CLI 模块；capability 是 `extensionFactories` 中的 inline factory。
- SDK `dist/core/resource-loader.js:549–575`：最终 extension 顺序先按实际 `extensionPaths` 排列，然后 append inline factories；`loadExtensionFactories` 保输入次序。
- `src/main/agent/capability-policy.ts:234–246`：inline capability `session_start/session_tree` 中 filter tools、refresh notice。因此当前正常加载顺序为：**plan restore/apply → inline capability refreshNotice → bindExtensions 完成 → 后续 getCommands**。
- 若将 plan 改为私有 callback 的 inline factory，要明确放在 capability factory 前；沿用 task 的 compiled factory 模式后，旧 CLI plan 应退出同次加载，保留一个 `/plan` 实例。顺序调整属于必要接线，勿让旧 CLI 和新 inline 双跑。
- SDK `dist/core/agent-session-runtime.js:118–146`：`switchSession` 建立目标 manager → 等旧 shutdown → createRuntime → apply → await rebind。RPC `switch_session` (`rpc-mode.js:474–480`) 成功后还会再 `rebindSession()`；当前 SDK 可重复触发同 runtime 的 session_start。receipt 更新应允许真实重复 hook，避免把重复 restore 当成另一个 runtime。

## 现有窄状态到底有什么

| 现有通道 | 当前事实 | 对恢复 mode 的缺口 |
|---|---|---|
| `/plan` 命令注册 | 唯一命令及真实 CLI source | description 固定，未携 enabled / sessionId / branch 状态 |
| `<inline:pion-capability-policy>` notice | version/revision/runtimeId/cwd/sessionPath/subagentsEnabled/items/notices | 没有 mode、sessionId、branch observation；active tools 少可能由多个原因产生，无法据此判断 Plan |
| SDK `get_state` | sessionId/sessionFile、model/thinking、运行态等 | 无 Pion plan-mode 闭包字段 |
| FD3 `nativeTasks.publish` | runtimeId/revision/cwd/path/id/leaf/tasks，实际第一方 mutation callback | task restore/list 明确不发正面回执；任务状态与 mode 无关系 |
| FD3 image / message identities / timing | 原图事务或实际 append 的消息/轮末身份 | 无 plan 恢复回执 |
| extension UI notify/stdout event | 任意扩展可发文字或普通 SDK 事件 | 缺第一方 mode 闭包来源证明 |
| `modePrimed` / `desiredModes` | Bridge 已确认/期望的控制值 | 当前实例刚恢复后的事实仍须源端观察，缓存未代替观察 |

`capability-policy.ts:73–96,201–227` 的 notice 显式投影字段；`capability-state.ts:206–241` 再按白名单 parse，新增字段需两侧共同接上，否则会丢失。当前无潜藏的 mode 字段可直接采用。

`capability-policy.ts` 的 `before_agent_start` 虽使用 `sessionMode(ctx.sessionManager.getBranch())`，它仅用于执行交集，既未发布值，也晚于恢复就绪，且本任务禁止借 prompt 触发它。

## 来源与现有边界

### 可信 capability notice 可复用什么

`capability-state.ts:198–203` 要求唯一 command name、`source=extension` 和 SDK 生成的实际 `sourceInfo`；inline notice 必须来自 `<inline:pion-capability-policy>`、inline/temporary/top-level。SDK `rpc-mode.js:540–550` 从 `extensionRunner.getRegisteredCommands()` 取真实 sourceInfo，未从扩展 UI event 接受来源字符串。

`agent-bridge.ts:847–903` 在读取前捕获 backend/client/cwd/path/lifecycle generation/epoch/trust，读取后复核，再核 notice revision/runtimeId/retiredRuntimeIds，缓存 noticeClient、capabilityNoticeEpoch。此链足以承载同一个可信 notice 内新增的 mode，只要 mode 的生产源是第一方 plan 闭包私有 callback。

不要新增公开 `pi.events.on('mode', ...)`、任意 stdout payload 接收器，或允许插件传一个 `source:'plan'` 自报来源。SDK 普通 extension API 发布的事件正文缺该权威。

### FD3 可复用什么

- `runtime-host.ts` 的完整 policy 仅在组合闭包中；给工具的 `scopedPolicy` 只带执行、提问等现成接口，未暴露 publish ports。
- `src/shared/desktop-protocol/policy-runtime.ts:6–9,85–101` 已说明：软件边界由实际继承 pipe 及捕获 owner 提供；同进程恶意代码直接访问 FD 超出这条软件边界。沿用这一声明，无新增安全承诺或鉴权。
- `agent-bridge.ts:3815–3833` 将 pipe 放进 `WeakMap<RpcClient,...>`，捕获实际 backend/client/cwd；`policy-pipe.ts:205–219,277–281` 已有 typed publish→缓存→同步 read 的形状。
- `native-task-receipts.ts` 有 compiled factory + 私有回调 + attach actual session 的先例，但其全分支对象逐项验证、撤权锁存等 task 专属逻辑无需复制到 mode。本任务只需从已成功 restore 的第一方闭包取布尔值和实际 manager 身份。

## 最小方案选择（待父决定）

### 方案 1：扩展现有 capability notice，首开读取零新增 RPC

必要修改：

1. `plan-mode.ts` 抽出与现有工具语义相同的 compiled factory，允许组合端传私有 `onRestored` / `onModeChanged` 回调；`session_start/session_tree` 在 restore 和工具应用成功后提交 `enabled`。命令变更成功后也同步实际状态；普通 notify 不作来源。
2. `runtime-host.ts` 实例内持一份窄事实，callback 捕获原 runtimeId/epoch/实际 manager；plan factory 排在 capability factory 前，移除同次 CLI 重复实例。沿用已有 `policyEpoch` / retire 生命周期，旧 callback 无权写新 runtime 状态。
3. `capability-policy.ts` 从这个私有 getter读取 mode observation，加入 notice；尚未 restore 的阶段省略，成功恢复 Build 时才显式发布 `build`。
4. `shared/capability-settings.ts`、`capability-state.ts` 扩展同一 DTO/白名单。现有 outer notice 已有 cwd/path/runtimeId/revision；新增最少 `sessionId` 和 `mode: 'build'|'plan'`。同路径 tree 后若缓存仍长期复用，需带 `modeRevision`（runtime 内恢复/改变代际）；有现成 consumer 使用分支 leaf 时可附 `leafId` 作观察信息。**leaf 会因正常 append 前进，不宜把后续每次 leaf 不同当模式失效。**
5. `agent-bridge.ts` 在原 capability adoption 和 prepare 的同次有效 State 身份下采用 observation，填充 modePrimed / 同次返回 info；删除 mode 观察用的 getEntries。mode 缺失仍维持 unknown，不写默认 Build。
6. 现有 `/plan` 来源核验依赖 CLI `planCommandPath`，若迁成 inline，需一起更新 `capability-state`/Bridge 的命令来源检查；保持唯一第一方实际 source，避免留下过时 path。

限制：现有 notice 仅在 `getCommands()` 时跨进程读取。runtime 内 tree hook 已 refresh description，Bridge 仍可能留旧 cached notice。首开已有启动读取可覆盖；若同 client 可在后台自行 tree/reload，须在现成 tree/replacement 成功接续中重新采用 notice，或选方案 2。单纯给旧缓存加一个 mode 字段将留下此缺口。即使 `modePrimed` 已有值，真实 tree 的新 mode 仍需更新。

### 方案 2：沿现有 FD3 发布窄 mode receipt

源端使用同样的第一方 compiled factory callback；沿已有 policy channel 增加一个方法及缓存读入口，避免建立新通道、轮询、握手或鉴权。

最小 payload：`{runtimeId, revision, cwd, sessionPath, sessionId, mode}`；`revision` 为同 runtime 的 mode observation 次序。`leafId` 可选，仅记录该次观察所属 branch；未恢复/旧 runtime 退休用 `null` 清现有缓存形状。正面发布在成功 restore/apply 后 await；Bridge 在原 State/session adoption 下按捕获 pipe/client、runtimeId/capability epoch、cwd/path/id采用。runtime replacement/reload 与 tree 各沿原生命周期刷新/清除，迟到旧 callback使用既有 epoch退休。

受影响模块：

- `src/main/agent/plan-mode.ts`：compiled factory / 私有发布 callback。
- `src/main/agent/runtime-host.ts`：同实例绑定、hook顺序、现有 epoch 及 private policy port。
- `src/shared/desktop-protocol/policy-runtime.ts`：窄 receipt type/parser、可选 publish port。
- `src/host/policy-pipe.ts`：同一 FD3 method 分派、缓存、retire 清除、read入口。
- `src/main/agent/agent-bridge.ts`：按原 client/State scope 采用、mode.get/prepare 返回、tree 更新退休、删除整树观察。
- `/plan` 来源若变 inline，同步 `capability-state.ts` 及 Bridge 原来源检查；若源导出方式调整，检查 `slash-command-files.ts` 的现有生成入口。
- 文档：功能契约的 modes/capability/FD3 章节与 AGENTS 概述，待生产方案确定后由父协调。

若使用 FD3，capability notice 无须重复携 mode；同个 receipt 的 runtimeId可与已有 notice核对，无 capability 的组合入口沿原 captured pipe/client 加实际 State identity采用。缺 port 的入口保 unknown，不补树读取或默认 Build。具体选择由父决定。

## 迟到、分支与失败应如何沿原机制处理

- **初次恢复**：只发布 plan restore 已执行成功的结果；SDK吞 hook异常时没有正面事实。成功 restore 发现无 marker而得到 enabled=false，属于实际 Build事实；函数初始 `enabled=false` 尚缺该事实。
- **同路径 SDK 替换**：client可能保持，runtimeId/现有 epoch会换；旧 A callback 与旧 notice不得覆盖新 B，包括 A→B→A。复用已有 epoch/runtime retirement，而非另造 token框架。
- **同 runtime branch切换**：SDK `agent-session.js:3379–3415` 先改变真实 leaf、刷新 context/tool transcript，然后 await `session_tree`；plan hook再次 restore。新观察即使 path/id不变也应取代旧 mode；异步输出沿单调 observation revision保持顺序。
- **重复 session_start**：允许相同 runtime真实再次 restore；无需重复启动SDK或制造业务锁。
- **普通 append**：mode值可持续有效；leaf记录表达来源时刻，正常 append无需触发整树重验。
- **失败**：发布/解析失败保 unknown或旧同源已确认显示，错误归本次观察；不触发 /plan prompt、自动恢复或新长期锁。实际权限/信任/执行工具交集仍归现有代码。

## 本地验证及建议回归

实际执行：一个 Node `vm` 进程内 mock，直接从 `nativePlanModeExtensionSource()` 的源码生成 extension，只替换导出入口供 vm调用。未 import SDK、未打开 manager文件。fake getBranch为输入 fixture；appendEntry设为抛错，确保恢复无写入。

输出顺序：

```text
session_start(Plan marker): tools read/grep/find/ls → after-start:plan
session_tree(no marker): tools read/write → after-tree:build
repeat session_start: rebind-start:build
branchReads=3; registeredCommands=[plan]; outboundModeReceipts=0
```

这验证当前第一方 restore 已可在本地形成真实模式，以及当前没有模式出站；SDK真实串行emit/加载顺序来自上述源码核查，mock未代替SDK运行验证。

生产方案接入后，少量定向测试可覆盖：

- `tests/unit/agent/plan-mode.test.ts`：Plan/Build恢复后才callback，异常不发正面事实，tree反向恢复，重复start，私有callback未挂到pi/events。
- `tests/unit/agent/runtime-host.test.ts`：实际factory注册顺序、唯一plan实例、attach先于hook、旧epoch回调退休；零prompt/额外getEntries/额外SDKstart。
- notice方案：`tests/unit/settings/capability-policy.test.ts` / `capability-state.test.ts`：首个notice含恢复事实、missing保持unknown、伪造命令来源拒绝、同path新runtime与branch revision更新。
- FD3方案：`tests/unit/host/core/host-policy-pipe.test.ts` / `tests/unit/agent/agent-bridge-policy-pipe.test.ts`：原pipe/client归属、替换清缓存、迟到revision、真实State id/path与receipt一致后采用。
- Bridge恢复定向fixture：Plan/Build同次Resume回执有mode、`getEntries`断言调用0、State先发旧回包不覆盖恢复事实、tree改变已有modePrimed、缺事实维持unknown。

上述回归为建议，未新增测试文件、未运行全量测试/构建/类型检查。报告没有实现性能修复，也未声称真实 ComputerUse 大会话速度已改善。
