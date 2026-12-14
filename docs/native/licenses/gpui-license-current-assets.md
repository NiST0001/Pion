# 原生当前素材与字体：静态选择记录

背景重建后当前源码使用空 AssetSource 与原创程序化光潮背景；输入参考图仅供视觉参考，未保存或捆绑为产品素材；本机验证截图仅为临时证据，未调用生图或外部图片处理服务。旧几何装饰、合成 PNG 和 VT 样本的活动编译引用均已退出，历史素材原文件保源。背景绘制及当前通用元素/场景拆分复用 GPUI 内建软阴影，该次背景调整未增加字体或图片；依赖自身 shader 仍按原许可范围核查。下表保留旧快照盘点，机器可读选择见 [`native/licenses/assets-selection.json`](../../../native/licenses/assets-selection.json)，实际构件及全部依赖许可留 G7。详见 [背景重建记录](../../gpui-ui-background-reset.md)。此记录为技术盘点，非法律意见或发行批准。

## 当前输入框接线补充

本地输入框恢复现成 `gpui-base::Textarea` 与 Button，空 AssetSource、系统字体与零参考图捆绑保持。`native/gpui-wgpu/` 保存固定 `gpui-pre-wgpu 0.3.10` 发布源码和 Apache-2.0 正文，项目内仅补同 surface 的帧前/帧后合成与所属错误锁存，系统缓存保持原样；WGSL 原通知及下表 Microsoft Terminal MIT 来源继续保留。当前材质复用已有光追 shader，旧素材盘点仅守各自快照；本地 fork、恢复依赖、实际 target 与最终构件继续纳入 G7。源码职责与开发验证见[输入框接线](../gpui-glass-composer.md)。

### 用户指定的临时开发背景

用户指定的外部 PNG 通过忽略的本地 `backgroundImage` 配置读取，只用于当前本机 UI 预览；图片不进入 AssetSource、安装素材或源码内嵌，不上传或复制发布。具体来源身份和快照见[输入框接线](../gpui-glass-composer.md)。原文件权利及未来捆绑/发行选择仍单独准入，当前开发使用不构成发行素材签收。

### 本地视频与系统解码组件

视频帧同样只作显式本地背景/环境贴图；当前复用用户系统提供的 FFmpeg/ffprobe 可执行文件，路径仅本地配置，没有新增 Rust 解码依赖、上传媒体或捆绑 decoder。兼容性限实际已核 SDR 子集；若后续发行选择捆绑 helper，其精确版本、编译选项、许可正文/source/offer 与目标构件继续单独纳入 G7，当前开发调用保持技术验证范围。

## 旧快照资源接线

- `native/gpui/Cargo.toml` 固定 `gpui-base 0.8.1`、`gpui-pre` / `gpui-pre-platform 0.3.10`；当前 `Cargo.lock` 未列 `gpui-component` 或 `gpui-kit-assets`。此前 P0 图中 12 张附加图及其中四张 Segoe Fluent 来源标题栏图随该旧组件/资产包退出当前锁定图。旧探针与旧图仍留历史记录；构建输入归档、传递闭包、最终文件和源码包需 G7 再核。
- `main.rs` 选 Wayland 并显式 `.with_assets(())`；固定 GPUI `Application::with_platform` 默认也使用 `Arc::new(())`，该 `AssetSource` 的 `load` 返回 `None`、`list` 返回空。没有注册 Kit 默认资产或 `AllAssets`，无图标资源回退；这只约束 AssetSource，单独 `include_bytes!` 和依赖内嵌资源另列下表。
- 固定缓存 `gpui-base` 源码没有 SVG、PNG、TTF/OTF 文件，检索出的 `include_str!` 是测试/文档路径。GPUI Wayland `window.rs` 设置 app_id 与可选标题并处理 compositor controls；本应用 `WindowOptions` 未指定图标，Pion 原生 Shell 使用文本与程序化几何；`visual.rs` 向 `native/ui/src/decoration.rs` 传入颜色，几何本体维护于通用库。当前原生安装和候选布局未指定项目 Electron logo/icon；打包器允许显式提供 asset，人工输入及最终安装器仍须核验。窗口装饰及系统映射实机效果待验。
- `scripts/dev-native.mjs`、`native-launch.mjs` 和 `native-install.mjs` 允许继承 `FONTCONFIG_FILE/PATH`；它们是外部运行环境，按宿主字体数据库使用，界面与代码字体沿用本机配置。GPUI 的 SVG renderer 加载系统字体且可从 AssetSource 列出 `fonts/`；空 source 让后者为空。Linux 平台 `CosmicTextSystem::new("IBM Plex Sans")` 是家族名回退，使用主机系统数据库，并非文件随包。字体可用性与许可依各主机实际配置。P2 临时 Noto Color Emoji 来源及 OFL 证据见 [P2](../history/gpui-p2-ui-shell.md)，只覆盖当时隔离运行。
- 当前 GPUI 通过 [emoji.rs](../../../native/gpui/src/emoji.rs) 将 [Noto Color Emoji](../../../native/gpui/fonts/NotoColorEmoji.ttf) 及 [OFL-1.1 原文](../../../native/gpui/fonts/OFL.txt) 编入程序，设置 → 关于可展开全文。Copyright 2013 Google LLC。来自 Arch Linux `noto-fonts-emoji 1:20260924-1`，字体和许可按安装包原字节保留，摘要见选择账本。候选继续核对二进制、许可正文和清单；独立字体文件准入维持原范围。

