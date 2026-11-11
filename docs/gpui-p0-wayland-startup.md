# GPUI P0：Wayland 启动接线候选

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

范围：`tests/fixtures/gpui-p0-probe/` 的 `gpui-pre`、`gpui-pre-platform` 和 `gpui-pre-linux` 0.3.10；与 [Wayland 初查](gpui-p0-wayland.md)、[隔离探针](gpui-p0-probe-evidence.md)配套。结论基于固定发布源码与非 GUI 编译，真实启动行为待单独获准验收。

## 结论

- **公开 API 可表达运行时仅允许 Wayland、排除 headless 和 X11**：Linux 使用 `gpui_platform::linux(gpui::WindowingModes::WAYLAND)`。这条入口直接调用 `gpui_linux::linux_platform`，绕过 `current_platform(false)` 对 `ZED_HEADLESS` 和 `WindowingModes::all()` 的默认选择。
- 当前固定源码中，无可选 Wayland 显示名称时初始连接阶段触发断言；选中 Wayland 后 attach 返回的错误转为 panic，启动回调之前退出该流程，源码没有失败后重选 X11 的分支。它提供 panic 文本，公开启动 API 没有返回结构化 `Result`；具体用户可见提示及可靠收尾仍待实现和验证。
- **无需上游修改即可设置上述模式约束**。若产品要求可分类、可恢复的结构化启动错误及受控初始化失败报告，现有初始连接入口需要上游增加 fallible API，或维护经审查的补丁；panic 字符串分类与环境预检均缺少同等保证。是否采用补丁、分离进程包装或其他呈现方案留待设计决策。
- 运行模式约束与构件依赖独立：[实际候选图](gpui-p0-probe-evidence.md)的 Linux 平台后端仅启用 `wayland`，核心 crate 的 `x11` feature 仍被组件依赖启用。目标、feature、完整构件及动态加载仍需逐次核查。

## 公开接线与行为

```rust
#[cfg(target_os = "linux")]
fn candidate() -> gpui::Application {
    gpui_platform::linux(gpui::WindowingModes::WAYLAND)
}
```

该示例仅展示构造方式；实际程序需接入资源、启动回调及错误呈现。`WindowingModes` 是允许集合，单独传 `WAYLAND` 同时排除 `X11` 和 `HEADLESS`。`linux()` 仅在 Linux/FreeBSD 公开，Windows、macOS 走各自平台路径。也可显式构造 `WindowingRequest::Windowed(GraphicalEnvironment::detect())` 并传给 `Application::with_windowing`；默认初始请求本身已在 run 时检测环境，显式检测会改变取样时刻，实际选择需明确环境所有权。

源码路径均在隔离 registry 的对应版本目录下：

| 来源 | 观察 |
| --- | --- |
| `gpui-pre-platform-0.3.10/src/gpui_platform.rs:13-34` | `application()` 使用 `current_platform(false)`；`linux(allowed_modes)` 公开接入 Linux 允许集合。 |
| `gpui-pre-linux-0.3.10/src/linux.rs:38-51` | 默认入口遇到 `headless=true` 或存在 `ZED_HEADLESS` 时选择 headless，否则允许所有模式；直接调用 `linux_platform` 使用传入集合。 |
| `gpui-pre-0.3.10/src/platform.rs:227-240, 303-365` | `GraphicalEnvironment::detect()` 读取显示环境变量，`WindowingModes` 含三种独立标志；`guess_compositor()` 只猜测，未连接。 |
| `gpui-pre-linux-0.3.10/src/linux/display_connection.rs:23-39` | 仅在对应 feature 编译、允许集合包含该模式且显示变量非空时选择；按 Wayland、X11 顺序。`select_backend` 属 crate 内部。 |
| `gpui-pre-linux-0.3.10/src/linux/platform.rs:310-374, 392-421, 619-622` | 构造时先持有内部 headless 连接；`run` 在应用启动回调前执行 `connect_initially`。选择失败且 headless 未获允许会断言，attach 错误格式化为 panic，成功才替换内部连接。这里的暂存 headless 状态与允许应用启动为 headless 分开。 |
| `gpui-pre-linux-0.3.10/src/linux/platform.rs:459-530` | 后续模式切换独立返回异步结果；`WAYLAND` 集合拒绝切到 headless。它并未将初始连接改成返回 `Result`。 |
| `gpui-pre-linux-0.3.10/src/linux/wayland/client.rs:210-239, 910-930, 969-991` | 捕获继承的 `WAYLAND_SOCKET`；未继承时绝对显示路径直接使用，相对名称要求 `XDG_RUNTIME_DIR`。连接和 registry 初始化失败带上下文并向初始连接传播。 |
| `gpui-pre-0.3.10/src/app.rs:208-215, 260-294` | `Application::with_platform`、`with_windowing` 公开；`run` 无启动 `Result`。 |

