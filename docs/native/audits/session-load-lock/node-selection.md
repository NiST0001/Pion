# 会话加载锁定：Node 选择与模式回执

基线 `4a535ebc`；本轮只沿会话打开链定位，未读取真实 profile、会话或认证资料。

## 已复现的可达条件

1. 用户明确选择已有会话，`conversation.resume` 沿原 `prepareNativeConversation(..., { resume: true })` 打开它。
2. 后端首次恢复，`backend.modePrimed` 尚未建立；真实 `getState()` 已返回，身份及当前选择均匹配。
3. `querySessionInfo()` 此时先投影 `nativeControls.mode = null`。
4. 随后的同 client、同 capability epoch 的 `getEntries()` 成功读取当前分支 `plan-mode-state`，将 `backend.modePrimed` 设置成 `build` 或 `plan`。
5. 原实现直接返回第 3 步的旧 `info`：Resume 成功且后端已确认模式，UI 却收到空模式。GPUI `current_mode()`／`can_send()` 要求已确认模式，安静会话在后续 State 更新前呈现发送停用。后端快照同样保留该旧控制字段。

mock 原实现：`build`、`plan` 两个断言均收到 `mode: null`；读取失败的 `unknown` 情形原样保留空模式。此证据确认一条可达缺陷，原用户事故的具体触发包仍缺现场收据。

## 最小修复

`src/main/agent/agent-bridge.ts` 在原分支观察真正确认模式的位置，同步该次 `info.nativeControls.mode`。返回值和已存的同一 STATE 对象一起更新；沿原 client／epoch／选择 guard，无新 RPC、自动 Resume／Send、超时或长期锁。未知模式仍保未知。

## 其他链路核对

- `conversation.select` 仅采用意图；新选择修订退休旧显示。`withExternalMutation` 的原 Promise 成功或拒绝均释放所属选择的槽，Send／Abort 也在 finally 释放。旧目标真实未 settle 的工作按同 cwd/path 关联，继续留原槽；无关会话的工作采用独立选择。
- Resume 的 `getState` 普通拒绝向原请求返回失败；现有 mock 已覆盖同一 busy backend 后续明确 Resume 成功。状态读取沿原 client，零 persisted-history／SDK-start fallback。
- 普通 `SessionManager.open` 缓存及共享 stat 的 waiters 在 finally 收口；失败没有新增永久标记。旧选择及删除在真实 open 前后检查归属。
- 只读检查安装 SDK 的公开 `session-manager.js`：v1→v2 改条目树 ID，v2→v3 改消息类型，均保 header ID 和已有显式文件路径。空文件修复会建立新 ID，常规迁移没有观察到重命名已有会话路径的分支。本轮保留真实 header/cwd/path 与 runtime STATE 的身份核验，未将不同会话冒认为原目标。
- `captureNativeConversationSend` 仍核已有后端、client、选中目标和模式；execution deny、信任、计划模式及工具权限接线保持。

## 修改与验证

- `src/main/agent/agent-bridge.ts`：同次已确认模式写入 Resume 回执。
- `tests/unit/host/native/native-conversation-prepare.test.ts`：增强原 build／plan／unknown 三例，核返回及缓存的模式；移除 `4a535ebc` 已删除 quarantine 路径的陈旧测试参数（该用例原先等待未释放的 fixture startPromise 并超时）。
- 最终定向命令：`./node_modules/.bin/vitest run tests/unit/host/native/native-conversation-prepare.test.ts --maxWorkers=2 --pool=threads --reporter=verbose`，43 项通过。
- 曾联跑 `native-conversation.test.ts`：其 64 项通过、2 项旧解析限制断言失败（大正文／Resume 额外字段），未修改该文件；prepare 初轮同时暴露上述陈旧 quarantine 测试超时。默认 pool 及部分单 worker 尝试在导入阶段等待超过命令时限，后续 threads 双 worker 完整执行成功；记录各轮事实，不计作通过。
- 未运行类型检查、构建、GUI、真实 SDK 工厂／模型／认证／网络、用户资料操作或 Git 写入。测试通过范围限纯 mock 链路。

本轮行为需由协调者同步工作区概要；AGENTS.md、功能契约及其他 owner 文件保持原样。
