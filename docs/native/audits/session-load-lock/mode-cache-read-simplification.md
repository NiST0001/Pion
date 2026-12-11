# Mode cache 在途读取与显式点选：fixture 核对

## 结论

`explicit_row_open_only_resumes_the_background_backend` 的 active 分支回复了错误的 wire 请求。`refresh_state()` 派发的 State 仍留在 `TestWire` 队首；手工 `handle_event(State)` 结算 pending，对 wire 队列无消费作用。旧 `pop_front()` 因此取出 State，并将 mode.get payload 回给已经结算的 State ticket，真实 mode.get 继续 pending、模式仍未知。移除 RowClick 的 mode-ticket 等待条件后，显式点选正常发起 Resume，于旧断言失败。

该路径的真实 mode.get pending `runtime_changed` 为 false；此次失败未发现生产 Source 缺陷。

## 限定修改

仅调整 `native/gpui/src/backend_chat/runtime_state.rs` 的上述单个测试 active 分支：

- 按真实 `mode_ticket` 从 wire 中取出对应请求。
- 核对 `BusinessRequest`、`operation: mode.get` 与未退休的模式采用资格。
- 沿真实匹配回包采用 Build，再检查模式已确认、ticket 与 pending 已结算。
- 保留 inactive backend 发起 Resume、active 且模式已确认时省去 Resume 的原 case。

无生产修改，无其他测试修改，无 runtime_mode 直接赋值；active 且模式未知时显式 Resume 的新语义保持。

## 验证

复用本机隔离 Cargo 缓存，离线执行：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup RUSTUP_AUTO_INSTALL=0 \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
cargo test --manifest-path native/gpui/Cargo.toml --offline \
  --bin pion-native-dev backend_chat::runtime_state::tests:: -- --nocapture
```

结果：RuntimeState 14 passed、0 failed、0 ignored；包含新在途 cache 读点击测试及晚旧模式回包保持新 Build 的现有 case。日志 `/tmp/pion-mode-cache-runtime-state.log`。

首次命令缺少隔离 CARGO_HOME，离线依赖解析失败；随后未限定 bin 的命令被既有 `tests/transcript_replay` 导入错误阻断。最终限定实际 RuntimeState 所属 bin，完整执行上述 14 case。

仅有源码与离线 Rust 单测收据；未执行 GUI、真实 profile、SDK Agent、认证、网络、Git 写入、安装或提交。
