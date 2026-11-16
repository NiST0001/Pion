# GPUI P0：Alacritty 联合非 GUI 探针

范围：独立的 [`gpui-p0-terminal-probe`](../../../tests/fixtures/gpui-p0-terminal-probe)，用于检查 GPUI 候选与 `alacritty_terminal = 0.26.0` 的同图解析、Linux 编译及有限合成终端行为。本记录保留当时的锁与源码证据，当前锁及直接 fixture 回放见[后续记录](gpui-p0-terminal-replay-evidence.md)。此为实验，尚未接入 Pion 产品。前置设计和边界见[交互设计](gpui-p0-interaction-design.md)及[原探针](gpui-p0-probe-evidence.md)。

## 环境、命令与收口

隔离根为 `/tmp/pion-gpui-p0.c2w4nWKX/terminal-probe`（以下 `$p`）。独立 `home`、`tmp`、`cargo`、`rustup`、`target` 和 `project` 均位于该目录。使用原隔离根中的 Cargo 与 Rustup 目录副本及缓存，工作副本位于 `$p/project`，避开仓库祖先 Cargo 配置；未使用默认用户配置、凭据或 Pion 用户数据。工具链沿用 `rustc 1.98.1` / `cargo 1.98.1`，未安装应用。所有 Cargo 命令均以 `env -i` 显式提供下列环境；`CARGO_NET_RETRY=0` 关闭 Cargo 自动网络重试，编译使用 `CARGO_BUILD_JOBS=2`：

```sh
E=(env -i HOME="$p/home" TMPDIR="$p/tmp" CARGO_HOME="$p/cargo"
   RUSTUP_HOME="$p/rustup" CARGO_TARGET_DIR="$p/target"
   PATH="$p/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2)
cd "$p/project"
"${E[@]}" cargo generate-lockfile --verbose
"${E[@]}" cargo check --locked --target x86_64-unknown-linux-gnu
"${E[@]}" cargo check --locked --offline --all-targets --target x86_64-unknown-linux-gnu
"${E[@]}" cargo test --locked --offline --target x86_64-unknown-linux-gnu --bin pion-gpui-p0-terminal-probe
```

首次在线生成锁遇 TLS EOF，退出 101（`lock.log`）；随后独立离线尝试因缺 `cursor-icon` 退出 101（`lock-offline.log`）。另一次明确在线解析成功退出 0（`lock-online-second.log`），版本未降级或替换。初版源码在线 check 成功（`check-initial.log`）；加入终端测试后的 `--all-targets` 离线 check 成功（`check-final.log`），定向 test 成功（`test.log`）。上述 Cargo 直接调用均返回并记录退出状态；尚未独立审计全部编译子进程树及远端网络连接的底层收口，不据此推断其他进程或服务状态。完整输出与隔离目录保留，未清理。

未运行 GUI、真实 PTY、shell、认证或模型。这里的 shell 指终端内交互 shell；Cargo 和编译器正常使用构建子进程。探针使用 GPUI 函数指针做编译接线，未调用平台构造或组件初始化；实际 Term 使用 `VoidListener` 丢弃事件，未发送响应、访问剪贴板或连接 PTY。

## 版本与目标依赖图

新锁是 Cargo 实际生成的独立文件，共 789 个 package 条目（含探针自身及跨目标/可选项），SHA-256 `36235e752a9e47bcaae942e0f28a2ccab6344bcc4835f5c896cfb21b60b0a0ac`。原探针锁仍为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。`alacritty_terminal 0.26.0` 的 registry checksum 为 `bda177466b9524d59f1b12f0dd30b68696788e9992a7e959021c4a0ed96fcf59`。直接 GPUI 版本和 features 与原探针相同；独立重解析也将 `unicode-script` 从原锁的 0.5.8 解析为 0.5.9，故两个完整图存在差异。锁还新增 `cursor-icon`、`home`、`miow`、`rustix-openpty`、`signal-hook`、`vte`、`windows-sys 0.59.0` 等条目；锁中出现本身只证明解析，启用情况依目标图。

对四个目标分别运行 `cargo tree --locked --offline --target "$target" -e normal,build --prefix none` 及 `cargo metadata --locked --offline --format-version 1 --filter-platform "$target"`。Windows 图首次离线缺 `miow 0.6.1`，退出 101；单独在线查询图成功、下载该依赖后 metadata 离线成功。原始图、错误和 metadata 分别保存在 `$p/tree-*` 与 `$p/metadata-*`；metadata 的 resolve 节点含其自身解析范围，与所列普通/build 图的节点集合采用不同边界。

| 目标 | 普通/build 图观察 | 实际编译运行 |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | 含 `alacritty_terminal 0.26.0`、`vte 0.15.0`、`cursor-icon 1.2.0`、`rustix-openpty 0.2.0` | check 与内存测试成功 |
| `x86_64-pc-windows-msvc` | 含 `alacritty_terminal`、`vte`、`cursor-icon`、`miow 0.6.1` 与 `windows-sys` | 仅目标解析；编译与实机待验 |
| `x86_64-apple-darwin`、`aarch64-apple-darwin` | 含 `alacritty_terminal`、`vte`、`cursor-icon`、`rustix-openpty` | 仅目标解析；编译与实机待验 |

目标图含 PTY 相关依赖，仅说明 Cargo 依赖路径；本测试未创建 PTY。测试二进制的裁剪、动态加载、系统库和实际产品的完整链接图另需审查。

## 合成 VT 测试

`src/main.rs` 测试代码固定 2 行 × 6 列、滚动历史 0、独立 `Term` 与跨 chunk 保持的 `vte::ansi::Processor`；所有输入和预期内嵌，映照[既有 JSON 样本](../../../tests/fixtures/gpui-p0-terminal.json)，运行时不读取该文件。两个文件的同步依靠人工维护，尚无自动一致性检查。

Linux 定向测试 **6 passed**：五个既有样本的全部列明 checkpoint 字段，包括 ASCII/CRLF、SGR 红色与重置、CUP 与行尾清除、跨 UTF-8 字节、1049 备用屏及主屏恢复；另加一个跨三段 CSI 的颜色测试。屏幕、光标、模式与指定颜色/字符只在相应 checkpoint 断言；UTF-8 样本未断言宽度和光标。这些纯内存固定样本未覆盖真实终端事件、响应、同步更新期限、尺寸变更、滚动、选区、宽字符、复杂 Unicode、断档、传输、输入、背压或性能，亦未证明 GUI 绘制和平台终端行为。

## 许可证状态与后续门

发布包清单声明 `alacritty_terminal` 为 Apache-2.0，`vte` 为 Apache-2.0 OR MIT，`cursor-icon` 为 MIT OR Apache-2.0 OR Zlib，Unix 图中的 `rustix-openpty` 为 Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT，Windows 图中的 `miow` 为 MIT OR Apache-2.0；这些是 Cargo metadata 声明，具体选项与分发义务待审。四个目标 metadata 的 resolve 节点中，除本实验根包未声明 license 外，各第三方节点均提供 license 字段；此统计包含 metadata 的解析范围，未审查许可证文本、例外、链接方式、系统组件、特性完整性及 NOTICE，亦未形成法律或发布批准。原 GPUI 依赖的既有许可待办仍适用。

后续需在最终锁和实际构件上完成全图许可/系统依赖复核；Windows、macOS 及 Wayland 实机、真实 PTY、输入法、渲染和生命周期均需各自授权与验收。本探针结果保持 P0 有限证据，相关整体迁移门继续待验。
