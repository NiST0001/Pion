# GPUI P0：隔离 Wayland 候选解析与编译证据

日期：2026-11-02。范围是 `tests/fixtures/gpui-p0-probe/` 的实验性候选；结果供 G0 决策，最终平台选择、完整产品依赖和发布验收仍待完成。

## 隔离与版本

- 临时根目录：`/tmp/pion-gpui-p0.c2w4nWKX`。`HOME`、`TMPDIR`、`CARGO_HOME`、`RUSTUP_HOME`、`CARGO_TARGET_DIR` 分别指向其下 `home`、`tmp`、`cargo`、`rustup`、`target`；Cargo 工作副本位于其下 `project`，避免读取仓库祖先 Cargo 配置。每次 Rust/Cargo 调用使用 `env -i`，显式设置 PATH、隔离目录及 `CARGO_NET_RETRY=0`；下载 rustup 使用 `curl -q`，跳过用户 curl 配置。未使用默认 Cargo 目录或其凭据、Pion 用户数据；未运行 GUI、认证或模型请求。
- 安装器提示隔离 `HOME` 与系统账户目录不同，`-y` 后继续；最终退出 0。实际 `rustc 1.98.1 (48a229cea 2026-09-01)`、`cargo 1.98.1 (797e8a9bc 2026-08-05)`，主机 `x86_64-unknown-linux-gnu`，LLVM 22.1.8，minimal profile。工具链留在隔离目录，未安装应用。
- `Cargo.lock` 由实际 crates.io 解析生成，780 个第三方包，加 probe 自身共 781 个 package 条目；不同目标和可选依赖均可能进锁。文件 SHA-256：`88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。复现依赖锁请用 `--locked`；重新生成锁可能随 registry 状态变化。
- 锁中 component/base/macros/assets 均为 `0.8.1`，pre/platform/linux/windows 均为 `0.3.10`；其 registry checksum 与 [候选记录](gpui-p0-selections.md)的相应八个下载 SHA-256 一致。这是对记录值与锁的比对，发行签名及完整依赖许可另审。

## 实际命令与结果

以下 `$root` 是上面的实际目录。临时根由 `mktemp -d /tmp/pion-gpui-p0.XXXXXXXX` 创建；创建 `home tmp cargo rustup target project/src`，并将 fixture 的 manifest 和初版 `main.rs` 复制进 `project`。下载与安装命令如下，退出值均为 0：

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
env -i HOME="$root/home" TMPDIR="$root/tmp" PATH=/usr/bin:/bin \
  /usr/bin/curl -q --fail --location --connect-timeout 20 --max-time 120 \
  --output "$root/rustup-init" https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
chmod 700 "$root/rustup-init"
env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo" \
  RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target" RUSTUP_MAX_RETRIES=0 \
  PATH=/usr/bin:/bin "$root/rustup-init" -y --no-modify-path --profile minimal --default-toolchain 1.98.1
```

之后所有以下命令在 `$root/project` 运行，使用这一干净环境前缀：

```sh
E=(env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo"
   RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target"
   PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0)
"${E[@]}" rustc --version --verbose
"${E[@]}" cargo --version --verbose
"${E[@]}" cargo generate-lockfile --verbose
"${E[@]}" cargo check --locked --target x86_64-unknown-linux-gnu
```

版本查询、锁解析、Linux `cargo check` 均退出 0。check 使用初版类型引用；随后将 fixture 源码扩充为平台构造函数与组件初始化函数的**函数指针**以及两种按钮类型引用，复制到临时工作副本。最终源码由下面唯一一次定向测试编译并链接；函数指针未调用，测试未初始化平台：

```sh
"${E[@]}" CARGO_BUILD_JOBS=2 cargo test --locked --offline \
  --target x86_64-unknown-linux-gnu --bin pion-gpui-p0-probe
```

测试退出 0，1 passed；它只检查这组 API 接线，未验证组件实例、布局或运行行为。Linux check 为开发 profile，测试为 test profile；Windows、release、真实窗口及最终应用均未构建或运行。

图查询命令，Linux 和 Windows 分别运行，普通边加 build 边与再加 dev 边分开记录：

