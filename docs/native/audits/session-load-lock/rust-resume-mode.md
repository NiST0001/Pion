# Rust Resume 模式回执与迟到读取

集成接续：父域进一步复现后发有效模式样本被笼统忽略，已改为沿原 pending 标记退休恢复前的模式／活性采用，后发有效模式和 inactive 正常采用；普通错误保已确认事实。下文为本子域阶段收据，当前结果见[集中记录](../../history/gpui-session-load-lock-recovery.md)。

## 结论

发现两处可达的发送资格丢失：

1. 精确 `accepted Resume.info.nativeControls.mode` 已有真实分支模式，`adopt_runtime_info` 仍只等待独立 `mode.get`。此读普通失败后，模式与 Send 持续缺失。
2. Resume 等待期间，普通 State 可采到同一后台 producer 并发出 `mode.get`。Resume 成功后，这个旧读返回 inactive／旧模式，原处理会清掉或覆盖刚确认的模式。

合法复用依据：Node `prepareNativeConversation` 在实际 `client.getEntries()` 后核原 backend/client/selection，再由真实分支标记确认 `modePrimed`，并把确认结果写回同次 `info.nativeControls.mode`。Rust 原 `resume_backend`、`resume_info_complete`、`hydrate_runtime_info` 已核精确 target、producer、修订和完整投影；该路径沿现有 Resume 激活 lease。复用对象为此 accepted 回执，普通 State 保原显示采样范围。

## 最小修改

- `backend_chat/runtime_state.rs`：完整 accepted Resume 采用后，复用既有 `status_mode()` 解析的模式；清掉旧显示值后取当前回执，未知仍留空。现有 plan mutation pending 的所属规则保持。
- YOLO 仍沿原 `mode.get` 请求读取；当模式已有确认、YOLO 缺失时，保持原请求路径。
- `backend_chat.rs`：独立 `mode.get` 只补缺失模式；已有激活确认值保留。YOLO 仍按原 owner/ticket 结算该次样本；原 pending 条目保留至实际回包。
- 更新“SessionInfo has no mode”过时注释。
- 保留交接前普通 State 失败、明确行点击重试及 transport-fault 测试修改。

未增加自动 Send／Resume、重试循环、准入门或 SDK 请求。真实 inactive State、producer 替换、新 selection 继续沿原退休逻辑清模式。

## 先失败后通过

先加入两个可达纯回归：

- `accepted_resume_mode_survives_the_extra_mode_read_failure`：Build／Plan 两种真实 Resume 确认；额外 mode 读失败仍可 Send，YOLO 未确认保持未知。
- `accepted_resume_mode_survives_a_pre_activation_mode_sample`：Resume 在途期间 State 读取后台实例；迟到 mode 回执的 inactive／旧 Plan 样本均保 Resume 的 Build，实际 pending 正常清理。

原实现两项首先在 Resume 后的 Send 断言失败。仅补 Resume 采用后，恢复原 mode 回包赋值逻辑再次执行当前回归，两项均在迟到／失败回包后的 Send 断言失败。恢复最终修复后均通过。

补充纯回归核：未知模式、真实 inactive、producer 替换、新 scope 持续退休资格；真实 `plan.set` 在途时，陈旧 State 保 mutation ticket 与 Send 暂停，精确 setter 回包才采用 Plan。

## 实际执行

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml \
  --bin pion-native-dev backend_chat:: -- --nocapture
```

最终：102 passed，4 个原 transport 环境专用项 ignored，0 failed。`git diff --check` 通过。

范围为现有离线缓存的 Rust 定向纯测试；未运行 GUI、SDK、Auth、网络、用户 profile 或完整 build。现场会话解锁仍待真实窗口验证。