## 旧快照实际和潜在活动输入

| 项 | 来源、许可及 notice | 修改和分发状态 |
| --- | --- | --- |
| `native/ui/src/decoration.rs` 几何、`surface.rs` 程序化渐变与 Shell 文字 | Pion 源码，项目 [`LICENSE`](../../../LICENSE) 及库内 [`LICENSE`](../../../native/ui/LICENSE) MIT；零图像文件。 | 原几何经 `visual.rs` 适配，新增玻璃面板仅显式使用；本轮仅源码拆分/静态复核，最终二进制待核。 |
| `fixtures/terminal-replay.vt` | 仓库内合成文本，项目 MIT；SHA-256 `b1da45f153189098b2626daab5e09bf4bbc00f27ba8d4beb07e237d28bb3f833`。 | `terminal_lab.rs` 编译期 `include_bytes!`；默认 Shell 也创建 TerminalLab，实际构件待核。 |
| `fixtures/controls-synthetic.png` | P2 称 16×12 合成图片，但未找到作者、生成过程或原始权利链；SHA-256 `b3bd4b344a10dc351ac42574129686d80bd013b0a0077a6aa52d1345f55531fe`。 | 原 `include_bytes!` 已移除；ControlsLab 通过 `control_fixture_pixels` 的原始公式生成 16×12 RGB 并在内存编码 PNG，不读取该历史文件。编码失败有明确占位。历史文件原样留存、无额外授权，候选门禁以原摘要拒绝，不纳入未经核准源发行包；最终构件待 G7。 |
| GPUI WGPU 的四个 WGSL | `gpui-pre-wgpu 0.3.10` 固定发布缓存，Zed 快照 `08cbb88a152c3751a43e853425a70e9f631a5918`；包声明 Apache-2.0，版权原文见 [`gpui-pre` LICENSE-APACHE](../../../native/licenses/rust/gpui-pre-0.3.10/LICENSE-APACHE)，其字节与本缓存包原文一致。`shaders.wgsl` 注明 contrast/gamma 改编自 [Microsoft Terminal 固定 dwrite.hlsl](https://github.com/microsoft/terminal/blob/1283c0f5b99a2961673249fa77c6b986efb5086c/src/renderer/atlas/dwrite.hlsl)，Microsoft Corporation，MIT；许可文本见 [`microsoft-terminal-MIT.txt`](../../../native/licenses/assets/microsoft-terminal-MIT.txt)。 | `wgpu_renderer.rs` 通过 `include_str!` 拼接 shared/storage、subpixel 及 WebGL 变体；上游 renderer 标记 gpui-pre 适配，Pion 未修改缓存。四文件摘要见 JSON；具体目标链接与实际分发、上游 MIT 原始许可文件及完整 notice 最终审核待 G7。WebGL 源码存在只说明潜在编译输入，实际运行路径另核。 |
| 用户附件、远程资源、生图预览 | 运行时用户或服务提供，非预置产品美术；其权利由具体来源决定。 | UI 按显式业务路径和原安全门处理；此处无统一再分发许可。 |

固定 GPUI 包示例图及 `cosmic-text` / `ttf-parser` 的测试字体详见 [P0 字体清单](gpui-p0-license-asset-audit.md)：测试或示例路径与产品内嵌分开；当前范围未给测试字体作正式捆绑选择。不同 feature、平台及将来依赖更新须重新核实。

## G7 阻塞与复核（继续有效）

1. 旧 PNG 的活动引用已移除并用原创算法替代，新增纯回归源码；核源码包及最终构件的排除结果仍待 G7。历史 PNG 若要单独分发仍须权利证据，门禁当前拒其原摘要以及所有未选定的独立 assets/fonts。
2. 核目标平台的完整解析/编译单元、build 脚本、源包、debug 与最终构件，核零旧图、零未批准字体和 logo；记录 shader 实际包含项及依赖 NOTICE。打包器接受调用者显式 asset，需审查最终 allowlist 和文件；无候选哈希或产物收据时保留未知。
3. 完成其余 Rust、Node、SDK、原生模块及系统组件许可与来源、签名和平台发行审查。系统字体渲染能力、CJK/emoji 和标题栏行为另行实机验收。

本许可盘点限静态源码、文档与缓存及普通文件摘要；原记录未运行测试、类型检查、构建、GUI、候选 hash、安装或网络服务。后续获准纯背景及场景/辉光启动修复的构建/窗口收据单列于背景记录，各守所属 hash；这些开发运行及连续柔光纠偏保持零新增捆绑素材，所属窗口截图仅为临时验证证据，发行素材与最终构件审查继续独立。