```sh
for target in x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  "${E[@]}" cargo tree --locked --target "$target" -e normal,build --prefix none
  "${E[@]}" cargo tree --locked --target "$target" -e normal,build,dev --prefix none
  for spec in gpui-pre gpui-pre-platform gpui-pre-linux; do
    "${E[@]}" cargo tree --locked --offline --target "$target" -e features -i "$spec"
  done
  for spec in xcursor xkeysym xkbcommon zed-font-kit gpui-pre-windows; do
    "${E[@]}" cargo tree --locked --offline --target "$target" -e normal,build -i "$spec"
  done
done
```

实际 Linux 两个正向图使用 `--offline`，退出 0。Windows 首次离线查询两个图退出 101，原因是缓存缺 `accesskit_windows v0.34.0`；随后按授权在线获取目标图，两次退出 0。上列所有反向查询退出 0；对于不在目标图的包，成功退出可能仅输出 Cargo 的空图提示。各图、完整 check/test 输出及锁解析日志保留于临时根 `tree-*`、`inverse-*`、`check.log`、`test.log`、`lock.log`。图输出中首次 Windows 在线下载提示混在 stdout/stderr，阅读时须与节点区分。测试 ELF 的 `readelf -d` 退出 0，直接 NEEDED 为 `libgcc_s.so.1`、`libc.so.6`、`ld-linux-x86-64.so.2`；该无 GUI 用例的链接裁剪使结果只适用于该 ELF。

## 实际图观察与边界

| 范围 | 观察 |
| --- | --- |
| Linux 普通/build | `gpui-pre-platform/wayland → gpui-pre-linux/wayland`；反向 feature 图未显示 Linux 后端的 `x11` feature。`gpui-pre` 的 `default` 由 component、base、assets 引入，启用核心 `font-kit`、`wayland`、`x11`、`windows-manifest`。核心 `x11` 经可选 `scap?/x11` 转发；本目标普通/build 图未出现 `zed-scap`。 |
| Linux 源码依赖 | `xcursor 0.3.11 ← wayland-cursor ← gpui-pre-linux`；`xkeysym 0.2.1 ← xkbcommon 0.8.0 ← gpui-pre-linux`；`zed-font-kit 0.14.1-zed ← gpui-pre-wgpu ← gpui-pre-linux`。这些名字应继续纳入原生库及分发审查；本次图未发现 `x11`、`xcb`、`x11rb`、`xim` 包。 |
| Linux 开发/test 图 | root 没有 dev-dependencies；`normal,build,dev` 与 `normal,build` 正向树一致。上游库自身的开发依赖未因作为普通依赖而成为此 fixture 测试图；这项测试也未启用上游 `test-support`。 |
| Windows 目标图 | `x86_64-pc-windows-msvc` 普通/build 图有 `gpui-pre-windows 0.3.10 ← gpui-pre-platform`；核心默认 feature 含 `x11`，平台也启用核心 `windows-manifest`。Windows 加 dev 的节点树与普通/build 相同（首次下载进度行除外）。此处只是 Linux 主机上解析的目标图，Windows 编译和运行尚未验证。 |
| 锁文件与 X11 | 全目标/可选锁含 `zed-scap 0.0.8-zed`、`x11 2.21.0`、`xcb 1.7.1`；锁中依赖列表显示 `gpui-pre → zed-scap → x11/xcb`，同时 `xcb → x11`。锁条目本身包含可选及目标条件边；Linux/Windows 本次查询树均未显示这些节点，具体启用条件仍以 Cargo 目标及 feature 图为准。 |
| WebView | 本次两个目标的普通/build/dev 图及锁中未发现命名匹配的 Wry、WebKit、WebView2、CEF、Electron 或 Chromium crate；此为有限名称及 Cargo 图检查，尚需审计其他命名、Node、系统依赖、构件、打包及运行。 |

该候选的 feature 图给出 Linux Wayland 平台路径的正面解析证据；核心 `x11` feature 依旧开启，且锁包含可选 X11 边。代码中仅保存 `gpui_platform::application` 的函数指针，并未调用；上游默认平台选择可能接受 headless，Pion 所需 Wayland 强制、失败提示及无回退行为仍须独立设计和授权实测。当前证据也未覆盖 release 的实际链接、动态加载、所有架构、完整许可证或 Windows 实机。

## 保留物

临时根保留约 6.4 GiB，其中 target 约 4.8 GiB、Cargo registry 约 1.1 GiB、Rust 工具链约 577 MiB；未清理，以便复核。仓库中只有该 fixture 的 `Cargo.toml`、`src/main.rs`、实际生成的 `Cargo.lock` 和本证据文档属于本次交付。
