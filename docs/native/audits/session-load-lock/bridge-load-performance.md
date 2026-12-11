# Bridge 冷加载前段：真实 SDK 合成夹具核查

## 范围与结论

核查 `42742fa5`、`6d2f28a1` 和当前源码的 Bridge/SDK 首次读源。只新增本记录与 `tests/unit/agent/session-load-snapshot-performance.test.ts`，生产文件由父任务集成。

- 普通交互源首次打开确实同步完整解码 JSONL、建 SDK byId，再同步构建完整 entries/branch 和压缩后 context memberships。compaction 只缩减最终上下文，首次文件解码和 ancestry 遍历仍覆盖整条来源。
- 快照冻结是数组及外层对象的浅冻结，正文对象沿 SDK 共享；hash 只输入文件 stat signature 与 leafId。此 seam 没有正文全量 hash、JSON 重编码或深冻结。
- 同一路径未变的顺序/并发快照读取命中同一个 manager 和同一个 snapshot。实测三次并发冷请求合并为一次 SDK open、一次 getBranch、一次 buildContextEntries。
- 对比两个指定旧提交，`getSessionHistorySnapshot` 与 `captureSessionBranch` 起至文件结尾的实现逐字一致；普通 open/source 缓存逻辑一致，差异为额外 quarantine 检查退出。该段缺少支持“本轮引入多倍解码”的证据。
- 保留两处原有额外成本：A→B→A 的单槽 membership 被替换后重建；旧 `openSessionManager` 先缓存却清 signature，之后 `openCurrentSessionSource` 再 open 一次。前者保 parsed manager，后者真实发生两次文件解析。普通 saved-session Resume 使用 current-source 路由，单独复现 cached-only 入口不足以归因所有点击。
- Resume 仍有一个巨量 RPC 候选：`prepareNativeConversation` 返回前，在 `modePrimed === undefined` 且计划命令来源已确认时 `await client.getEntries()`，再用 `sessionBranch` 找最后模式标记。此处获取完整条目正文。它位于真实恢复 pending 内；两个旧提交也有此路径。此次遵守无后端启动边界，未测实际 RPC 延迟。

## 本机夹具收据

执行：

```sh
./node_modules/.bin/vitest run tests/unit/agent/session-load-snapshot-performance.test.ts
```

定向 2 用例通过。夹具全部由测试在临时目录生成，v3 JSONL，各条约 1 KiB 文本；12k/36k 条目，近末尾插一条 compaction，最终 SDK context 513 条。只使用真实 `SessionManager.open/buildContextEntries`、真实 `AgentBridge.prototype.getSessionHistorySnapshot` 和真实 `readPersistedSessionInfo`；Bridge 仅注入空 maps，未调用构造器、Agent 工厂、认证、真实 runtime。无 stub snapshot。

下表是最后一次同进程定向运行的 wall / process CPU 毫秒；CPU 包含 GC 和运行时工作，可能高于 wall。文件为刚写入的合成夹具，OS 页缓存未清理，cold 指应用解析缓存首次打开。各列来自独立步骤，含 JIT/GC 波动，适合该夹具路径对照，实窗耗时另验。

| 阶段 | 12k，14,557,786 B | 36k，43,741,786 B |
| --- | ---: | ---: |
| SDK `open` | 21.23 / 25.34 | 58.39 / 95.28 |
| 已开 manager 的 `buildContextEntries` | 1.54 / 3.71 | 3.90 / 6.01 |
| 已开 manager 的完整 `captureHistorySnapshot` | 2.11 / 3.92 | 6.82 / 14.86 |
| Bridge 冷快照（含 open） | 20.64 / 31.56 | 59.65 / 109.06 |
| Bridge 同路径暖快照 | 3.48 / 12.10 | 0.10 / 0.17 |
| 三次并发暖快照合计 | 0.14 / 0.14 | 0.10 / 0.10 |
| 三次并发冷快照合计 | 19.66 / 27.84 | 57.16 / 121.22 |
| 已开源 persisted metadata 投影 | 1.79 / 2.96 | 3.74 / 5.47 |
| A→B→A 重建快照 | 0.94 / 2.31 | 3.26 / 4.40 |
| cached-only open 后 current 快照（两次 open） | 42.42 / 97.18 | 114.61 / 200.69 |

每个夹具读取前后检查 size/mtime 未变。测试断言 open/getBranch/buildContextEntries/getEntries 次数、对象身份、浅冻结和真实 compaction 结果；耗时无通过阈值。

## 精确调用链

### 首次 Context 前

`agent-service.ts` interactive reader source → `AgentBridge.getSessionHistorySnapshot` → `withListedSessionOpen` → `openCurrentSessionSource`：

