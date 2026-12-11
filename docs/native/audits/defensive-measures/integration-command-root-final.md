# Workspace command root final integration

## 实际接齐

本次只在以下工作区源码上精确追加，保留工作树已有修改：

- `native/gpui/src/backend_workspace.rs`：`command_intents: BTreeMap<u64, CommandIntent>` 保存各根 ticket 的真实 selection、draft、原 Window/Entity 与 Composer/Settings scope；`command_draft: Option<u64>` 仅选择当前显示。旧完成使用自己的捕获；旧 rename/name 的清稿仍走原 `clear_backend_command` 精确 receipt 核验，Settings-origin 始终走无编辑器清理路径。旧结果保自身 rename 列表刷新，当前 notice、阅读弹层、导航及新稿各守当前显示。
- `backend_workspace/slash_business.rs`：submit 采用 `Pending(rootTicket)` 登记 map；逐根 `owner_event_for(rootTicket, event, current, idle, cx)`，以 `ticket_pending(rootTicket)` 真收口后取回自己的 intent；Copy 后续 wire ticket 改变仍保根。失去显示只 `retire_display_for(ticket)`，map 留到实际完成；关闭／拒绝也逐根观察。读、Copy 和别 target 的命令沿实际 submit，各自保存回调，后续点击沿原输入资格。
- `backend_workspace/settings_commands.rs`：Settings origin 通过刚返回的根 ticket 修改自己的 map 项，后续点击保留旧 source 的 callback。
- `backend_workspace/queue_interaction.rs`：删除队列发送和编辑稿入口的全局 `commands.pending()` 条件，原 Queue owner、媒体／引用和编辑稿路径保持。
- `backend_workspace/owner_pump.rs`：逐个采用完成 intent；poll 的 keep 汇总原 owner pending 与真实 command flights；仅 owner 实际 close observed 后 `owner_joined` 并清理 map。窗口关闭退休所有命令显示，原 owner 继续收实际 RPC／ACK，显示退休无伪造完成。
- `backend_workspace/command_roots_tests.rs`：新增纯测试覆盖旧 Settings callback／新 Composer 草稿及媒体隔离、显示退休后各根独立完成、真实消费接线与队列独立。

已阅读 `integration-rust-consumers-final.md` 的全部接口说明。`BackendCommands`、shared wire/source 未修改；同 target rename/export/compact 继续由原 `BackendCommands::submit` → `writer_pending(selection)` 保真实 writer 冲突。`workbench_host.rs` 的真实 flight 集合／按 ticket 回包／owner close 清理已核对，沿现有实现，无额外 handoff。Copy 保原 prepare → send → 原 apply → ACK；本次无 OS 写入、自动重试或新 clipboard owner。

## 实际验证

使用现有离线缓存与 Cargo 1.98.1：

- `cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --bin pion-native-dev command_roots -- --test-threads=1`：最终源码 3 个纯测试通过。日志 `/tmp/integration-command-root-final-tests.log`。
- 同一命令 filter `consumers_final`：原 BackendCommands 多 source flight／writer ownership 的 1 个纯测试通过。日志 `/tmp/integration-command-root-final-owner-tests.log`。
- `git diff --check` 限本次源码与报告：通过。

两次 filter 共核 4 个不同纯测试；command_roots 在末次修改后重跑。Cargo 使用 `CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home`、`CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target`。

未执行 GUI、系统剪贴板、SDK、网络、真实 profile、单独 build 或完整仓库验证。上述收据为源码和纯测试范围。
