# 原生模块导航

> GPUI、独立窗口及 probe 共用用户确认性能达标的唯一 Screen 玻璃。原 SDF／L4 法线乘有界虚拟厚度作单次 UV／RGB 偏移，透射沿原四采样正权 mip Frost，零模糊精确旁路；反射沿背景屏幕近似与有限 UI 灯形状屏幕光瓣，保实际灯面 Z、接收朝向和 clip 距离。直视灯在玻璃滤镜之后、文字与 F12 之前沿原覆盖合成，输入／IME、guide、预算和 owner 保持。旧物理参考、采样档位、Post 与灯缓存退出，详见[唯一 Screen 记录](../docs/native/history/gpui-screen-space-glass.md)。无全屏 Bloom、跨帧玻璃历史或预热。

| 目录 | 职责 |
| --- | --- |
| [`ui/`](ui/README.md) | 纯 Rust 颜色、材质与场景计算；无 IO、定时器或 GPU。 |
| [`raytrace/`](raytrace/README.md) | Linux Wayland 窗口、GPU 混合渲染及同 surface F12 面板；独立 bin 与统一开发入口共用渲染器。 |
| [`gpui/`](gpui/README.md) | 唯一桌面前端、共享光追材质宿主和私有业务协议；日常启动需要 Node 业务 sidecar，显式诊断预览不接业务。 |
| [`gpui-wgpu/`](gpui-wgpu/README.md) | 受维护的 GPUI wgpu 后端补丁，在同一 surface 的 GPUI 绘制前后合成光追材质与 F12。 |
| [`gpui-linux/`](gpui-linux/README.md) | 随 `gpui` 锁定的 Linux 平台补丁；维护 Wayland 输入适配及原上游许可。 |
| [`naga/`](naga/PION.md) | GPUI 和独立渲染器共用的锁定着色器编译器；维护 Vulkan 缓冲区与局部值的类型布局。 |
| [`computer-use/`](computer-use/README.md) | 独立受控的 Linux Wayland 系统 helper，负责获准的捕获与显式输入路径；其权限和生命周期独立于光追窗口。 |
| [`licenses/`](licenses/README.md) | 原生依赖及素材许可来源、通知和审查账本归档；发行仍须核对实际构件。 |

依赖方向为 `gpui → raytrace → ui`；`gpui` 与 `gpui-wgpu` 也直接依赖 `ui`，共同使用纯数值的局部重放 atlas 布局与预算。实际声明见各目录 `Cargo.toml`。统一入口 [`scripts/dev-native.mjs`](../scripts/dev-native.mjs) 调用 `gpui` wrapper；原 Node 诊断、业务 owner 和关闭屏障保留，当前窗口绘制背景、玻璃输入框/附件/侧栏/顶栏与 F12；纯动效归 `ui::animation`，GPUI `controls/` 与 `system/` 分持控件适配和仅本地文件选择请求，局部 UI 发光沿 `raytrace::ui_material` 进入确定性有限灯反射；GPUI 提供现成输入/IME，光追沿同一设备和 surface 合成。详见[输入框接线](../docs/native/gpui-glass-composer.md)。

当前外观与帧图像准入见[渲染说明](raytrace/README.md)；历史 GPU 测量、预览与实际硬件证据按快照另记于[输入框接线](../docs/native/gpui-glass-composer.md)。

## Cargo 边界

各 crate 的 manifest 独立维护，当前并无统一 workspace。`gpui/`、`raytrace/` 和 `computer-use/` 各有 `Cargo.lock`；`gpui/` 与 `raytrace/` 各有 `rust-toolchain.toml`。`ui/` 当前没有独立锁文件或 toolchain 文件，作为路径依赖参与调用方的解析。依赖和工具链按各自边界维护。`gpui-wgpu/` 和 `gpui-linux/` 作为 `gpui` 的固定版本路径补丁沿其锁文件解析，保留上游许可与来源。

普通交互会话先显示 Pi 当前上下文的单帧尾窗，原 GPUI 后台执行器经 guardian 补齐完整分支；完整缓存、索引、图片和未读进度在根传输终点原子采用。接线与验证见[Pi 当前上下文首显](../docs/native/history/gpui-pi-context-first-history.md)；编辑器作用域、旧传输收口和异步关闭见[大会话切换与打开](../docs/native/history/gpui-large-history-switch-performance.md)。实际窗口耗时仍单独验收。

聊天的实测玻璃、裁剪和预绘制帧发布集中在 [`gpui/src/chat_view/glass_frame.rs`](gpui/src/chat_view/glass_frame.rs)，由 `chat_view` 复用于气泡、历史跳转短条与浮层。历史行 Entity 与元素生命周期归 [`history_rows.rs`](gpui/src/chat_view/history_rows.rs)，实高缓存、锚点及预热几何归其 [`measurements.rs`](gpui/src/chat_view/measurements.rs) 子模块；设置下拉接线归 [`settings/panel_style/picker.rs`](gpui/src/settings/panel_style/picker.rs)，继续使用现成 Select／Popup。

当前应用源码按功能归组：`gpui/src/settings/` 持模型、认证、能力、用量及插件页，`workbench/` 持 Git、会话、任务与验证，`layout/` 持显示和 Dock，`terminal/` 持终端状态，`system/` 持系统回执和文件选择。物理文件省去阶段前缀，库导出和协议身份保持兼容。

`glass_window/` 分持帧接线、宿主时钟、重放布局与根绘制；`backend_workspace/` 分持聊天投影、队列操作、媒体和 owner pump，原 owner 留在各根模块。Node 的 `main/agent/agent-bridge/` 分持显示／历史／会话投影、来源、命令与检查点；PTY 共用 `host/native/system/node-pty-loader.mjs`，脚本仅持准备与 CLI。实现和验证见[结构与复用收敛](../docs/native/history/gpui-structure-reuse-cleanup.md)。

开发、退役与交付边界见 [GPUI 切换台账](../docs/native/gpui-transition-ledger.md)；更多原生文档见 [原生文档索引](../docs/native/README.md)；光追背景历史及所属快照见 [背景记录](../docs/gpui-ui-background-reset.md)。
