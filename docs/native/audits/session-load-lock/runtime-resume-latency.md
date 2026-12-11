# SDK Resume：整树 RPC 与行解码延迟

## 范围

- 原源：本工作树 `6851d0f7`，对照 `42742fa5`。仅新增受控 stdio probe 和本报告；生产源码、依赖及 Rust 未修改。
- 未读取用户资料或 profile；未启动 SDK Agent／Model／Auth／网络。实际使用本地 SDK `RpcClient`，子进程仅运行本仓库合成 peer。
- 此处覆盖 SDK RPC 命令、真实子进程 stdio、SDK 行解码和 JSON parse；真实 SDK 初始化、扩展／MCP、用户会话打开及 GUI 尚待分开验收。此前 Node 副本 CPU 1.77s 与 Rust 投影约 1s 仅覆盖所属局部。

## 已复现的关键问题

`AgentBridge.prepareNativeConversation` 为恢复一个模式，`await client.getEntries()` 传回整份 SDK entries。SDK LF reader 对每个 stdout chunk 都执行 `buffer += chunk; buffer.indexOf("\n")`，从已有大字符串开头反复扫描；V8 同时反复展平不断变大的串。巨单行响应呈接近平方增长。

244 MiB 合成 payload 的实际 `get_entries` 响应为 **255,880,979 bytes**，同次仅 **96 bytes** 的 `get_state` 排在其后：

| payload | SDK 原 reader：全部 stdio 收口 | entries 结果 | 小 State 结果 | peer stringify | 最终 JSON parse 合计 |
| --- | ---: | --- | --- | ---: | ---: |
| 16 MiB | 0.712s | 0.711s 成功 | 0.711s 成功 | 18.7ms | 2.9ms |
| 32 MiB | 2.872s | 2.871s 成功 | 2.871s 成功 | 47.6ms | 12.8ms |
| 64 MiB | 11.594s | 11.593s 成功 | 11.593s 成功 | 98.1ms | 22.2ms |
| 244 MiB | **175.508s** | **30.020s SDK 原超时** | **30.020s SDK 原超时** | 334.8ms | 166.3ms |

244 MiB 原 reader 收到 5,176 个物理 chunk，事件循环采样最大间隔 2.150s。两请求的原 SDK 30s timer 已移除 pending，stdout 仍持续读取约 145s 才完成大行。迟到 response 经 `RpcClient.handleLine` 转交 event listeners，原调用已拒绝；这条迟到路径属于 SDK 现实现，probe 未添加重发或等待期限。

**对照只替换 probe 内 reader，保持同一个真实 RpcClient、同样 payload、stdio 和 JSON.parse**：按新 chunk 扫 LF、完整记录才 join/decode，244 MiB 在 **0.411s** 全部收口，entries／State 均成功；peer stringify 181.0ms、parse 80.9ms、最大事件循环间隔 138ms。16／32／64 MiB 为 0.036／0.061／0.127s。两组运行有正常冷暖差异，平方增长与秒级差距明确。线性 reader 仅为对照夹具，未接生产。

这已给出“几十秒 + 普通 State 一起失败”的可失败证据；真实 ComputerUse 会话的具体耗时仍需原现场核对。此次 payload 为重复 ASCII 文本的 244 个 toolResult，无私有资料、真实条目分布或图片成本。

## 精确调用链与归属

### 恢复路径

1. `src/host/agent-service.ts:442` 的 `prepareResume` → `bridge.withSessionOperation` → `prepareNativeConversation(..., { resume: true })`。
2. `src/main/agent/agent-bridge.ts:7420`：选择 → `ensureActiveBackend` → `getNativeConversationState` → `bindBackendSession` → `resume && modePrimed === undefined` 分支。
3. 同文件 `:7506` 的 `client.getEntries()` 无 `since`，为了寻找最后一枚 `plan-mode-state` custom entry，取得全部历史正文和工具输出。`sessionBranch(...).findLast(...)` 在整行解码成功后才执行。
4. 本地 SDK `node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-client.js` 的 `getEntries` → `send({type:"get_entries", since})`；`send` 的原 30s timer 存在。
5. SDK `dist/modes/rpc/rpc-mode.js:503`：`sessionManager.getEntries()`，无 since 时保全部条目；`success(...,{entries,leafId})`。
6. SDK 同文件 `output` 调 `serializeJsonLine` → 同步 `JSON.stringify` → raw stdout。该响应为单个 LF 结尾的 JSONL 记录；GPUI G1 的物理分片改进位于后续另一条链路，对此 SDK→Bridge 数据流无作用。
7. SDK `dist/modes/rpc/jsonl.js:18` 的 `attachJsonlLineReader` 重复全 buffer 扫描；`rpc-client.js:417` 的 `handleLine` 最后才 JSON.parse、完成 pending。

`dist/index.js` 直接导出同一 unbundled RpcClient，生产 Node 依赖打包保留其逻辑。SDK bundle 的 JSONL 同源实现亦有相同累计 buffer 搜索。probe 精确导入 unbundled 文件，避开完整 SDK 顶层加载对隔离环境的影响。

### State／Resume／history 并发

