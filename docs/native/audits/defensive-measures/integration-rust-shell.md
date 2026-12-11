# Rust shell 第二批联动

已完整阅读 `final-adapters.md`、`final-ui.md`、`final-wire-owner.md`、`final-rust-dataflow.md`，保留进入任务前全部修改；本次仅编辑分配的 Rust 文件和本报告，无任务／共享文档／再委派操作。

## 本批增量

- `business_wire.rs` 的 `BusinessReply::operation_completed()` 共用真实写操作清单；仅原请求 operation 属写入、原响应成功且 payload 明确 `operationCompleted:true` 时成立。读操作及外层失败继续原失败路径；真实 ticket／epoch／scope settlement 保留。
- `settings/{models,capabilities,preferences}.rs` 仅改 receive：成功占位释放原 flight，保真实 snapshot、已选值和 dirty 表单，无 schema／写入失败误报；不触发补发或伪造 SDK 值。后续仍沿已有明确刷新动作。`backend_models.rs` 的 Apply 和 `workbench/verification.rs` 同样采用；slash mode setter 成功占位保原模式／命令稿，不伪造模式确认。
- `business_workbench.rs` 正常分派原响应到上述 pane。Git invalidation 另接原只读 status request，原 pending 结束后只取合并后的一个后继 dirty；后继读取期间的新 hint 可保下一次。scope 的 target／epoch／selection 改变立即退休旧 hint，旧 wire flight 仍收原响应。Git 仅图视图可见时也准入此真实恢复请求。
- Git 恢复省去 `clear_review`／preview retirement／输入重置；普通恢复读取失败保原差异、冲突稿与 notice。相同 source 的 status 或原无 status 可直接采用。**source 已变时，新 status 存 `recovered_status`，保当前审查真实旧 snapshot；已有“刷新”采用新 source，并显示实际旧快照提示。** 该拆分避免用新 status 的写权限套旧 diff／冲突编辑器；无 Git 写入或 SDK 操作。
- `chat_projection.rs` 的 Send 只复用当前 target 的 `chat.can_send` 与当前完整稿资格，退出媒体／命令／模式的广域 busy 门；信任按钮复用当前项目的原资格。媒体按钮仍沿 `media_selection` 的当前 source 与本域真实 intent；其服务已由前批拆退休 flight。
- `slash_modes.rs` 两个入口去普通媒体、参考、草稿事务与已退出的 rewind 全局 hold；保实际当前 selection/backend setter、Window、真实 Input marked text／Entity／原 command receipt。
- `sidebar/project/dialogs.rs` 去归档最近 preedit latch 和整段 motion 禁点；每次动作读原 Input 当前 marked range。保原 focus trap、Window 活性、实际裁剪与原动效。
- `backend_interactions/auth_input.rs` 真正删除 `valid_reply_length` import 与调用；回复沿原 editor／challenge／显式提交 receipt。
- `chat_state.rs` 公开推理摘要去精确三字段／8 KiB 接收门，未知 host source 原样保存为 `ThinkingSummarySource::Provider(String)`；已知 OpenAI/Codex 标记保持。保 assistant role 和真实消息身份关联，未增加摘要提取或模型请求。
- `native_clipboard.rs` 去 64 KiB 文本／ACK门及额外字段拒绝；保完整 UTF-8 字节／hash、owner/document/request/ticket、明确 capture/arm、consumed 单次 ACK。旧 receipt 仍走 not-dispatched，无系统写入。64 KiB 常量只留测试夹具。
- `chat_view.rs` 删除无调用的 `MarkdownUrl::parse` 重复过滤 helper。未改原暖灰、宿主动画、真实 clip／Input Entity 或图形 pass。

## 所属文件与范围外接缝

本批修改：`business_wire.rs`、`business_workbench.rs`、`backend_models.rs`、`backend_workspace/{chat_projection,slash_modes}.rs`、`workbench/git/mod.rs`、`workbench/verification.rs`、`backend_interactions/auth_input.rs`、`sidebar/project/dialogs.rs`、`chat_state.rs`、`native_clipboard.rs`、`chat_view.rs`、`settings/{models,capabilities,preferences}.rs` 的 receive。`backend_workspace/workbench_host.rs` 只审查，无本批修改。

父级可统一删除／联查的范围外残口（本批保持原文件）：

1. `composer_view.rs::freeze_rewind_editor` 已无生产调用；`backend_workspace/rewind_recovery.rs::holds_selection` 恒 false，`workbench_host.rs::rewind_holds_selection` 仍供 Workspace／owner_pump／catalog_navigation 调用。删兼容链须连同这些调用者一起处理，故本批未只删一端。
2. `backend_interactions.rs` 的 `auth_text_over_limit` 字段、初始化和提示节点已无置 true 路径；`auth_input.rs` 只剩原 reset=false。`settings/auth.rs::valid_reply_length` 的恒 true 兼容符号可删除。
3. `backend_workspace.rs::{model_selection,model_action_selection}` 与 `backend_chat.rs::model_runtime_pending` 在本批所有权外；前批报告的外层当前 target/source admission 请由其 owner 联查。`chat_projection` 仍调用其真实结果，未另加全局 pending。
4. `reasoning_summary_view.rs::Summary::new` 仍有局部 MAX_BYTES／MAX_LINES 和字符清洗，且 provider 字段为 `&'static str`。本批已清 `chat_state` 的接收政策；未知 source 原字符串完整存 enum，目前 UI 对未知源显示通用“提供商”。若要求该视图也完整原样展示，父级须把 provider 改拥有型字符串并去该层局部字符/长度政策。
5. `history_projection.rs` 现有公开摘要测试仍预期拒绝 >8 KiB 和 unsupported-alias，须由共享测试 owner 按本轮新接收语义同步。`workbench/git/checks.rs` 的 512 文件／64 KiB／字段软件限制仍在本批文件范围外，交其 owner 清理；`mod.rs` 已去整份256 KiB二次拒绝。

## 回归与实际验证

补齐／同步的纯回归：BusinessReply 写成功占位对读／失败的隔离；BackendModels 成功占位保真实 snapshot／无重发；公开摘要附加字段／长正文／原 source／assistant 身份；Clipboard 大正文／额外字段接纳及既有一次性 owner ACK 测试。

只尝试 Rust/Cargo 1.98.1 原离线缓存的两个定向纯测试命令，无完整 build／GUI／clipboard／SDK／profile／网络：

- `cargo +1.98.1 test --offline ... --lib completion_tests -- --test-threads=1`，日志 `/tmp/integration-rust-shell-lib.log`。编译被并行 wire 改动阻塞：`agent_wire.rs` 测试用不存在的 `AgentMethod::ControlStatus`，以及 `agent_client.rs` 未匹配新 `Incoming::ResponseChunk`。
- `cargo +1.98.1 test --offline ... --bin pion-native-dev completed_writer_without_snapshot -- --test-threads=1`，日志 `/tmp/integration-rust-shell-bin.log`。编译被并行 wire 改动阻塞：`Deserializer::disable_recursion_limit` 的 feature 接线和上述 `ResponseChunk` 分支。

两次均未执行到测试；无通过主张。未越界修其他 owner 正在修改的 wire／Cargo 文件。所属文件 `git diff --check` 已通过；最终集成编译与纯测试由父级集中执行。
