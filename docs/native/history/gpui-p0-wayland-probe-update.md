# GPUI P0：Wayland 编译探针接线更新

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

本次将 [启动接线调查](gpui-p0-wayland-startup.md)中的公开 Linux API 接入 [`gpui-p0-probe`](../../../tests/fixtures/gpui-p0-probe/src/main.rs)：`wayland_application` 返回 `gpui_platform::linux(gpui::WindowingModes::WAYLAND)`，`api_wiring` 只取得该函数指针。两处均受 Linux 目标条件约束；原有 API 引用及测试保留。函数体参与编译，指针从未调用，测试未构造平台、连接 Wayland 或启动 GUI。

## 隔离验证

复用既有隔离根 `/tmp/pion-gpui-p0.c2w4nWKX` 与其 Cargo、Rustup 和 target 缓存，将 fixture 的 `Cargo.toml`、`Cargo.lock`、`src/main.rs` 复制至新目录 `/tmp/pion-gpui-p0.c2w4nWKX/wayland-probe-update.H4euX5zj/project`；编译在副本内进行。执行命令如下，每项最多等待 600 秒，超时先发送 TERM，10 秒后发送 KILL：

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
p="$root/wayland-probe-update.H4euX5zj"
cd "$p/project"
E=(env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo"
   RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target"
   PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2)
timeout --signal=TERM --kill-after=10s 600s "${E[@]}" cargo check --locked --offline \
  --target x86_64-unknown-linux-gnu --bin pion-gpui-p0-probe > "$p/check.log" 2>&1
timeout --signal=TERM --kill-after=10s 600s "${E[@]}" cargo test --locked --offline \
  --target x86_64-unknown-linux-gnu --bin pion-gpui-p0-probe > "$p/test.log" 2>&1
```

- Linux `cargo check` 退出 0；`cargo test` 退出 0，原有 `compile_time_api_wiring` 通过（1 passed）。测试可执行文件实际运行，执行的仅是指针及类型引用。
- 检查前后仓库及副本的 `Cargo.lock` SHA-256 均为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`；源码 SHA-256 均为 `ea8a8b504701c049cfae87f7a214860cafa632bb3f4a8042e3b4926b57db7068`。
- 完整输出保留在临时目录 `check.log`（SHA-256 `9df847043c1dfd974fedc6bd56c3da80373ea9113d0101dd6c842fbb450aa5a3`）和 `test.log`（SHA-256 `2e9f4f1d7a64566fbe350b2ac9f6537cc450bbb88e65586d8ebc21746397b7a4`）；另保留 `hashes-before.log`、`hashes-after.log`、`result.log`。临时目录可能由系统清理。
- 使用离线锁定模式、隔离环境和项目副本；未更改锁或默认用户配置，未访问用户数据、认证、模型或发起网络。隔离 target 缓存被复用及写入。

## 边界

此结果覆盖 Linux 开发 profile 类型检查及 test profile 编译、链接与有限测试；真实平台构造、Wayland 连接、窗口、GUI、实际后端及启动失败处理均待另行授权验证。`WAYLAND_DISPLAY` 常见路径继续推进；socket-only 支持与错误处理方案仍按 [Wayland 决策](gpui-p0-wayland-decision.md)保留后续工作。Windows、macOS、release 构件和产品集成均未在本次验证，P0/G0 其他门保持原状态。