- `withSessionOperation`（Bridge `:1289`）仅执行准入、`await operation()`、finally 安排 capability applications；无全局 Promise 队列。
- `assertHistoryAvailable`（`:1275`）仅判断宿主关闭／stopping；无每次遍历整树或正文签名。
- conversation 的 `withExternalMutation`（`conversation.ts:469`）按当前 selection 持真实 Promise；普通完成／拒绝均释放。Resume 等完整模式观察期间该 selection 保真实 mutation pending。
- `getNativeConversationState`（Bridge `:7607`）直接 `querySessionInfo` → 该 client 的 `getState`，无等待 history Promise。SDK RPC input handler 对每行 `void handleInputLine`，具独立 request id；但单 stdout 前序巨行挡住后续 State 字节，Node 同线程 reader 还会争用 history 投影的事件循环。这是可复现的传输队头阻塞。
- `getSessionHistorySnapshot`（Bridge `:5672`）→ `withListedSessionOpen` → cached SDK `SessionManager`，与运行时 `client.getEntries` 分属两个进程／图。此前直接给 HistoryReader 一个已解析副本，会完全跳过这里的运行时恢复巨行。
- `NativeHistoryReader.run`（`history-reader.ts:720`）仅在无 SDK source 的显式只读路径拒并发；普通注入 source 路径直接并行并共享 immutable snapshot，无额外整图 clone。history 的可见轨道资格与 Rust 端实际采用仍由父任务核对。

### mode 空值与普通失败

- Bridge 恢复 `getEntries` 拒绝被局部 `catch` 吞成可选 mode 观察失败；原 `modePrimed` 保 undefined，已获得真实 State 的 activation 可继续返回。
- `captureNativeModeTarget` 的 `read`（Bridge `:6297`）只读 `backend.modePrimed ?? null`，零恢复读；空缓存会持续返回 null。`projectNativeSessionControls`（`:7808`）亦从同字段投影。
- 明确重选可再次运行 Resume 的观察分支；在 SDK reader 仍排空旧巨行时，新的 State／entries 还受同 stdout 阻塞。此处无自动重发，probe 也只发两次各一条原命令。
- 激活／mode／idle 均须真实运行事实。磁盘 manager 已读出的 branch 或 desiredModes 缓存适合显示，直接代替运行中实例的模式会改变事实来源，本报告未作此改动。

## 42742fa5 → 6851d0f7 对照

- `42742fa5` 的 `prepareNativeConversation:7954–7977` 已有相同恢复 `await client.getEntries()` 和失败后 mode 空值；`6851d0f7:7495–7525` 保留此完整 RPC。
- 新版增加 `if (info.nativeControls) info.nativeControls.mode = mode`，解决成功观察后的同回执采用，未改变巨响应大小或 SDK reader。
- Provider mutation／path quarantine 等额外准入已在差异中删除；`session-source.ts` 仍复用 SDK manager／单次 pending stat，未见常规读新增整树 nofollow/hash 重验。
- 两版依赖均为 SDK 1.4.0，reader 源位于依赖安装目录，Git 两提交并未跟踪其内容变化。报告基于当前安装源，未冒称旧安装字节已独立保存验证。
- 因此 6851d0f7 局部 history 编码提升可以成立，同时遗留运行时整树 RPC 仍足以拖慢整个打开过程。旧 Electron／其他更早版本的端到端首显速度没有在此次 probe 中复现。

## 必要等待与可收敛位置（供父任务决定）

保留：真实 child 启动／策略 pipe ready、原 State 确认实例和 session、真实 client／capability epoch、在途响应及退出收口、计划权限语义。startup 的 `startPromise`（Bridge `:3945`）还等待 model preference 和 capability commands；此次未启动真实 SDK，相关实际延迟保持待测。

可直接依据本次证据收敛：

1. SDK transport reader 改为增量 LF 搜索，继续保完整 UTF-8／CRLF／多记录／真实 pending 语义。单纯调 timer 或缩短显示文字均无法去除已实测的平方成本。遵守依赖目录约束，应在应用持有的 RpcClient transport 适配或上游源实现；本子任务无生产修改。
2. 模式观察避免为单个 custom marker 把全部正文再运过 stdio。现有 first-party plan 扩展 `plan-mode.ts:95` 的 `restore(ctx)` 已在真实 session_start 的当前 runtime 扫描原 branch；可由该次实际恢复产生窄模式事实，并复用原 epoch／receipt 传出。需要核事件顺序和重绑语义，由父任务整合。禁止用文件内容伪造模式／活性。
3. Resume 的真实 activation 与可选模式观察如何分离，应沿现有原生 owner 调整；普通 history 首显和轨道接入无需等待巨 raw tree。具体 Rust gate 属父任务范围。

## 复现和验证

新增 `tests/native/sdk-resume-stdio-latency.mjs`，显式手动执行：

```sh
node tests/native/sdk-resume-stdio-latency.mjs 16 32 64 244
node tests/native/sdk-resume-stdio-latency.mjs --linear 16 32 64 244
```

probe 以实际 SDK RpcClient.start 启动受控 peer，peer 回完整 `get_entries` 后回小 State；stdin end 后自然写完 stdout 并退出。线性对照仅替换测试内 reader，无额外 timer、永久锁、配额、消息重发、SDK Agent 或授权动作。实际执行上述两条，共八个 size／reader 组合。未执行全仓类型检查、构建、真实 SDK／Auth、业务窗口、网络或用户资料读取。
