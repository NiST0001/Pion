# Rust consumers final integration

## 本次源码

独占修改以下九个模块及文件内纯测试，保留已有并行改动：

- `native/gpui/src/live_projection.rs`：移除已删除的 `TOOL_LIMIT` 导入、工具截取／累计额度、2048 事件／正文块／行数门、256 KiB 正文累计门及重复 wire 重编码准入。按实际事件、工具数组和正文投影；冲突、真实 entry/input 关联、来源修订和迟到拒绝保持。
- `native/gpui/src/backend_workspace/chat_projection.rs`：工具详情沿实际 summary，移除 `TOOL_DETAIL_BYTES` 消费点。
- `native/gpui/src/tool_activity.rs`：清除失效详情额度文档链接。
- `native/gpui/src/draft_persistence.rs`：移除附件／引用 ids32、4096 UTF-16 路径额度及正文 NUL 拒门。正文保持原字符串；OS 路径仍验 NUL，UUID v4、真实目标／CAS、唯一 IDs 和 JS safe integer 保持。
- `native/gpui/src/conversation_state.rs`：目标路径和会话 ID 按实际类型／成对身份处理，移除路径4096／ID512；OS 路径仍验 NUL，普通正文独立于路径格式。
- `native/gpui/src/history_user_images.rs`：移除顶层／item 精确属性数量及 maxPartIndex/maxImages 软件额度接口。按 object、version=1、items 数组、omitted safe integer 和实际有序唯一 partIndex 处理；空数组有效，额外属性忽略，host tool 五属性 descriptor 有效。缩略图仍由原 PNG codec 实际解码，坏预览保留其原 slot。
- `native/gpui/src/backend_workspace/organizer_projection.rs`：改用完整 `fs::read`，移除2 MiB、NOFOLLOW／NONBLOCK、metadata 文件类型／大小证明链。JSON／Store 图结构、同 cwd 关联和 safe integer 保持；坏 JSON 仅读失败，原文件保留，读取无写盘。
- `native/gpui/src/backend_commands.rs`：全局显示 single-flight 改为按根 ticket 保存多 flight；移除命令参数、详情／名称、changelog 长度门。同 source 的实际 rename/export/compact writer 继续互斥；读、Copy 和其他 source 动作独立。显示退休保实际 writer，匹配回包结束所属 flight。Copy 保原明确用户意图、prepare→send→实际 apply→ACK、原一次性 clipboard owner；零自动 OS 写／重试。
- `native/gpui/src/backend_interactions.rs`：清除 ID512／路径4096 小门，OS 路径 NUL 和实际字符串身份保持；删除无 caller 的 `resolution_pending`。

用户 UI、IME、玻璃、历史锚点及真实关联／CAS 路径保持；无新增配置护栏或安全分支。`agent_wire`、`agent_client`、`backend_chat`、Workspace 源文件均未修改。

## 父集成的明确接口

1. `history_projection.rs:360` 调用更新为 `budget.project_slots(descriptor)?`，删除原两个 SAFE_INTEGER 实参。
2. `BackendCommands::submit` 仍返回根 `CommandSubmission::Pending(ticket)`。父层 CommandIntent／settings callback 按此根 ticket 关联，避免单槽覆盖。
3. 新增：
   - `ticket_pending(&self, ticket: u64) -> bool`：根 ticket 的真实在途；Copy 后续 wire ticket 改变时仍保根 ticket。
   - `writer_pending(&self, selection: &Selection) -> bool`：同实际 target 的 rename/export/compact writer；显示退休仍返回真实 pending。
   - `owner_event_for(&mut self, ticket: u64, event: &OwnerEvent, current: Option<&Selection>, idle_saved_session: bool, cx: &mut gpui::App) -> Option<CommandOutcome>`：逐根 ticket 采用回包，各 intent 各供当前显示资格。
   - `retire_display_for(&mut self, ticket: u64)`：仅退休所属 intent 的显示／clipboard 意图，原 RPC 仍归原 owner。
4. `pending()` 保全 owner 的 drain 汇总；其他 source 动作的显示准入改查自身实际 writer／intent。`owner_event` 和 `retire_display` 仍供整体 owner／窗口退休及原消费者使用。

## 实际检查与验证

- 为长路径、正文 NUL、40个唯一 draft ID、CAS safe integer、2100事件／工具调用、3000正文块、host tool五属性 descriptor、附加属性／空数组、升序唯一 partIndex 和多 source 命令 flight 添加纯回归；原 Copy测试补根 ticket与wire ticket分离断言；organizer回归改验完整大文件／符号链接普通读及坏JSON原源。
- `git diff --check -- <上述九文件>` 已执行，通过。
- 实际尝试一次既有缓存、Cargo 1.98.1 离线定向纯测试：
  `CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --lib consumers_final -- --test-threads=1`
  日志：`/tmp/integration-rust-consumers-final-lib.log`。编译在上述父集成的 `history_projection.rs:360` 旧三参数调用处报 E0061；测试尚未执行，无通过主张。
- 尝试使用既有 toolchain rustfmt 仅解析 commands 源码；1.98.1 未装 rustfmt，未执行，未安装组件。
- 未完整 build、GUI、SDK、network、真实 profile 或 OS 剪贴板操作。
