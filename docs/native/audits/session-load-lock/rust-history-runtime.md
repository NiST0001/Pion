# Rust 历史／运行状态与会话卡住复核

基线：`4a535ebc`。范围为 `backend_chat.rs`、`backend_chat/{runtime_state,history_live,history_transport,history_load_tests}.rs`、`history_browser.rs`／子模块及 `history_index.rs`。已阅读功能约束 46–64 行、Context-first 与 early-history-rail 记录；当前源码优先。Workspace、Composer、Node、wire 保持原样。

## 已复现并修复

### 1. 普通 State 读取清掉已确认模式，失败后输入持续失去资格

源码链：当前选择已激活，独立 `mode.get` 已确认 → `refresh_state()` 调用 `invalidate_idle()` → 同时清除 `runtime_mode`／`runtime_yolo`／模式采用票据 → 普通 State 返回错误时 `receive_runtime_state()` 保原 `live`／Stop，模式仍为空 → `can_send()` 持续为 false；同一行已 active，原点击也直接返回。

- 修复：普通 State 采样只退休 idle 确认，保同 producer 已确认模式。真实实例替换、显示退休、实际模式事件继续沿原失效路径；实际 State 明确 `nativeControls.active=false` 时退休原模式。未设置 `active=true` 或 `idle=true` 来恢复输入。
- 新纯 Rust 回归覆盖 idle／streaming，以及匹配普通错误／本地 Rejected；读取期间与 settled 失败后 Send 资格保留，Stop 按真实运行事实，pending 释放且无新派发。随后实际 inactive 回包清除模式。
- 临时恢复旧 `refresh_state()` 后，该新增回归在“display sampling keeps the exact producer's mode”断言失败；恢复修复后通过。

### 2. 激活成功后的 `mode.get` 普通失败，同一行重选也无恢复路径

源码链：State／Resume 已采用 active producer → 独立 mode.get 返回普通错误并释放 mode_ticket → 模式为空 → `arm_row_open()` 因 `saved_runtime_active()` 直接返回。重复明确点选仍未安排缺失的模式读取。

- 修复：已 active 的同一行再次明确点选，且模式和模式票据均空时，仅重读原精确目标的 `mode.get`。已有真实 mode.get 在途继续占原槽；收到模式后后续点击无额外请求。零 Resume／Send／自动重发。
- 复用现有 `dispatch`，生产仍调用原 owner；纯测试可观察相同单次请求。
- 新回归先保实际在途，随后普通失败释放，核无后台自动重试，再明确点选，核只派发 mode.get 并按精确 target／ticket／backend 采用。
- 临时恢复旧 `arm_row_open()` 后，新回归因明确点击后无请求而失败；恢复修复后通过。

## 历史与运行准入复核

| 链路 | 当前源码事实与限定证据 |
| --- | --- |
| Select ACK | 只匹配当前 scope 与 `target.wire(revision)` 后设 admission.selected，再读缺失 trust／policy 及 State。旧选择响应仅收原请求。 |
| Context → Index → Full | Context 先发布；早期索引匹配冻结根、source、leaf、总数与当前选择；索引失败退出本次索引，完整正文继续。完整缓存、图片、未读仍由终根采用。此次未改变历史、索引、锚点或渐显。 |
| 空分支／metadata-only 历史 | 完整空分支可正常提交；物理 metadata 槽与显示行分开，索引用真实物理位置。现有 complete 回归覆盖 loaded-empty、skipped slots、Context 与早期索引。 |
| 坏显示消息 | `hydrate_runtime_info` 中，普通 scoped State 的 events 数组存在时，可在正文投影失败后采用真实 lifecycle；Resume 的严格投影失败回到原 scoped State。正文错误沿历史根失败路径收口，保旧显示并允许明确读取。未放宽解析。 |
| Resume info 完整／不完整 | 完整有效 info 复用 State 采用并退休旧 State 的显示许可，原 State wire 请求继续收尾；缺 nativeControls/events/sessionId 或队列字段时走原 State fallback。现有 6 类不完整回归通过。 |
| metadata-only 显示恢复 | 恢复 State 用独立标记；缺 events 时沿 runtime_changed 分支保 producer，未提前提高正文 revision。现有 display recovery 回归通过。 |
| expected_resume_backend／runtime_absent | 期望 backend 约束 fallback 的采用；仅当前明确 null 才证明 runtime_absent。普通失败按 ticket 结束，不伪造 absence／idle；expected backend 尚存时仍可由新的明确 row-open 重试 Resume。 |
| active／idle 与 Send／Stop | Send 使用已确认 mode 与真实 mutation pending；idle_confirmed 主要约束轮次结束及历史收敛。Stop 取 streaming／当前 Send／parked Send。此次保原事实，新增回归核 inactive 回包仍退休模式。 |
| 历史工作失败／切换 | 本地 continuation 失败、worker 断开与拒绝收原逻辑根；取消只停后继页，实际已发 wire 继续等回包。A→B→A 及 reserved revision 回归通过。 |
| 真 transport fault／Closed | Fault 退休显示后将 SendReceipt 停驻至 parked_sends；匹配 Closed 才释放实际 pending 和停驻稿。修正一处旧测试的断言位置，生产行为保持原样。 |

`history_source_ready` 在上述当前文件中无同名字段／函数；显示源及几何准入由 `HistoryLive`／`HistoryBrowser` 和调用层分别持有，本报告只覆盖此处源码。Workspace／Composer 的最终编辑器与布局准入由所属并行审查负责。

## 实际执行的验证

使用 `cargo +1.98.1 test --offline`、`native/gpui/Cargo.toml`，复用：

```text
CARGO_HOME=~/.cache/pion/gpui-migration/rust/cargo-home
CARGO_TARGET_DIR=~/.cache/pion/gpui-migration/rust/target
```

- bin：`backend_chat::runtime_state::tests`，6 项通过（含 2 项新增纯回归）。
- bin：`backend_chat::history_load_tests`，14 项通过。
- lib：`history_browser::complete_tests`，17 项通过。
- bin：`backend_chat::tests`，26 项通过。
- bin：`backend_chat::display_recovery::tests`，4 项通过。
- 修改文件定向 `git diff --check` 通过。

初次 root tests 出现已有 fault 测试失败：断言原 active admission 仍有稿，源码实际已将其停驻；改为核 parked receipt、原 mutation pending 及精确 epoch Closed 后释放，随后通过。初次 display filter 名未匹配用例，纠正模块路径后实际执行 4 项。

未执行 GUI、GPU、SDK 工厂、认证、网络、真实资料或全仓构建。以上为源码可达和纯 Rust 定向复现；原事故的实际触发包、现场状态与窗口输入收据仍待对应，未声称原事故已现场复现或实窗验收完成。
