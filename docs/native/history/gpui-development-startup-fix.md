# GPUI 开发启动：编译阻塞修复

## 当前工作树：首发依赖与交互收口

- 确认开发工作树原为未打补丁的 Pi SDK。获准运行仓库补丁流程后，两份 RPC 文件均通过锁定补丁核验；默认原生开发入口在编译前执行同一只读预检，保留原 `./dev.sh` 用法。
- 当前 Rust 和 Node 离线构建、启动器及基础交互定向回归通过。实际 Node sidecar 与补丁 SDK 的隔离进程回归分别覆盖旧发送和 `conversation.select` → 新会话 `conversation.send`，验证收到发送接纳、真实流式消息事件、权限请求与工具完成、历史落盘和正常重启。模型由本地测试替身提供；无真实服务请求。当前 GPUI 窗口保持原样，发送及停止的实窗验收仍待做。

## 草稿恢复与发送回归

扩大隔离进程回归：同一 UUID 草稿经首次保存、真实 sidecar 正常重启、重新选择和原文恢复，再由补丁 SDK 及本地模型替身接纳发送；原 UUID 按实际分配的新会话和精确 CAS 清理，另一次重启确认清理结果。GPUI 草稿定向回归与锁定离线构建通过。草稿故障现在只随对应来源展示，确认未提交或读请求已拒绝时可显式重试草稿操作。原实窗的实际拒绝阶段仍未知；本次没有读取用户草稿或启动 GUI。

## 历史区预绘制编译阻塞

- 首次离线构建在开窗前失败（`/tmp/pion-gpui-dev-build-sSCQdH.log`）。`native/gpui/src/chat_view.rs` 的历史区 `prepaint` 闭包同时捕获了 `self.scroll.handle` 的字段借用和对整个 `self` 的访问（测量历史行并可变遍历行），触发 `E0500`。
- 在进入 `with_element_offset` 闭包前读取 `let max_y = handle.max_offset().y;`，让字段借用先结束；闭包仅使用已读取的 `max_y`，继续按原逻辑测量行与判定末尾位置。
- 最终使用现有缓存运行 `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml`，退出 0、零编译警告，开发二进制已更新（`/tmp/pion-gpui-dev-build-final-tu7fSs.log`）。移除了无消费者的访问器，滚动回调迁至同义的 `on_scroll`；等待接线的迁移模块仅在所属模块声明带原因的 `dead_code` 预期。当前收据只覆盖构建；未跑测试或启动 GUI。

## 旧快照：故障与范围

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