1. 各路径 `sessionSourceStats` 共享真实 `stat` promise。
2. signature 由 dev/ino/size/mtimeNs/ctimeNs 拼接；若 manager/signature 命中直接返回。
3. miss 时 `SessionManager.open(target)` 同步执行。SDK 先读 header，再 `loadEntriesFromFile` 逐行 JSON.parse 全文件；v3 已是当前版本时无迁移写回，再 `_buildIndex` 完整建立 byId/leaf。
4. Bridge 以 path/manager/signature/count/leaf 命中唯一 `historyMembership`，相同来源返回同一 snapshot。
5. miss 时 `captureHistorySnapshot` 调用两次 `getEntries`（一次直接复制，一次 SDK buildContextEntries 内部），一次缓存 `getBranch`；后者和 SDK context 各沿 ancestry 遍历，随后浅冻结数组。sha256 输入为 signature 和 leafId。
6. Reader `snapshot()` 发现 `immutableEntries === true`，沿真实 SDK source 复用对象；自定义 mutable source 才走 structuredClone。普通交互跳过只读适配器的 nofollow/procfs/全文件 bytes hash 路径。

此段的同步 open 阶段无法向事件循环让行，约 44 MB 夹具在本机约 60 ms。更大正文的代价仍应按字节量核算，条目数量单独不足以说明现场延迟。

### Context / Resume / State 是否一起重新解码

- Context 与 Resume 都经 `openCurrentSessionSource`；同 stat observation 的 `pending.opened` 和 managers/signatures 使并发等待者共用真实 open。测试直接核实并发冷快照共享，Resume 生产调用链另由静态核对确认。
- Resume 的 `selectListedSession` 接受 opened manager 并传入 `activateLogicalSession`，后者 `captureSessionBranch` 可命中同成员数组。
- `getNativeConversationState` 仅访问已经存在的 backend 并 `querySessionInfo` → client.getState；无 backend 时返回 null，沿此 native State 路径无本地 SessionManager 解析。
- 通用 `getSessionInfoSnapshot` 在 backend 未 running 时走 `readPersistedSessionInfo`。该函数复用 current-source manager，但每次调用 `buildSessionContext`：SDK `buildSessionProjection` 再沿整 branch 求设置与 context，然后解析最终 context messages。该投影与 history snapshot 分开，并未保存到 historyMembership。12k/36k 带 compaction 夹具约 1.8/3.7 ms，正文保留更多时费用会变。
- 真正 runtime 子进程创建另持其 SDK manager；它与主进程 Bridge manager 分属进程。此次未启动该路径，未将主进程暖缓存结果外推到 runtime 启动。

### pending 与显示采用

- Bridge snapshot seam 的 guards 均同步检查实际 owner/删除/缓存归属；其内部没有等待 Resume、State 或 model 的 promise。`sessionSourceStats` pending 仅等实际 stat。
- `conversation.ts::resume` 用 `withExternalMutation` 持本选择 pending，直到 `prepareResume` 完成并 verify 后才赋 `selection.bound`；原 Promise 的成功/失败 settle handler 释放所属在途。
- `prepareNativeConversation` 依次等待 `selectListedSession`、`ensureActiveBackend`、`getNativeConversationState`，再可能等待完整 `client.getEntries` 的模式观察。该最后一步在已取得有效 info 后继续延长 Resume receipt。
- 早期 Context 自身可独立完成；真实前端是否因 Resume/producer 绑定变化退休它，由父任务的 Rust history/rail 采用检查接续。此次未操作 GUI，未宣称现场锁根因已复现。

## 旧提交对照证据

以 `git show` 读取两提交，未 checkout。两个区段的 SHA-256 均相同：

- `session-source.ts` 自 `export function captureSessionBranch` 至结尾：`07c807b160df2f9a3a1415a4c63162581ffc473a59d0214619cf1ad50bac50d1`。
- `agent-bridge.ts` 自 `async getSessionHistorySnapshot` 至下一个文档块：`ca2c491da1cd6a96111a4d98f6aefbc91c1b134627bb7b9d7f442c224b481b39`。

旧提交使用的当时 node_modules/构件未恢复；本收据使用当前工作树实际安装 SDK。源码相同支持路径对照，历史运行速度仍守各自构件及环境范围。

## 父任务最小修复候选

1. **确定的双解析条件**：`openCachedSessionManager` 冷 miss 后删除 signature；随后 current-source 必然 reopen。若实际首显调用经过 cached-only 入口，统一它与 current-source 的已观察签名才有收益；saved Resume 主路径已经共用 current-source。应先核现场入口，再改，避免为了此分支增加重复 stat。
2. **确定的重复投影**：`readPersistedSessionInfo` 每次 `buildSessionContext`。可沿已有 manager/count/leaf 缓存纯 metadata 派生，或复用当前私有源上下文；原 SDK 模型/思考设置及 messageCount 语义需保持。单一记录的小毫秒量级不足以归因多秒锁。
3. **大正文恢复候选**：`prepareNativeConversation` 的可选模式观察完整 `client.getEntries`。已选择时 `activateLogicalSession` 已有同 SDK branch 的 `membership.mode`，但那是主进程磁盘源，真实 runtime 可能先发生分支变化。应优先复用实际运行端的模式事实或提供该事实的窄读取；直接拿磁盘模式替代 runtime 权威会改变语义。此项交父任务结合实际恢复与显示采用处理。

未执行全仓类型检查、全仓测试、构建、网络、安装、GUI、真实用户 profile/session/auth 读取或后端启动。未修改 AGENTS.md：此次仅定向证据与测试，长期行为约束保持。
