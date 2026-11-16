# 原生开发 wrapper 与业务库

[`src/main.rs`](src/main.rs) 是 `pion-native-dev` 统一开发 wrapper，由 [`scripts/dev-native.mjs`](../../scripts/dev-native.mjs) 启动。当前 Linux Wayland 窗口调用 `glass_window::run_with_preferences`，GPUI 承载 `gpui-base::Textarea` 和按钮；背景与输入框底板复用 `raytrace::Renderer`，F12 在 GPUI 内容之后叠加。业务后端保持休眠，显式业务路径仍会校验。Node 诊断 sidecar、休眠业务 owner 及诊断/业务各自的实际关闭屏障继续保留。独立光追 bin 使用同一渲染器，入口及渲染细节见 [`../raytrace/README.md`](../raytrace/README.md)。

[`src/lib.rs`](src/lib.rs) 保留协议、所有权、业务纯数据模型与原生适配，包含会话和历史投影、主题、认证状态、终端状态、显示与停靠布局、剪贴板等模块；这些库的保留与当前窗口的业务绘制分开。`Cargo.toml` 同时依赖 [`raytrace`](../raytrace/Cargo.toml) 和纯计算库 [`ui`](../ui/README.md)，后者也由 raytrace 使用。

`src/composer_view.rs` 仅保存本地草稿，发送/上传保持关闭，输入框上方无状态提示或占位行；附件按钮通过 `src/system/file_picker.rs` 私有持真实系统选择请求并仅保存本地路径，实际 receiver 收口前保 owner/退出屏障。`src/controls/icons.rs` 统一纯白几何十字/发送箭头；稳定按钮槽的 `ButtonGeometry` 一次实测共用中心/姿态，图标、玻璃与柔光同源且命中框固定，实际 framebuffer/scale 保分数 DPI 对齐。`src/controls/` 复用纯 `ui::animation` 供悬浮、mouse-down/held/up/out 椭圆按压/恢复（X +6%/Y −18%）、几何居中十字与选择期双尺度轮廓柔光，减少动效/forced-colors 静态；`src/glass_window.rs` 按实际布局映射玻璃，借用 GPUI 的设备、队列和 target，不另建可见窗口。`../gpui-wgpu/` 保留固定上游与 Apache-2.0 来源，补同帧回调与 atlas 黑描边；设备与原窗口关闭屏障独立于业务 owner。细节及验证见[输入框接线](../../docs/native/gpui-glass-composer.md)。

`src/controls/scroll.rs` 提供可复用 `SmoothScrollHandle` 与精确输入分类；数值模型归纯 `ui::scroll`，原 ScrollHandle 继续持布局/scrollbar/reveal，内容子节点消费避免父 Div 双滚。当前 F12 六分类/Ramp 接相同数值模型与既有宿主帧回调，轮滚平滑、precise pixel/touch 直接；原 Textarea caret/IME 保持。光学引导残差降噪归 raytrace，共用 scratch 与原 HDR 历史，具体范围见光追说明。

背景图片沿 `background_image.rs` 解码，视频沿 `background_video.rs` 复用显式系统 FFmpeg/ffprobe，`video_clock.rs` 按真实 PTS 调度。图片与视频互斥、probe 跳过；视频限明确 SDR BT.709/sRGB、无旋转的本地 flat 容器，静音且只播一次。媒体沿有限后方平面供 cover 显示与真实光学命中共读，F12/输入框保持原组件；输入框布局度量 1.5 倍、正文/占位按实测编辑区保浅色细黑描边，按钮及其他控件文字保原样，辉光默认关闭；视频 source/sequence 与实际 helper/stdio/join 关闭屏障归所属窗口。

## 历史探针

[`src/bin/`](src/bin/) 的三个 P3 探针使用显式路径，属于各自限定范围的 headless 工具；运行需另行授权：

- [`p3-readonly-probe.rs`](src/bin/p3-readonly-probe.rs)：私有管道只读状态及可选会话发现，无 GUI 或 SDK 执行。
- [`p3-history-probe.rs`](src/bin/p3-history-probe.rs)：合成历史 fixture，经真实 G1 管道及只读历史读取器检查 `HistoryBrowser`；无 GUI、SDK 客户端、认证、模型或工具。
- [`p3-conversation-probe.rs`](src/bin/p3-conversation-probe.rs)：隔离交互 owner 与合成会话场景，使用单独准备的本地无认证 faux SDK runtime；无 GUI 或远端 provider。

探针范围和已有历史收据各自独立，详见 [原生文档索引](../../docs/native/README.md) 与 [背景记录](../../docs/gpui-ui-background-reset.md)。原生目录及 Cargo 边界见 [上级导航](../README.md)。
