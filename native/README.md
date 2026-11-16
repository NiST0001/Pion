# 原生模块导航

| 目录 | 职责 |
| --- | --- |
| [`ui/`](ui/README.md) | 纯 Rust 颜色、材质与场景计算；无 IO、定时器或 GPU。 |
| [`raytrace/`](raytrace/README.md) | Linux Wayland 窗口、GPU 混合渲染及同 surface F12 面板；独立 bin 与统一开发入口共用渲染器。 |
| [`gpui/`](gpui/README.md) | 统一开发 wrapper，以及保留的原生业务协议、owner、数据模型与适配。当前业务 UI 暂停。 |
| [`computer-use/`](computer-use/README.md) | 独立受控的 Linux Wayland 系统 helper，负责获准的捕获与显式输入路径；其权限和生命周期独立于光追窗口。 |
| [`licenses/`](licenses/README.md) | 原生依赖及素材许可来源、通知和审查账本归档；发行仍须核对实际构件。 |

依赖方向为 `gpui → raytrace → ui`；`gpui` 也直接依赖 `ui`。实际声明见各目录 `Cargo.toml`。统一入口 [`scripts/dev-native.mjs`](../scripts/dev-native.mjs) 调用 `gpui` wrapper；原 Node 诊断、业务 owner 和关闭屏障保留，当前窗口仅绘制背景与 F12。

## Cargo 边界

各 crate 的 manifest 独立维护，当前并无统一 workspace。`gpui/`、`raytrace/` 和 `computer-use/` 各有 `Cargo.lock`；`gpui/` 与 `raytrace/` 各有 `rust-toolchain.toml`。`ui/` 当前没有独立锁文件或 toolchain 文件，作为路径依赖参与调用方的解析。依赖和工具链按各自边界维护。

更多原生文档见 [原生文档索引](../docs/native/README.md)；光追背景历史及所属快照见 [背景记录](../docs/gpui-ui-background-reset.md)。
