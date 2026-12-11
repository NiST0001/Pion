# 打开链余项：只读审查

## 范围与结论

- 审查本工作树实际源码，HEAD `6851d0f7`；对照 `42742fa5` 与 `6851d0f7` 的对应文件。工作树已有大量并行修改，本报告仅新增本文件。
- 阅读 `docs/feature-contracts.md` 当前业务首阶段／补迁约束及实际 SDK `session-manager.js`。未读真实大会话，未启动 SDK Agent、GUI、profile、认证或联网；未运行测试、构建、安装。以下是源码调用次数与复杂度判断，耗时仍待实测。
- 剩余重点：首次 Context 前同步复制全体成员并重复遍历分支；首次 Full 前无条件计算整分支原文指纹；显式打开仍先等 State；SDK manager 的 stamp 与单槽派生缓存存在可重复解析／重算情形。
- `mode` 专用 `client.getEntries()` 整树 RPC 已从当前 `prepareNativeConversation` 删除，第四 pipe 窄事实已接入。Discovery／catalog／token 的并行清理沿各自报告，本报告未将其旧实现列为当前成本。

## 当前实际调用链

### 1. 冷历史首显

```text
BackendChat.select/activate 或 commit_catalog_open
  → ConversationSelect 回执／本地选择采用
  → read_missing_gates + refresh_state + start_initial_history（各自派发）
  → HistoryBrowser.begin_complete(Latest)
     无 complete_cache → context:true
  → NativeHistoryReader.page → transferPage(root)
  → snapshot → 注入 source → AgentBridge.getSessionHistorySnapshot
  → withListedSessionOpen → openCurrentSessionSource
     stat → stamp 比较 → 必要时 SessionManager.open
  → captureHistorySnapshot
     getEntries → [header, ...entries]
     captureSessionBranch → getBranch
     buildContextEntries → SDK 内部再次 getEntries + buildSessionPath
  → projectRange(context) → 尾窗按实际编码字节装页 → Context
  → 同快照 index（无独立 source 重读）
  → continuation → fingerprints → projectRange(full) → Full/Done
```

位置：`backend_chat.rs:650–664,1039`、`backend_chat/catalog_navigation.rs:187–218`、`history_browser/complete.rs:164–189`、`history-reader.ts:347–434,735–752`、`agent-bridge.ts:5674–5696`、`agent-bridge/session-source.ts:32–72,132–155`。

### 2. 明确点选恢复运行

```text
open_session_row → arm_row_open → owner_pump.advance_row_open
  → can_resume（selected/trust/policy + state_ticket 空 + 真实 runtime RPC 槽）
  → resume → ConversationResume
  → conversation.resume → trusted + withExternalMutation
  → bridge.withSessionOperation → prepareNativeConversation(resume:true)
  → selectListedSession → resolveListedSessionSource → openCurrentSessionSource（再次 stat）
  → ensureActiveBackend → 实际 SDK 恢复
  → getNativeConversationState → 身份采用 + readNativeModeFact
```

源码名为 `resume()`，当前 Rust 树未找到 `requestResume/request_resume`，旧索引名称应映射到此链。`history` 的私有 source seam 用于显示快照；Resume 使用实际 backend/client/STATE 及权限事实。

## 最少可复用／删除点

### P1：首个 Context 前的全树成员复制与双分支遍历

**当前仍执行。** `captureHistorySnapshot` 同步取得完整 `entries`、完整 `branch`、`contextEntries` 才返回。实际 SDK 的 `getEntries()` 为 `fileEntries.filter`；`buildContextEntries()` 又调用一次 `getEntries()`，随后 `buildSessionPath` 沿 leaf 构建分支并扫描 compaction。Bridge 已经调用 `getBranch()` 构建同一条分支。

冷 manager／新 snapshot 的静态计数：Bridge 一次 `getEntries`，SDK context 内一次 `getEntries`，一次 `getBranch`，一次 context ancestry 构造；此外 `[header,...]` 再复制一次全体成员。它们位于首显关键路径，yield 型 Node projection 尚未开始。`42742fa5` 已有该组合，`6851d0f7` 及当前文件保持。

