# Rust 编辑器／草稿交接复查

父域接续：下述同 cwd pending 路由候选已完成跨 BackendChat／Drafts 的先失败后通过回归，首次跳转改用普通稳定路由并复用 undiscovered 生命周期。原 route／key 校验保留；当前收据见[集中记录](../../history/gpui-session-load-lock-recovery.md)。

## 已复现并修复：staged bind 的派发前拒绝保留冻结

可达链：copy/fork destination 经 `stage_destination` 捕获原编辑器 → 原 `effect.ack` 成功 → 正常 draft lane 提交 `DraftsBind` → owner 返回 `Rejected` 或匹配的 `operation-busy`。旧 `Source::lock(NOT_DISPATCHED)` 特例保留 `staged`，导致 `transaction_pending_for` 为真、`editor_ready/can_send` 为假；后续 draft cycle 还会再次提交同一次 bind。

新增纯状态回归 `staged_bind_predispatch_failure_retires_freeze_without_replay`，先在旧实现实测失败于「settled bind rejection releases its editor」。修改后两类拒绝均释放本次 staged 编辑冻结，保原稿、媒体、key、CAS 与实际 RPC 归属；journal 仅由明确 retry 重新开放，常规 cycle 零自动重放。修改仅在 `backend_drafts.rs`。

旧回归 `staged_destination_fences_occupied_journal_and_cas_race` 仍期待 OCCUPIED/UNKNOWN 永久失去明确 retry；恢复旧生产实现单独运行，原断言同样失败。现按已有 `can_retry` 语义改为明确 retry 可用，原「常规 cycle 零读取／零保存」断言保留。

## 未复现：Restore 的隐藏／IME 残留

新增 `restore_retired_by_hide_or_ime_leaves_the_editor_sendable`：

- Restore 已到达、尚未采用时隐藏，再回原来源，原 one-shot update 已退休，迟到 adopt 无操作。
- 实际 markedText 导致 completed receipt 为 None，普通 Restore 放弃采用、保原输入；`editor_update` 清除，恢复后可编辑／发送。

静态核对 rewind 的 `check_rewind_editor` 同样在 deferred/IME 时清除一次性 update；真实 editor/entity 冲突沿原 CONFLICT 路径。`completed_backend_draft_receipt` 仅读实际 preedit，独立于 `EditorSlot.frozen`；projection 按当前 source 的 staged/discard/queue 事实更新冻结位。本轮未改这些路径。

## route 候选：普通 UUID 刷新保持；另有待父域回归的同 cwd pending 链

普通首发分配后，`BackendChat::accept_list_inner` 按 `drafts` 中精确 target 保留 UUID route；`catalog_route` 又复用已知非 pending row。该常规刷新／再点选链维持同一路由，本轮保持 `BackendDrafts::set_selection` 的 route/key 校验。

发现另一条静态可达链，涉及父任务独占的 BackendChat，留父域验证／修复：

1. `BackendWorkspace::pending_jump_receipt` 收口原请求，`backend_workspace/owner_pump.rs` 的 pending_target 分支 → `chat.select_pending_target`。
2. 当前 cwd 中的 target 尚无 row 时，`select_scoped_target` 构造 `pending:{cwd}\\0{path}\\0{id}`；`register_selection` 对同 cwd 正常提交选择，成功后 `draft_selection_ready` 为真，draft cycle 可登记该 key 的 pending-route source。
3. 随后 Sessions 列表出现同一真实 target，`session_rows` 构造 `session:{path}\\0{id}`；`accept_list_inner` 只为 `drafts` 映射中的 UUID 重映射 route。pending row 在相同 path 已出现时退出，当前选择转到 session route。
4. 同 key 的旧 draft source 已存在，`set_selection` 因 route 不同返回 Err；当前 draft cycle 忽略此 Result，visible 维持 None，发送资格持续缺失。

这是源码链候选，尚无跨 BackendChat＋Drafts 的实际纯状态失败回归。本轮未手造不同 route 来放开 identity 校验。建议父域优先让同 cwd pending 首次采用稳定普通 route，或统一接通实际 editor Entity 的 route 交接；保留 foreign pending 的只读范围。另：已分配 UUID 在健康列表中真实消失后再次出现，旧 drafts route 可能被 retain 清除；该外部移除／重新出现链也应由父域单独核验。

## 验证范围

- Cargo 1.98.1、现有缓存、offline，`--bin pion-native-dev backend_drafts::tests:: -- --skip persisted_rewind_status_recovers_media_through_the_original_journal`：20 个纯状态测试通过；跳过唯一 headless rewind 测试。
- 旧 staged bind 新回归实际失败；修后通过。旧 OCCUPIED/UNKNOWN retry 断言在旧生产实现亦实际失败，修正上述旧预期后通过。
- `git diff --check -- native/gpui/src/backend_drafts.rs` 通过。
- 首次未指定缓存的 offline Cargo 解析因缺 alacritty_terminal index 失败；改用已有 `$HOME/.cache/pion/gpui-migration/rust/{cargo-home,target}` 后完成上述定向测试，无联网／安装。
- 无真实 GUI、OS 输入、SDK、Auth、network、用户 profile 或独立 build。原事故现场根因仍待对应回执，本报告只确认上述纯状态复现。
