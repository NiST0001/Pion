# Rust 值域与原生边界接续

本批只改获分配的 Rust 接受端及纯测试；保留进入前所有改动，未改 response-chunk／Source／Cargo／Root／Composer／agent_client。已读 integration-shared.md、integration-rust-shell.md 与 feature-contracts 对应章节。

## 已落地

- settings/models.rs：并发、轮次、结果字符数沿正安全整数；timeoutMinutes 对齐真实 Node signed-32-bit timer，最大 floor(0x7fffffff/60000)=35791。原明确配置、SDK 档位与 provider/id tuple 保留。
- settings/capabilities.rs：Question 输入及接收同取真实 timer 分钟上限，301–35791 可用，null 保持；无额外300分钟门。
- agent_wire.rs：仅业务 payload 分支补齐真实 Node 已支持的 preferences 域，保 interactive／intent／target／原模型工具权限语义；未改 responseChunks。
- terminal/state.rs：去16 KiB输出与粘贴门、16会话旧常量、ID/path/cursor小额长度门；布局去240/100产品上限，保VT所需最小列2/行1与真实序列/游标归属。纯测试覆盖完整32 KiB粘贴、>16 KiB输出及>500几何。
- backend_interactions.rs 删除 auth_text_over_limit 字段、初始化与死UI节点；settings/auth.rs 删除恒true兼容符号 valid_reply_length。
- models/provider_form.rs、settings/preferences.rs 与 MCP 接受端已沿前批去小额门，本批静态核对，无重复改动。reference_preview.rs 实际等价位于 backend_media.rs::decode_text_preview，已沿前批完整接纳正文；本批未改其Source。

## 范围外必须由父级接齐的真实引用

1. backend_interactions/auth_input.rs::retire_auth_input 内仍有 self.auth_text_over_limit=false（当前约68行）。本批字段已删，此一行需其owner删除。
2. backend_terminal.rs 仍导入 MAX_DATA/MAX_SESSIONS（约8行），INPUT_BYTES=MAX_DATA-1024（约15行），输入累计/队列门及 sessions==MAX_SESSIONS（约222行）、snapshot terminals.len()>MAX_SESSIONS（约238行）。本批已删旧state常量，父级须清该消费链，勿恢复旧常量。
3. terminal_pane.rs 仍导入MAX_DATA（约7行）、marked text.len()<=MAX_DATA（约205行）；需其owner去这两处。terminal_paint.rs 使用Size::bounded，无额外上限。
4. src/main/terminal-service.ts::size 仍Math.min(500)（约278行），shared native-p6-terminal.ts已收正安全整数；Node owner须同步去500。

## 验证

只尝试一次离线定向纯测试：复用本地 Cargo 1.98.1/cache，`cargo test --offline --manifest-path native/gpui/Cargo.toml --lib question_minutes_require_an_exact_positive_integer -- --test-threads=1`，日志 `/tmp/integration-rust-values-test.log`。编译停在范围外并行接缝：agent_wire.rs:56 的 disable_recursion_limit 尚缺 Cargo feature；agent_client.rs:584 尚缺 Incoming::ResponseChunk 分支。测试未执行，无通过主张。所属修改 `git diff --check` 通过；核过 Alacritty 0.26 原 codec 常量 MIN_COLUMNS=2、MIN_SCREEN_LINES=1，几何复用它们。未完整build、GUI、OS操作、SDK、profile或网络。
