# 原生模块导航

> GPUI 与 probe 共用用户确认性能达标的唯一 Screen 玻璃。原 SDF／L4 法线乘有界虚拟厚度作单次 UV／RGB 偏移，透射沿低／中／高4／8／16 tap正权mip Frost，零模糊精确旁路；反射沿背景屏幕近似与有限 UI 灯形状屏幕光瓣，保实际灯面 Z、接收朝向和 clip 距离。直视灯在玻璃滤镜之后、文字与 F12 之前沿原覆盖合成，输入／IME、guide、预算和 owner 保持。旧物理参考、采样档位、Post 与灯缓存退出，详见[唯一 Screen 记录](../docs/native/history/gpui-screen-space-glass.md)。无全屏 Bloom、跨帧玻璃历史或预热。

| 目录 | 职责 |
| --- | --- |
| [`ui/`](ui/README.md) | 纯 Rust 颜色、材质与场景计算；无 IO、定时器或 GPU。 |
| [`raytrace/`](raytrace/README.md) | GPUI 的 GPU 混合渲染库、参数定义与离屏验证。 |
| [`files/`](files/README.md) | 独立 Rust 文件核心：目录浏览、文件任务、桌面位置、回收站、预览和收藏。 |
| [`gpui/`](gpui/README.md) | 唯一桌面前端、共享光追材质宿主和私有业务协议；日常启动需要 Node 业务 sidecar，显式诊断预览不接业务。 |
| [`gpui-wgpu/`](gpui-wgpu/README.md) | 受维护的 GPUI wgpu 后端补丁，在同一 surface 的 GPUI 绘制链中合成光追材质。 |
| [`gpui-linux/`](gpui-linux/README.md) | 随 `gpui` 锁定的 Linux 平台补丁；维护 Wayland 输入适配及原上游许可。 |
| [`naga/`](naga/PION.md) | GPUI 和渲染库共用的锁定着色器编译器；维护 Vulkan 缓冲区与局部值的类型布局。 |
| [`licenses/`](licenses/README.md) | 原生依赖及素材许可来源、通知和审查账本归档；发行仍须核对实际构件。 |

依赖方向为 `gpui → raytrace → ui`；`gpui` 与 `gpui-wgpu` 也直接依赖 `ui`，共同使用纯数值的局部重放 atlas 布局与预算。实际声明见各目录 `Cargo.toml`。统一入口 [`scripts/dev-native.mjs`](../scripts/dev-native.mjs) 调用 `gpui` wrapper；原 Node 诊断、业务 owner 和关闭屏障保留，当前窗口绘制背景、玻璃输入框/附件/侧栏/顶栏与 F12；纯动效归 `ui::animation`，GPUI `controls/` 与 `system/` 分持控件适配和仅本地文件选择请求，局部 UI 发光沿 `raytrace::ui_material` 进入确定性有限灯反射；GPUI 提供现成输入/IME，光追沿同一设备和 surface 合成。详见[输入框接线](../docs/native/gpui-glass-composer.md)。

ComputerUse 的 helper、Bridge、runtime 与维护入口已退出，无 `optionalCuaMCP` 替代；旧资料及许可保持原样，见[历史实施说明](../docs/computer-use-implementation.md)。模型／工具 deny、plan、ceiling、trust、第四权限 pipe 及真实未收口资源的原 owner 保留。媒体 Store／协议／草稿／Rust UI 余链退出旧项数、单份／组合与预览软件小门，G1 1 MiB 帧、helper BE-u32 和实际 codec 支持范围保持；512 仅为缩略图生成目标。A–F全部103个审查分组的源码删除／具体保留依据见[清理实账](../docs/native/audits/defensive-measures/cleanup-status.md)，103为组织口径。固定120秒确认、8calls/5分钟codemode host门退出；用户明确的并发／轮次／结果／期限照常执行。冷目录仅读实际SDK公开metadata，无认证/runtime启动或精确hash/version前置。

当前外观与帧图像准入见[渲染说明](raytrace/README.md)；1 GiB 图像及 16 MiB atlas 软件拒门已移除，设备尺寸、checked 算术与 256 描述符固定 ABI 保留。可选resolve cache的32MiB及instances的256MiB软件门也已退出，主渲染／缓存沿实际分配和设备limits执行。历史 GPU 测量、预览与实际硬件证据按快照另记于[输入框接线](../docs/native/gpui-glass-composer.md)。

## Cargo 边界

各 crate 的 manifest 独立维护，当前并无统一 workspace。`files/`、`gpui/` 和 `raytrace/` 各有 `Cargo.lock`；`gpui/` 与 `raytrace/` 各有 `rust-toolchain.toml`。`ui/` 当前没有独立锁文件或 toolchain 文件，作为路径依赖参与调用方的解析。依赖和工具链按各自边界维护。`gpui-wgpu/` 和 `gpui-linux/` 作为 `gpui` 的固定版本路径补丁沿其锁文件解析，保留上游许可与来源。

普通交互会话先读最近一页，随后补齐关联、索引和进入阅读范围的历史。当前分段读取与锚点规则见[布局、历史与阅读](../docs/feature-contracts.md#布局历史与阅读)。早期实现见[Pi 当前上下文首显](../docs/native/history/gpui-pi-context-first-history.md)；编辑器作用域、旧传输收口和异步关闭见[大会话切换与打开](../docs/native/history/gpui-large-history-switch-performance.md)。物理G1帧保1MiB；长逻辑response/event按真实JSON编码chunk，逐块等实际write callback，history baseline仅末块written后复用；私有大文本输入沿既有textTransfer，其他request沿原方法。命令intent/callback按根ticket分持，同target实际writer仍核。当前限定验证与最终总批／构件分层见[完整验证](../docs/native/audits/defensive-measures/complete-validation.md)；真实窗口／SDK/Auth／费用和迁移G4–G7独立验收。

聊天的实测玻璃、裁剪和预绘制帧发布集中在 [`gpui/src/chat_view/glass_frame.rs`](gpui/src/chat_view/glass_frame.rs)，由 `chat_view` 复用于气泡、历史跳转短条与浮层。历史行 Entity 与元素生命周期归 [`history_rows.rs`](gpui/src/chat_view/history_rows.rs)，实高缓存、锚点及预热几何归其 [`measurements.rs`](gpui/src/chat_view/measurements.rs) 子模块；设置下拉接线归 [`settings/panel_style/picker.rs`](gpui/src/settings/panel_style/picker.rs)，继续使用现成 Select／Popup。

当前应用源码按功能归组：`gpui/src/settings/` 持模型、认证、能力、用量及插件页，`workbench/` 持 Git、会话、任务与验证，`layout/` 持显示和 Dock，`terminal/` 持终端状态，`system/` 持系统回执和文件选择。物理文件省去阶段前缀，库导出和协议身份保持兼容。

[GPUI 源码组织](gpui/README.md#当前源码组织)列出窗口、聊天、侧栏、草稿与设置的入口；原状态仍由各根模块持有。[Node 宿主](../src/host/README.md)组合历史与媒体请求，`main/agent/agent-bridge/` 分持投影、来源、运行事件、命令、检查点、会话文件事务与生成图交接；PTY 共用 `host/native/system/node-pty-loader.mjs`，脚本仅持准备与 CLI。此前实现和验证见[结构与复用收敛](../docs/native/history/gpui-structure-reuse-cleanup.md)。

开发、退役与交付边界见 [GPUI 切换台账](../docs/native/gpui-transition-ledger.md)；更多原生文档见 [原生文档索引](../docs/native/README.md)；光追背景历史及所属快照见 [背景记录](../docs/gpui-ui-background-reset.md)。
