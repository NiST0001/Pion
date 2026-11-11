# GPUI P0：Wayland-only 依赖初查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

状态：固定源码及发布清单的静态调查，候选路线待解析、构建与实机验证。首轮 Linux 目标为原生 Wayland；Windows 适配按迁移计划独立推进。

## 固定候选的依赖边

以下观察限定于 GPUI Kit `0.8.1` 和 GPUI pre `0.3.10`。上游组件包的版本要求及全部传递依赖仍需实际 lockfile 固定；同名 crate 的不同包身份和版本不可直接视为兼容。

| 入口 | 已检查的声明 | 迁移含义 |
| --- | --- | --- |
| [`gpui-kit 0.8.1`](https://docs.rs/crate/gpui-kit/0.8.1/source/Cargo.toml) | 桌面依赖 `gpui-pre-platform =0.3.10`，显式启用 `font-kit`、`x11`、`wayland`、`runtime_shaders`。 | 关闭 kit 的默认 features 仍保留该平台依赖边及其 X11 feature。Cargo 的 [feature 合并规则](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)要求核查全部依赖边。 |
| [`gpui-component 0.8.1`](https://docs.rs/crate/gpui-component/0.8.1/source/Cargo.toml) | 普通依赖包含 `gpui-pre`、`gpui-base` 和 `gpui-kit-assets`，直接声明中无 platform 或 WebView；使用 `gpui-pre` 默认 features。 | 可作为绕开 kit façade 的候选，component 自带的 assets 仍需纳入依赖及许可审查。实际完整依赖图待解析。 |
| [`gpui-base 0.8.1`](https://docs.rs/crate/gpui-base/0.8.1/source/Cargo.toml) | 普通依赖含默认 features 的 `gpui-pre`；platform 为开发依赖。 | 发布图和测试图分别审查，核心 crate feature 仍需核查。 |
| [`gpui-pre 0.3.10`](https://docs.rs/crate/gpui-pre/0.3.10/source/Cargo.toml) | 默认包含 `font-kit`、`wayland`、`x11`、`windows-manifest`；核心 `x11` feature 转发 `scap?/x11`。 | 核心 feature 被启用本身尚未证明 Linux X11 平台后端进入构件；另行追踪可选 screen-capture 与其他传递边。 |
| [`gpui-pre-platform 0.3.10`](https://docs.rs/crate/gpui-pre-platform/0.3.10/source/Cargo.toml)、[`gpui-pre-linux 0.3.10`](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/Cargo.toml) | platform 的 `wayland`/`x11` 分别转发到 Linux 后端；后者的 X11 分支涉及 `x11rb`、`xim` 等。 | 应在实际解析图中独立核实平台 features、X11 分支和其他来源的系统库。 |
| [`gpui-shell`](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/crates/shell/Cargo.toml)、[`gpui-webview`](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/crates/webview/Cargo.toml) | shell 默认 feature 含 webview；webview 依赖 Wry。 | 排除网页容器路线；workspace 中存在 crate 与它实际进入应用依赖图分开判断。 |

Kit 对应的[固定源码工作区](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/Cargo.toml)列出 GPUI pre 快照和 workspace features；发布包清单展开了 workspace 继承。

## 运行选择的静态线索

[`select_backend`](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/linux/display_connection.rs) 在允许且相应环境变量存在时优先 Wayland，再考虑 X11；[`current_platform`](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/linux.rs) 的默认模式还允许 headless。[平台连接代码](https://docs.rs/crate/gpui-pre-linux/0.3.10/source/src/linux/platform.rs)对选中后连接失败使用 panic；这些静态线索仍需结合实际应用接线和真实环境验证。Pion 要求连接失败给出清晰错误并退出相应流程，禁止自动转到 X11/XWayland。

## 待验证候选

1. **优先研究 component/base + 自行接入 Wayland 平台**：避开 kit façade 的平台边，直接声明仅需的 platform feature，按公开组件复用按钮、输入、选择器和 Dock。组件对核心 crate 的默认 feature 仍需单独审查；初始化、API 兼容、完整依赖图及运行待验证。
2. **经审查的补丁或 fork**：逐条调整实际图中启用核心默认 feature 或平台 X11 的边，审查上游许可、维护和升级成本。仅在明确选择后引入，实际兼容性待验证。
3. **GPUI core + Wayland 平台**：自行实现或移植所需组件。依赖可能更少，但输入、焦点、无障碍、Dock 和主题的实现工作量更高；完整图和体验同样待验证。

候选原型宜先覆盖窗口、文本、按钮、输入框、选择器、弹窗、焦点和基本分栏，再按 [P0 基线](gpui-p0-baseline.md) 单独验收 IME、跨块选区、阅读和终端。方案尚未选定，G0 保持待完成。

## 证据与后续门

- 静态检查发布清单、固定提交和 Cargo feature 规则，区分核心 feature、Linux 后端、测试依赖和运行选择。
- 固定工具链和候选 lockfile 后，在获准范围内检查实际 Cargo 解析图；分别反查 X11、Wayland、Wry/WebKit 等节点及其启用来源。离线缓存缺失时记录未解析状态。
- 构建和最终包逐项检查原生库、资源及链接，运行时在获准的真实 Wayland 环境验证成功、失败和无回退路径；Windows 单独验收。
- 本次未执行 Cargo 解析、测试、类型检查、构建、安装或 GUI；尚无实际兼容、完整许可或零 WebView 构件结论。