**最小方向：** 让 SDK 提供一次捕获同时返回 entries/branch/context，或复用 SDK 已捕获的成员／路径构建 context。优先原 SDK 接缝；应用层重写 compaction/context-edit 算法会增加维护。若仅延后完整 entries，要维持同一原 manager/leaf 的冻结成员，避免 Full 混进后续 append。SDK 冷打开自身 JSON 解析属于加载成本，另需与本层重复工作分账。

**可失败 case：** context 调用间真实 append／branch 切换、旧格式迁移、context-edit 替换条目、compaction firstKept。验收至少核同一个叶子、Context 到 Full 的成员一致性；保用户模型、工具与 plan/deny/ceiling 的原语义。

### P1：首次 Full 前为未来基线无条件散列所有原文

**当前仍执行。** Context 返回后，第一条 continuation 在 `history-reader.ts:420` 无条件进入 `fingerprints()`，先 derive 整分支工具／时间依赖，再由 `scanHistoryFingerprints` 对每条 raw entry 及真实依赖 `JSON.stringify + SHA256`。首次打开 `state.baseRevision=null/prefix=0`，这些指纹此时仅准备将来的可复用基线；当前包仍从 0 传输。巨型工具结果也进入原文散列。随后可见行还要独立投影与编码。

**最小方向：** 没有可用 base 时，首个 Full 优先投影；指纹延后至当前传输尾部，或随实际装页增量收集，完成后再开放 base。保持最终 write callback 成功才可复用的规则。已有 base 的 refresh 仍需原指纹和轮次回退；直接删掉有 base 的依赖核对会遗漏工具关联／轮末时间变化。

**可失败 case：** 仅一条工具输出极大；Context 很快但第一批 Full 长时间停顿；传输中换选／丢失最终回包。延后实现须允许未建 base 的完整显示，后续 refresh 可完整传输，无自动重发。

**已排除误报：** 指纹并非每页重算。`snapshot.fingerprints[text/media]` 与 `state.fingerprints` 都缓存；`scanHistoryPrefix` 对相同数组直接返回长度。Context 根仅用于无完整缓存的 Latest；已有 complete cache 的 refresh 通常走有 base 路径，保留 prefix。

### P2：显示用 stamp 与 Resume 重读共享，出现顺序重复 stat／parse

`openCurrentSessionSource` 的 pending stat 只合并同时等待者，最后 waiter 消费后删除。一次历史根和稍后 Resume `selectListedSession` 会各执行一次 stat；同 stamp 时复用 manager，无重复 JSON parse。continuation 和带 snapshotId 的 index 均复用冻结 snapshot，省去 stat。

可重复 parse 的准确条件：

1. `openCachedSessionManager` 首次创建 manager 后删除 signature；后续 current-source 会 stat，并因无 signature 再 SDK open。
2. current-source 保存的是 **SDK open 前** stamp；SDK 迁移／repair 改盘后，下一次独立读取再次 SDK open。
3. 外部 append 或真实 mutation 退休 manager／signature 后，重新读取会 parse；这属于新来源处理，需与上述冗余区分。

**最小方向：** 同次明确打开复用已捕获 source 的 Promise／结果，避免历史与 Resume 对同一静态文件重复获取 CacheHint；普通 cached-open 与 current-source 的缓存登记可统一。Stamp 仅作为 manager 显示缓存命中提示，执行授权继续核真实 backend/client、会话身份、信任与工具策略。外部更新后的显式 refresh 必须仍可重读。为消除一次 stat 再增加多轮 FD/header/hash 校验会增加成本。

**可失败 case：** 同 tick 两请求（当前已合并）；顺序两请求（两个 stat、相同 stamp 仅一次 parse）；v1 迁移写盘（下一读 stamp 变化）；本机 rename／append（缓存应刷新）。未实跑计数，以上直接来自分支判断。

### P2：单槽历史派生缓存令 A→B→A 重算

`AgentBridge.historyMembership` 与 `branchMembership` 各仅保一个路径；`NativeHistoryReader.cachedSdkSnapshot` 也仅保一个选择 key。换选会释放 reader keeper/completion。manager Map 即使仍有 A，返回 A 时也会重新 capture 全体成员、context；Node 派生 ancestry/tools/landmarks/fingerprints 同样重建。`historyKey` 含 selectionRevision，因此单纯保留旧 key 仍无法命中。

