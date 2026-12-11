# Rust 局部重读与 UI 门清理接续

范围：本轮仅修改下列七个 Rust 文件及本记录。原有工作树改动保留；Root、Node、AGENTS、权限实现均未修改。A–F 仍按逐项范围推进。

## 实际修改

- `native/gpui/src/backend_reading.rs`（A18）：`request_get` 接纳同 scope 的明确失败重读；Ready 和真实 pending 仍各守原门。重读失败保 Failed，capture/flush 保持关闭；只有成功读取才恢复保存资格。未增加逐帧重试。
- `native/gpui/src/draft_catalog.rs`（A19）：新增明确 `refresh()`，重新建立 Snapshot；已有目录修订保留到完整替代目录成功。刷新发生于旧页 pending 时保原 ticket，旧页真实回包后才开启新扫描；连续刷新合并为一次。单页失败终止当前扫描，tick 保静默。Fault/retire 退休后继意图，原 pending 仍等原回执。
- `native/gpui/src/backend_auth.rs`（A33）：普通 Read 失败保既有 operation/challenge；已结束状态允许再次选提供商，UNKNOWN 提示与新选择资格分离。真实 mutation RPC 未返回时仍占原槽，actualPending 与 challenge 身份保持。
- `native/gpui/src/backend_workspace/status_controls.rs`（B05，局部）：状态栏资格改用当前 selection 的草稿事务门，去除上层普通命令、全局工作台 flight 和面板审批门；模式入口省去上层队列空表要求。保模型真实 pending、当前队列编辑、媒体、rewind 与原 chat 模式资格。
- `native/gpui/src/backend_workspace/composer_media.rs`（B06，局部）：媒体资格按当前 selection 查草稿事务；粘贴、选文件和引用入口省去普通 commands、slash mode 与全局 chat mutation 门。引用准备的占用限定当前 selection。原媒体 RPC 槽、真实媒体写入和编辑回执/IME 保持。
- `native/gpui/src/backend_workspace/session_menu.rs`（B09，局部）：菜单后续写入省去无关 workbench flight 门；已知精确行省去 catalog_source_ready 门；取得实际 selection 后目录 generation 刷新保留后续，写入仍核原 selection/row。当前草稿删除省去普通命令门。
- `native/gpui/src/sidebar/session_menu.rs`（B09）：浏览菜单与写动作准入分离；浏览省去 session_marks_blocked、Root 的外部 blocked 和聊天指针业务门。编辑器占用时保焦点；菜单来源核真实 epoch/workspace/route/target，注册状态刷新与其他选择变化各自交回动作 owner。写动作保原点击门及后端精确目标校验；菜单 UI/亮度动效未改。

## 实际验证

使用既有离线缓存：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home
RUSTUP_HOME=$HOME/.rustup
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target
RUSTUP_AUTO_INSTALL=0
cargo test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev <filter> -- --nocapture
```

已运行的纯单测过滤：

- `backend_reading::tests`：6 项通过；覆盖同 scope 明确重读、持续失败保护坏源、成功恢复 capture、旧 ticket 与 pending。
- `backend_auth::tests`：10 项通过；新增普通失败保 challenge、已结束失败可重新选、真实 mutation 占槽回归。
- `draft_catalog::tests`：3 项通过；新增失败保旧目录、明确刷新、旧页 pending 后重启与完整目录采用回归。
- `sidebar::session_menu::tests`：4 项通过；新增注册刷新保真实行、换实例/换 epoch 退休回归。
- 七文件 `git diff --check` 通过。

日志：`/tmp/cleanup-rust-retry-{reading,auth,catalog,menu}.log`。Cargo 编译测试目标及必要增量依赖；未运行完整构建、GUI、SDK、网络、真实认证或真实 profile。媒体/状态栏业务接线仅静态审阅，未作运行验收。

## 残余与接线边界

1. A18：`reading_session.rs` 的 `Stage::Failed` 仍无同 scope 的显式重读 UI 调用；本轮恢复的是 BackendReading API。调用者与 UI 文件在授权范围外，尚待接线。
2. A19：`DraftCatalog::refresh()` 已有回归，`owner_pump.rs` / `catalog_navigation.rs` 的手动刷新入口尚未调用它。跨 cwd 已沿原 owner pump 创建新实例。当前同 cwd 明确 refresh 的完整 UI 路径仍待接线。
3. B05：`backend_chat/status.rs::status_can_mode`、`BackendChat::can_send/runtime_rpc_in_flight` 仍有原全局 pending 门；`slash_modes.rs::slash_mode_ready` 仍核普通 command、草稿事务、队列/审批等门，saved session 实际模式提交仍会经过它们。上述文件未修改。
4. B06：原 `BackendMedia` 真实单槽与 `removed` 所有权仍共享；其他 source 的媒体请求/待释放媒体在部分入口仍保占用。进一步按来源拆分需要联查 `backend_media.rs` 与 owner pump，当前保原实际请求。
5. B09：纯打开会话仍交 `request_session_chat` 和原 catalog/editor 导航 owner；写动作保真实行/选择及其原下游门，未替换 Root 导航准入。
6. `backend_workspace.rs` 原 `mode_action_selection` / `mode_controls_context_idle` 失去调用，产生 dead_code warning；文件在本轮授权范围外，保留待清理。

deny / ask / trust / 工具 ceiling / 权限 pipe 保持原样。真实未 settle 请求均保原 owner 与 ticket；本记录未将残余项记为完成。
