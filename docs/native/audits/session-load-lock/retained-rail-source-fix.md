# Retained rail：来源刷新与本地阅读接续

## 已确认的源码故障

`scroll-rail-runtime.md` 第 7 项可由纯数据稳定复现：已显示 Full／Context 的源失效后，`index_ticket()` 退休，原显示的 retained index 仍在；`HistoryNavigation::rail` 强制发布 `SourcePending + busy`，实际 rail 按钮 disabled，ChatView 同时退休 jump motion。一次普通完整读取失败随后释放 pending，却保持旧索引票据退休，并由 `error` 结束自动刷新尝试，轨道因此长期只显示外观。

这条链条已获先红后绿回归；现场事故是否走到该链仍需父任务的真实 Window 状态。它直接解释一类轨道禁点；物理滚轮还受 Root 可见性、实际 hit、clip、IME、布局与 follow 影响，本修复未宣称解释其全部失活。

## 全部运行时 invalidate_source caller

- `backend_chat/history_live.rs::project_state`：实际 backend 替换，或首次绑定时缺当前 complete read／已采用 complete receipt，调用包装层 `HistoryLive::invalidate_source → disk.invalidate_source`。当前完整读取中的首次同 producer 绑定沿既有特例合并。
- `backend_chat/history_live.rs::project_event`：经过真实 scope／producer 接纳的 `message_end` 或 `entry_appended`；token delta 无此调用。
- `backend_chat.rs::refresh_settled_history`：`turn_history_refresh == Needed` 且实际轮次已收口、历史已加载且无 pending，标记一次源失效，并将 turn refresh 转 Current。
- `HistoryBrowser::invalidate_source` 本身只在 active、未 closed、无 error 时设置 source_refresh、退休 index authority；已加载时退休当前 publication，真实 wire owner 继续收尾。
- 另有等效退休路径：`activate` 重选、`receive_preserving` 接收 sourceInvalidated、`carry_source_refresh` 将较新源失效传到刚完成的旧冻结分支；图片／完整读失败清理也可能退休 index。上述路径均沿原运行时和 owner 保留，本次未删除。

除此之外，全文搜索命中均为定义、包装或测试。

## refresh_history_source 的门及无自动后继

`prefetch_history_index` 在 allowed=false、选择未同步、index_read 仍在、待 placement 或 reading restoration 未结束时跳过源刷新；这些门本身没有额外计时重试。之后 `refresh_history_source` 还要求 loaded 且无 pending、真实 route／gesture／viewport；有 SDK 正文但实际布局尚未测得时等原测量。已测得且无锚点则 Latest；有锚点则按真实 SDK ID 发 Refresh 并保存原阅读偏移。

普通失败的实际去向：

1. 发出前检查拒绝：无新 wire；display hint 在读调用前已消费，若仅有 display hint 则无同次后继。若 source_refresh 尚未被 begin 消费，仍由原后续 pump 条件决定。
2. begin 已成功而 dispatch 明确未准入：`take_admission_failure` 释放本次本地 pending／transfer，`finish_failed` 写 error；source_refresh 已消费，无自动重发。
3. wire 普通错误、完整投影错误、锚点／分支验证错误：原 response／worker 收口，保已显示正文，error 结束本次尝试；`needs_source_refresh()` 又要求无 error，故不自轮询。
4. 有真实 pending／transfer 时继续持原 owner。被后来的源失效退休的旧响应仅收自身尾部；较新的 source_refresh 可在原条件满足后安排一次刷新。
5. reading restore 等待旧锚点而 Full 失败时，自动 prefetch 仍可被 restoration 挡住；明确本地 jump 会沿现有 cancel_restore 退出旧恢复意图。

无自动后继符合零自动重发要求；故障来自将同一失败进一步传播为旧已显示正文的本地导航禁用。

## 修复

- `history_browser.rs` 增加 `navigation_index_ticket/index`，只供本地阅读取当前或 retained 的实际已接受 root。原 `index_ticket/index`、完整来源与 reading save 的权限保持原样；无伪造 ticket、无重新授权读取。
- `backend_workspace/history.rs` 的 rail、活动位置采样、jump admission 和 CompleteJump placement 一致使用这条本地显示权限。来源刷新 pending／普通失败后，原 Full 仍可按真实 SDK 用户 ID 本地定位；retained Context 中已有的用户也可定位。
- 原 selection、route、实际 reading gesture／scope、按钮命中与 IME 路径保持。CompleteJump 继续核原 root，并按 full 的 physical position 或 Context 的真实用户锚点定位。
- 缺正文目标的明确点击仅保存最后一个已验证 SDK 意图，不自行启动请求。失败后仍保留；下一次真正采用的 Full 在同 selection／gesture 下核其真实用户索引，再以该次实际已采用 root 交给 placement。新手势、换 scope／selection、Full 已移除目标或证明其为 assistant 时退休。
- 原 RPC／source transfer 的 pending、guard、owner、业务请求和 Node 实现均未改。

## 验证（既有离线缓存）

环境沿 `native/gpui/dev-runtime.local.json` 的 CARGO_HOME／CARGO_TARGET_DIR；未安装依赖。

先改预期再运行 `--bin pion-native-dev backend_workspace::history::history_tests`：4 项失败，均落在 retained SourcePending／本地 CompleteJump 被退休；日志 `/tmp/retained-rail-red.log`。

修复后最终运行：

- `--bin pion-native-dev backend_workspace::history::history_tests`：10 项通过，覆盖 retained Context／Full、冷 UI、重选、原 pending 保持、普通失败无新读、真实 root／SDK 用户检查，以及 deferred 意图在失败／新 Full／手势变化下的接续；`/tmp/retained-rail-green-final.log`。
- `--lib history_browser::complete_tests`：17 项通过，含完整提交、早期索引、来源退休和 scope；`/tmp/retained-rail-browser.log`。
- `--bin pion-native-dev backend_workspace::history::display_history_recovery_tests`：1 项通过；`/tmp/retained-rail-recovery.log`。
- `--bin pion-native-dev settled_state_read_failure_keeps_confirmed_mode_and_input`：1 项通过；`/tmp/retained-rail-state.log`。
- `--lib source_refresh_failure`：1 项通过；`/tmp/retained-rail-source.log`。
- 所属三份源码 `git diff --check` 通过。

State 普通读错误保同 producer 的已确认 mode／active；该既有回归通过。真实 inactive、producer 替换及原 allowed 门仍按原路径处理，SDK 增量 reader 的修复独立于本地 retained rail 修复。

未读用户资料、操作 GUI、联网、Auth、安装或提交。未改 `complete.rs`、ChatView、Composer fixture、owner_pump 或 Node。

## 交父任务

真实 Window 复验需确认 source/current/retained ticket、rail busy、实际 hit、gesture／IME 与最终 placement；尚无本域真实点击收据。公共 `docs/feature-contracts.md` 当前“真实源失效仅保只读外观”及 AGENTS 对应描述应由父任务统一同步为本地已显示分支可读、读／保存权限仍核原 source；本子任务遵守独占范围，未共改这些文档。
