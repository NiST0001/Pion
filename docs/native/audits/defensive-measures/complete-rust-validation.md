# 最终 Rust 纯状态定向验证

## 范围与环境

任务 14 的集中定向验证，仅执行下列 lib/bin 过滤组。使用既有 Cargo 1.98.1 (`797e8a9bc`)、`--offline --locked`，每次测试命令允许 180 秒，测试线程数为 1。

```sh
export CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home
export CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target
cargo +1.98.1 test --manifest-path native/gpui/Cargo.toml --offline --locked \
  --lib 'agent_wire::' -- --test-threads=1
export PION_WIRE_TEST_NODE=$HOME/.local/share/vite-plus/js_runtime/node/26.15.0/bin/node
cargo +1.98.1 test --manifest-path native/gpui/Cargo.toml --offline --locked \
  --lib 'agent_wire::' -- --include-ignored --test-threads=1
cargo +1.98.1 test --manifest-path native/gpui/Cargo.toml --offline --locked \
  --lib consumers_final -- --test-threads=1
```

其余组使用相同 Cargo 参数，以 `--bin pion-native-dev '<过滤组>' -- --test-threads=1` 执行。

## 实际结果

| 目标／过滤组 | passed | failed | ignored | filtered out | 日志 |
| --- | ---: | ---: | ---: | ---: | --- |
| lib `agent_wire::`，默认 | 42 | 0 | 1 | 314 | `/tmp/pion-final-rust-wire.log` |
| lib `agent_wire::`，显式 Node、include-ignored | 43 | 0 | 0 | 314 | `/tmp/pion-final-rust-wire-included.log` |
| lib `consumers_final` | 4 | 0 | 0 | 353 | `/tmp/pion-final-rust-consumers.log` |
| bin `backend_commands::tests` | 7 | 0 | 0 | 705 | `/tmp/pion-final-rust-commands.log` |
| bin `backend_chat::queue_` | 12 | 0 | 0 | 700 | `/tmp/pion-final-rust-queue.log` |
| bin `backend_terminal::tests` | 8 | 0 | 0 | 704 | `/tmp/pion-final-rust-terminal.log` |
| bin `backend_auth::tests` | 13 | 0 | 0 | 699 | `/tmp/pion-final-rust-auth.log` |
| bin `p5_plugins::tests` | 4 | 0 | 0 | 708 | `/tmp/pion-final-rust-plugins.log` |
| bin `backend_workspace::slash_business::tests` | 3 | 0 | 0 | 709 | `/tmp/pion-final-rust-slash.log` |

最终各组去除重复 wire 执行后，共 94 项通过、0 失败、0 忽略。全部过滤组实际命中，零命中组为 0。首轮 wire 的 1 项 ignored 已通过显式 Node 重跑执行，未新增 skip 或 ignored。

最初一次命令沿默认 Cargo home 启动，离线解析提示缺 `alacritty_terminal`，退出 101，执行测试数为 0。读取既有 `native/gpui/dev-runtime.local.json` 后改用其中已配置的 cache，随后上表命令全部退出 0；全程未联网、未安装依赖、未变更 lockfile。

## 执行边界与源码处理

- wire 常规组执行 JSON／协议状态与内存帧测试。显式启用的唯一 ignored 测试 `global_domains_and_system_link_cross_real_owner_wire` 在临时目录写入 Node stdio-only echo peer，使用真实私有管道与原 owner 收尾。peer 仅加载 `node:fs` 并处理帧，无 SDK、插件、PTY、通知或 opener 服务；`/project` 及 URL 均为传输测试值。
- commands 使用内存 `ReadOnlyOwner`、人工 response、ticket 与投影；copy 测试以注入闭包明确拒绝 OS 调用，仅测试 `NativeClipboard` 状态及 ACK。
- queue、terminal、auth、plugins 使用内存状态、recording／人工回执和既有纯 helper。terminal 无真实 PTY，auth 无登录或外链操作，plugins 无包管理器或 sidecar。
- slash_business 三项测试覆盖 root map／回调归属及源文件静态接线检查，未构造 Workspace 或窗口。
- consumers_final 覆盖目标身份、草稿 CAS、工具图片 descriptor 与 live 投影，均为纯状态／值测试。
- 本轮未调用真实 clipboard、GPU、GUI、SDK、用户 profile、网络或提供商；未执行全 crate／全仓测试或实际 SDK 验证。
- 本轮实际过滤测试无失败，原模块测试预期无需改动；未改生产源码、未恢复配额或普通错误锁、未添加 guard。测试编译输出无 warning。

本页仅记录上述定向测试。默认开发 build 由父级继续集中核验；实际 GUI／SDK／Auth／网络／用户资料／费用及发行验收各沿原范围。