**最小方向：** 先核 Rust 已有 complete cache 是否真正需要新根；需要刷新时复用同 manager/signature/count/leaf 对应的派生快照，选择 ticket／publication 单独创建。此项会延长原始历史保留寿命，应先以计数证明 A→B→A 确有重算，再决定复用范围，避免新造额外缓存层。

**可失败 case：** A/B 交替且文件未改，派生计数应减少；A 后台 append、A 同路径换 manager、晚到旧 ticket 均须继续失效。

### P2：Resume 先等普通 State 显示读

`commit_catalog_open`／本地选中会先 `refresh_state()`；`can_resume()` 仍要求 `state_ticket.is_none()`。因此明确点击的恢复先等一个 State，再由 Resume 获取一次权威 State。前一个 State 很可能只得 runtime absent。该条件是普通显示读与恢复动作的串行前置，区别于实际 mutation/RPC 槽。

**最小方向：** 明确 Resume 意图下省去恢复前 State，或让其仅作显示并退休其运行／mode 采用，保原请求实际收口。当前已有“Resume info 复用 State 采用”及旧 mode-read 退休路径，可沿原实现复用。

**可失败 case：** State 响应慢但源正常；State 已结算失败（当前释放 ticket 后可继续）；Resume 已采用新 backend 后旧 State 返回 absent（应拒绝覆盖）。真实 Resume／Send／SDK replacement 未结算的 owner 和 mutation 槽保持。

## 附加前置与普通失败：当前边界

- `read_missing_gates` 的 trust/policy 是发送／恢复准入，`Admission.ready()` 仍要求两者；Node `trusted()`、Bridge trust、原 deny/plan/ceiling 保留。显示历史链没有等待 trust/policy 的条件，首显慢与恢复后可发送慢应分开计时。
- `fail_runtime_prerequisite` 遇普通 TrustGet/PolicyGet 失败清本次 `explicit_open`；后续明确点选可重读缺失项。这里有一次失败后需要新意图的 UX 行为，未发现额外永久隔离表。
- `can_resume` 无 history loaded/full 条件，无 draft journal loaded/saved 条件；`owner_pump` 还要求 `history_input_allowed && window.is_window_active()` 才推进显式打开。弹层／输入暂停／失焦会延后派发，原意图保持。可将“动作已接纳后的推进”与输入命中资格分开，但需保当前选择和原 IME 所属。
- 草稿首读位于独立链，`chat_projection` 的 draft readiness 影响 Send／媒体采用；没有在上述 `can_resume` 中发现草稿保存前置。真实交接冻结和 IME 继续归原编辑 Entity。本报告未把 journal 慢误写为 Full 必等。
- 初始目录自动选中沿当前合同仅用于显示，`arm_row_open` 只由明确点击设置；因此初始 cold history 与 SDK Resume 的起点不同。目录刷新整体成本交由本轮其他报告。
- Bridge `assertHistoryAvailable` 当前仅关窗／停止；`assertSessionLoadAllowed` 当前仅实际工作树删除与会话移除。多次调用主要是同步 owner/删除归属判断，未见新增 I/O；无需为精简调用而移除真实在途约束。
- `readNativeModeFact` 当前来自所属第四 pipe 窄事实，匹配 session/cwd/client；未知保未知。恢复完成后仍缺 mode 的情况需看窄事实发布链，本轮未建议用显示 historySource 猜模式或重加整树 RPC。

## 建议先后顺序

1. 删除明确 Resume 前那次可省 State；同时计数区分 display-first 与 ready-to-send。
2. 首次 Full 的无 base 指纹移出首批正文前置。
3. 合并 SDK snapshot 的重复成员／branch 构造；确认 SDK 接缝可复用再实现。
4. 以合成 manager 统计顺序 root/Resume 与 A→B→A 的 stat/open/capture 次数，再统一缓存登记。无需重读 244 MiB 真实资料。

以上均为待实现建议。`42742fa5` 到 `6851d0f7` 已移除的 quarantine／mode 整树／旧 Full 小门保持历史范围；当前 Discovery/catalog/token sibling 改动未回滚、未修改。
