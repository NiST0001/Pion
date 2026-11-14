# GPUI 开发启动：编译阻塞修复

## 故障与范围

统一入口在打开窗口前执行离线 `cargo build`。本次使用 `native/gpui/dev-runtime.local.json` 指定的持久缓存与 target 复现，Rust 编译以 101 退出，出现四个错误：

- `read_only_view.rs` 的 Dock 槽位数字被推断为 i32，GPUI 的 ElementId 支持 usize 等类型。
- `p4_git.rs` 的 review/history 两个渲染函数声明 Div，实际返回 `.id(...)` 后的 Stateful<Div>。
- `workspace_conversation.rs` 内系统事件方法在子模块为私有，父级 Root 订阅处无法调用。

分别显式指定 usize、保留实际 Stateful<Div> 返回类型、将方法可见性缩为 pub(super)。面板身份、常驻实体、owner 与关闭屏障保持。没有更改本机配置、依赖或默认客户端。

## 定向收据

本次用户允许离线构建与针对性回归，GUI 暂缓。复验使用原启动器的 cargo PATH 回退和以下显式环境：

```text
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home
RUSTUP_HOME=$HOME/.rustup
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target
RUSTUP_AUTO_INSTALL=0
CARGO_NET_OFFLINE=true
```

- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml`：退出 0，开发二进制已更新。
- `cargo test --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev p7_`：12 项通过，覆盖 Dock、显示恢复和冻结分页集合。
- 同一 test 入口筛选 `host_shutdown_has_one_saved_snapshot_ui_freeze_path_and_child_return_keeps_gate`：1 项通过。
- 子代理的开发启动器定向 Node 回归：8 项通过；无 GUI、真实 profile 或安装。

原失败 `/tmp/pion-native-startup-build.log`、修后 `/tmp/pion-native-startup-build-fixed.log`、定向 `/tmp/pion-native-startup-p7-tests.log` 和 `/tmp/pion-native-startup-owner-tests.log` 均为本次本机临时记录。最初手动指定 cache/bin/cargo 路径不存在的一次控制器失败为 127，后续改用启动器原有 PATH cargo 回退；该错误属于排查命令，不作为产品根因。

## 未验门

未调用 `./dev.sh` 打开窗口、诊断 probe、SDK、认证/模型、安装或发布。GUI 首帧、Wayland/GPU、业务 sidecar 与实际关闭尚待用户后续许可/反馈。本次仅签修后离线构建与上述定向回归，既有 dead_code warnings 保留；完整 types/Node/Rust 矩阵、G4–G7 和许可门继续各自记录。

在当前 GPUI 工作树可由用户重试 `./dev.sh`；从主工作树使用 `./dev.sh --branch feature/gpui-migration`。需要额外原生参数时先进入对应工作树，旧主工作树入口的参数集合保持原范围。
