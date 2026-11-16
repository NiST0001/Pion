# 原生开发 wrapper 与业务库

[`src/main.rs`](src/main.rs) 是 `pion-native-dev` 统一开发 wrapper，由 [`scripts/dev-native.mjs`](../../scripts/dev-native.mjs) 启动。当前 Linux Wayland 窗口调用 `raytrace::window::run_with_preferences`，绘制背景和 F12；业务 UI 暂停，显式业务路径仍会校验。Node 诊断 sidecar、休眠业务 owner 及诊断/业务各自的实际关闭屏障继续保留。独立光追 bin 使用同一渲染器，入口及渲染细节见 [`../raytrace/README.md`](../raytrace/README.md)。

[`src/lib.rs`](src/lib.rs) 保留协议、所有权、业务纯数据模型与原生适配，包含会话和历史投影、主题、认证状态、终端状态、显示与停靠布局、剪贴板等模块；这些库的保留与当前窗口的业务绘制分开。`Cargo.toml` 同时依赖 [`raytrace`](../raytrace/Cargo.toml) 和纯计算库 [`ui`](../ui/README.md)，后者也由 raytrace 使用。

## 历史探针

[`src/bin/`](src/bin/) 的三个 P3 探针使用显式路径，属于各自限定范围的 headless 工具；运行需另行授权：

- [`p3-readonly-probe.rs`](src/bin/p3-readonly-probe.rs)：私有管道只读状态及可选会话发现，无 GUI 或 SDK 执行。
- [`p3-history-probe.rs`](src/bin/p3-history-probe.rs)：合成历史 fixture，经真实 G1 管道及只读历史读取器检查 `HistoryBrowser`；无 GUI、SDK 客户端、认证、模型或工具。
- [`p3-conversation-probe.rs`](src/bin/p3-conversation-probe.rs)：隔离交互 owner 与合成会话场景，使用单独准备的本地无认证 faux SDK runtime；无 GUI 或远端 provider。

探针范围和已有历史收据各自独立，详见 [原生文档索引](../../docs/native/README.md) 与 [背景记录](../../docs/gpui-ui-background-reset.md)。原生目录及 Cargo 边界见 [上级导航](../README.md)。
