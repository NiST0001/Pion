# 阅读、目录显式刷新与模式下游接线

范围：保留原工作树改动，仅修改本记录、`native/gpui/src/reading_session.rs`、`backend_workspace/catalog_navigation.rs`、`backend_workspace/slash_modes.rs`、`backend_chat/status.rs`，以及 `backend_workspace.rs` 中两枚已无调用的模式 helper。请求中列在 `backend_workspace/` 下的 `reading_session.rs` 实际位于 `native/gpui/src/reading_session.rs`。`owner_pump.rs` 复用原接线，本轮未修改。

## 实际变化

- 侧栏已有「刷新」经 `refresh_project_catalog()` 同时明确刷新草稿目录，并尝试重读当前阅读 scope 的失败 metadata。项目选择器沿用该方法的明确刷新也共享这条路径。
- `DraftCatalog::refresh()` 保留已采用目录与修订，旧页真实 pending 仍按原实现收口后重扫；新目录完整成功才替代。当前 cwd 已变化时建立对应 cwd 的目录实例，旧 wire 继续由原共享 owner drain。
- `ReadingSession::retry_failed_read()` 只处理仍属当前选择／分支的 Failed，真实 pending 保原请求；失败保原读门，成功沿原 Loaded 回执恢复实测保存。明确重读保持当前视口，省去再次恢复旧锚点。已成功读过 metadata 的布局失败可回 Idle。原 tick 与 State 回包均未新增失败自动重试。
- saved session 模式资格省去 `can_send()`、全局 mutation、运行／队列表读取要求；仍核当前 host 选择、真实 backend、已知模式和活动 runtime 状态。
- `slash_mode_ready()` 退出普通 commands、队列／审批空表与无关工作台 preclose 门；模型 pending 与草稿事务按当前选择修订／选择核对。已派发 setter 的显示资格省去运行和全局 mutation 门。模式真实 wire 单槽、捕获 backend／target／选择、setter revision 归属与模式确认流程保持；当前编辑 IME、媒体与引用 owner 沿原路径。
- 仅删除 `backend_workspace.rs` 中失去调用的 `mode_action_selection`、`mode_controls_context_idle`，无整文件整理。deny、plan、工具权限执行及 Node 服务均未修改。

## 实际验证

复用 Cargo 1.98.1 及既有离线缓存，执行 `cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev <filter> -- --nocapture`：

- `reading_session::tests`：6 项通过，新增明确重读遭拒后保 Failed／读门、再次明确操作和 Idle 静默回归。
- `backend_chat::status::tests`：2 项通过，新增其他 source RPC、运行中、队列表缺样本时保模式资格，实际 backend／host 选择缺失时退出。
- `backend_workspace::slash_modes::tests`：5 项通过，覆盖模式参数、计划退出确认、真实 backend 与 setter revision。
- 修改文件的 `git diff --check` 通过。

首次编译发现新增测试的 Selection 导入路径错误，修正后上述测试通过。日志：`/tmp/cleanup-reading-mode-ui-{reading,status,modes}.log`。只编译必要测试目标和增量依赖；未执行完整 build、GUI、SDK、网络或真实 profile 操作。侧栏刷新按钮至原 owner pump 的实际窗口交互仍待验收。

## 保留边界

- 上游 `status_controls.rs` 与媒体真实共享单槽沿原实现；本轮按授权范围接下游，未拆分 BackendMedia、改输入 Entity 或改其资源收尾。
- 阅读坏源仍须实际修复后明确刷新，失败期间保存资格保持关闭。无新按钮、每帧重试或 State 驱动的重发。