一个细节：选 backend 时仍要求非空 `wayland_display`，即使构造时已取得 `WAYLAND_SOCKET`；仅有继承 socket 的环境在当前路径会因未选出 backend 而触发禁止 headless 的断言。应将此限制作为兼容性待验项，避免假定所有合法 socket-only 启动器均可用。

`linux_platform` 构造会取得/移除进程环境中的 activation token 和 `WAYLAND_SOCKET`，并建立事件循环、执行器及文本系统；它有自身的 `expect` 失败点。应在适当的单线程启动时机调用，避免为状态查询或预检构造平台。环境变量存在只说明命名，无法证明 socket 可连接、registry 完整或 GPU 可用；若使用预检，连接时仍须处理竞态。panic hook、`catch_unwind` 和构建 profile 的 abort/unwind 行为、线程与副作用收尾都需单独设计，避免把任意 panic 冒称 Wayland 连接错误。日志应限制敏感环境与路径暴露。

## 本次实际操作

1. 先检查 worktree 状态；原有修改和未跟踪文件保持原样。读取本页所述发布源码及现有 Wayland/探针证据。
2. 在 `/tmp/pion-gpui-p0.c2w4nWKX/wayland-startup.IhQXO6y2` 建立新隔离工作副本，复制 fixture 的 `Cargo.toml` 与 `Cargo.lock`，新建 `src/main.rs`。文件中两个未调用的函数分别引用上面的最小入口及 `with_windowing(Windowed(GraphicalEnvironment::detect()))`；`main` 为空。
3. 在该目录执行以下唯一一次编译检查，复用原隔离 target 和离线 registry，输出保存在该目录 `check.log`：

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo" \
  RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target" \
  PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2 \
  cargo check --locked --offline --target x86_64-unknown-linux-gnu
```

退出 0；这是 dev profile 的类型检查，非链接、执行或运行行为验证。副本执行前后、原隔离项目和仓库 fixture 的锁 SHA-256 均为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。没有生成或更新锁、联网、调用平台构造/窗口、运行 GUI、认证或模型；保留全部临时文件，未清理。隔离 target 作为 Cargo 编译缓存被复用及写入。

## 后续验收边界

- 单独获准真实 GUI 后，隔离 profile 在目标 Wayland 合成器验证正常连接、真实 backend、窗口、退出及用户可见诊断；记录合成器、驱动、缩放、实际图形路径。
- 分别覆盖 `WAYLAND_DISPLAY` 缺失/空值、仅 `DISPLAY`、两者共存、无效或失效 Wayland socket、相对路径缺少 runtime dir、绝对路径、继承 socket、`ZED_HEADLESS`；验证失败时无 X11/XWayland 或可见 headless 回退，启动回调未执行及退出状态/日志。必要时以受控子进程观察 panic 和退出，避免触碰真实用户配置。
- 分别验证 compositor 断连、应用已启动后的错误、窗口/GPU 初始化、资源真实收尾；它们与初次 attach 失败分开报告。构建 feature、发行构件、动态链接/加载、不同发行版和其他平台各自验证。
- 当前仅完成 API 接线类型检查与静态源码分析；尚无真实 GUI、连接失败路径、发行构件或跨平台运行结论，G0 其余许可与平台门保持原状态。
