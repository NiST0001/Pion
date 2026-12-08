# 摘要移除与跳转条轻索引先行

用户指出整段「上下文摘要」展示多余，并批准恢复「轻量索引先行，完整正文继续后台加载」。本轮保此前模型简化、编辑／IME、光学及工作区改动。

## 旧版与当前链路

旧 Electron 源码对照：`main@2c4e063db548c7868587cecee28667823642adcc`，另核锁定 Pi 1.4 的 `55857cb0df67295151560bed70db53f6b3b91b20`。

- 主进程冷态通过 SDK 解析整份 JSONL，文件可含旁支与元数据，已读 manager 可复用。
- React 首屏取当前分支尾页，通常 8–24 个 entry；`getHistoryIndex` 独立返回整分支用户地标与短片段。跳转条先取得全分支索引，点击目标可另取该页。已加载 timeline 再做挂载及渐显。
- 旧入口：`src/main/agent/agent-bridge.ts::getEntriesPage/getHistoryIndex`、`src/renderer/src/hooks/agent/useAgentHistory.ts`、`useConversationNavigation.ts`、`features/session/HistoryNavigator.tsx`。文件解析、界面正文传输和渲染是三层工作。
- `534bd0b` 的 GPUI 改为 Context 首显和后台完整分支，但索引当时等完整正文提交。这是该轮额外等待；已有 Context 用户行仍未取得整分支跳转条。旧版实际耗时、本轮点击到呈现耗时均未实测。

## 当前行为

1. **无摘要气泡。** `compaction`／`branch_summary` 的显示投影仅保真实类型、ID、parent 和时钟，SDK 原始摘要及模型上下文保持。Rust 留空的内部轮次边界，聊天布局直接省去该行，标题、正文和占位均退出。用户／助手自己发送同文仍按原消息显示。Pi 1.4 TUI 默认只显示折叠标记，展开才显示摘要正文；本轮 GPUI 按用户要求连专属标记也省去。
2. **同源索引先行。** 原 SDK manager 同步冻结 Context 和完整 branch。Context 首包独立发布后，原后台 executor／guardian 复用 `session.history.index {snapshotId, sourceRevision, cursor}` 分页读取该冻结 branch 的完整用户地标。只扫真实用户 ID、物理位置、SDK 消息时钟和 160 UTF‑16 单元内的片段；省去再次 SDK 打开／capture、正文指纹、图片和工具派生。
3. **正文继续后台完整传输。** 索引全部核验后原子发布，随后沿原 byte-aware full transfer 续块。窗口接收 Context、一次完整早期索引和最终 Done；已有完整缓存时保原显示。早期索引失败只结束本次索引读取，正文继续，无自动重试。单帧、排队和显示预算保持，完整索引无额外总项数门。
4. **显示与动作分开。** 至少两个真实 SDK 用户地标即可显示短条，屏外和待排版行也计入。目标已在预览时本地定位；其余只留最后一次明确跳转，等完整正文后再核原 ticket／手势并本地定位，无跳转翻页 RPC。同源升级保有效的未落位 Jump，真换源、换选、输入手势及宿主退休沿原路径清除。完整缓存、未读、图片及阅读保存仍只认完整根与实际绘制回执。
5. **保留轨道。** 同会话的失焦／F12 暂停只退休输入和光效；索引源失效时，可从浏览器保留的完整／早期根恢复 `SourcePending` 外观，动作与轨道滚轮继续退休。完整索引的显示根独立于图片票据；同根数据升级也会发布新索引。新来源在冻结正文传输期间到达时，旧正文可完成显示，旧索引保留只读外观，待所属来源刷新再取得动作资格。
6. **实测空白可刷新。** 无 Top SDK 锚点时，沿原一次性 Latest 回退，区分稳定空白几何与待测／旧滚动样本。阅读保存及定位仍用各自严格回执。
7. **实际归属与写出。** 冻结历史和模型复用选择实例守卫；Stop 的发送准备代际变化保同源读，A→B→A、effect 新选择和关闭仍拒迟到。早期索引独立持发布凭证，队列及真正写出前复核；旧索引只按原 ID 返回失败，正文基线保持。通过预算的索引投影／JSON 复用于 pipe，实际 request ID 由原连接填入；同快照复用预算失败已证明的块大小，省去续页重复大包试装，短尾页保持原块提示。已发 G1 请求仍等原回包，取消只停止新页，关闭沿原 guardian／Node owner。

## 验证

集中目录：`/tmp/pion-history-rail.4jf4yP9Y/`。最终 Node 类型检查通过，12 文件 390 项回归通过。最终 Rust 库 307 项、应用 611 项通过，普通运行另保 17 个 ignored；显式选择 4 项历史 stdio、1 项 guardian 及原模型 3 项 stdio，共 8 项均匹配并通过。Release／Node 与 Debug 构建通过；最终源码／二进制及已知 owner 退出证据见 `delivery.json`。

初轮 fixture 把五个物理条目当成五个用户地标，修正为真实三条用户；另更新来源失效时的旧索引可点击票据断言。guardian 初次误给已存在的 fixture 目录，在启动子进程前失败；改用新未建路径后同源代码通过。失败日志保原目录，最终成功收据分别见 `node-final/`、`final/` 及 `build/`；`verified/` 和 `extra-node.log` 保前一源码阶段范围。

范围限离线源码、单元／headless 与合成 stdio，未读取真实会话、启动实际 SDK 工厂、认证或 provider，未操作业务 GUI。原始现场触发、实窗 IME／激活点击、FPS 和完整反射路径继续独立待验。metadata-only State 的额外整表发布开销归原性能后续项，当前记录未以工作量或回归结果推断 FPS。旧上下文首显及性能收据保各自快照。
