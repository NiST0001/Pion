# GPUI 界面背景重建

## 当前源码范围

用户选择连同旧组件实现一并移除，从背景开始重建。`native/gpui/src/main.rs` 窗口只挂载 `background::Background`，调色板底色 `0x101d25`，以程序化流线、粒子和辉光构成光潮。旧侧栏、文本、按钮、边框和输入 UI 仍处于移除状态。热更新方案暂缓。

旧侧栏、聊天、输入框、工作台、picker、dialog、Markdown、终端绘制及其界面事件 controller 已物理删除。`native/ui/` 保留纯颜色与 RGB 材质数学、通用场景及可选 GPUI 背景绘制；旧按钮、面板、主题投影、装饰和 token 已删除。应用 `theme.rs` 保留主题 ID 与颜色纯数据，后续按背景优先逐项重新设计和接线。

认证、任务、子会话、系统 guard、VT、导航、命令、业务 transport 和 display 纯模型从视图拆出并保留于 lib；Node 后端、协议、SDK/profile 服务、纯探针和已有数据保留。Electron 对照界面及 Node 后端属于本轮范围外。

## 通用元素与场景重构

用户随后批准先建立基础元素与场景主类，主代理继续独立完成源码拆分。本轮仅源码、回归编写及静态复核，尚未运行新构建、测试、类型检查或 GUI；下方 GPU/帧节奏、截图与关闭收据限重构前所列 hash。

- `BackgroundScene` 持有设计尺寸、底色、稳定材质表、效果分组及缓存，`frame(seconds)` 接收宿主时间。
- `Appearance` 共享 RGB、覆盖、发光、柔化和亮芯参数；覆盖与发光独立，关闭发光保留曲线/粒子本体与雾覆盖。图层 opacity 为逐图元乘数。
- `CurveLayer` / `CurveTrack` 缓存几何、宽度剖面、法线及弧长；`ParticleSystem` 支持共享轨道和独立速度运动、循环寿命、闪烁及离焦。轨道通过不可变 Arc 实对象共享，重排图层保持粒子绑定。
- `FogLayer` 提供二维柔光团，`FogCloud` 按显式 seed、数量及噪声尺度一次构造云团；真实三维密度场与体积 shader 另行设计。`GlowSource` 独立管理光晕、亮芯与星芒。
- `TidalPreset` 只构造通用场景。`scene_background` / `SceneRenderer` 只消费场景，材质数量沿场景表建立，固定 soft shadow → bloom → detail 合成阶段和 GPUI 路径合批继续复用；剔除余量按实际光带范围计算。
- 宿主持有常驻 `Arc<BackgroundScene>`，保原时钟、可见性、偏好、诊断与双关闭屏障。无新增依赖、shader、图片、UI 控件或业务启动。

文件职责、组合示例与参数范围见 [库说明](../native/ui/README.md)；`examples/scene.rs` 为独立于光潮的纯组合样例。新增覆盖/发光分离、轨道身份与自定义组合回归，原光潮确定性、有限几何、循环与视口回归已迁移，均待运行。

## 光潮与宿主调度

用户此前反馈视觉差距和低帧后，已独立调整构图与绘制路径；当前 `native/ui/src/effects/tidal.rs` 的 `TidalPreset` 沿用该配方，采用卷浪、冠环、远弧、倒影和游丝五组连续 Bézier 光带，固定 seed 缓存 168 条流线的几何、法线、静态弧长和漂移方向，每条 128 段；3600 个粒子按弧长缓慢移动，区分细尘、失焦点和少量星芒。整条曲线先作仿射分布，再加小幅游丝，避开宽法向偏移在紧弯处产生尖点。局部灯位及不同亮段打散均匀成束感，冷青为主、暖金局部点亮。

流线周期约 54–124 秒，粒子约 170–360 秒，闪烁约 12–17 秒；循环端点渐隐。场景使用 1600×1000 设计空间，视口按高度等比缩放并右侧锚定；宽窗保留完整纵向构图，窄窗裁去左侧。

`glow.rs` 继续以线性 sRGB 相对亮度 Y 和归一化强度计算 alpha = √Y × strength，radius_scale = (0.55 + 1.45 × √Y) × √strength；黑色为零。绘制再沿该结果调节局部曝光、色彩及范围。GPUI 内建软阴影负责主灯位与失焦点，`mesh.rs` 直接提交三角形细带和二次曲线粒子，按色彩/alpha 合批，保留亚像素位置并统一 content mask 裁剪。全部 shadow 先于连续 path 批次，移除逐帧 Lyon 通用三角化及交错 shadow/path 的反复路径中间层切换。CPU 继续计算并上传顶点，GPU 执行栅格化、曲线覆盖和软阴影；无背景采样模糊、新增 shader、库内 GPU 读回、IO 或调度。

宿主 dev profile 选择性优化 `pion-ui`、`gpui-pre` 与 `gpui-pre-wgpu`，保留 dev debug assertions。`PION_NATIVE_BACKGROUND_DIAGNOSTICS=1` 输出当前 adapter/GpuSpecs，以及有界 Root render 间隔统计、逻辑尺寸、缩放和 active 状态；尺寸、焦点状态及已报告隐藏/静态切换时重置样本。该数据只描述 render 回调节奏，合成器实际呈现和 GPU timestamp 各自取证。

宿主以常驻 Arc 场景、真实 Instant、纯 Duration `MotionClock` 和窗口可见性订阅管理时间，仅可见、未减少动效且非 forced-colors 时请求帧。隐藏期间活动时间冻结；可见性回调及时记账，宿主 `set_reduce_motion` 刷新后以 render 观察为冻结边界。GUI 启动时显式设置 GPUI `App.reduce_motion`；开发变量 `PION_NATIVE_REDUCED_MOTION` 与 `PION_NATIVE_FORCED_COLORS` 仅接受 `0` 或 `1`，缺省关闭，空值及其他值拒绝，`dev-native.mjs` 额外透传这两项及背景诊断开关，三项使用相同严格布尔解析。`--probe-only` 沿原无界面入口，忽略三项界面开发开关。减少动效显示静态完整光潮，forced-colors 显示黑色实底。固定 GPUI 尚未查到平台自动提供减少动效偏好；Wayland 可见性依赖 xdg-shell v6 Suspended 报告，合成器未报告时仍为 Visible，实际遮挡与性能需平台验收。

## 启动和收尾

诊断 Node sidecar 继续握手并关闭；业务 owner 保持休眠。业务路径与 `--interactive` 参数继续验证，终端日志明确业务 UI 暂停。启动流程无 `owner.connect` 或 SDK、认证、PTY、业务文件、模型的隐式启动。诊断 shutdown 与 owner `finish_blocking` 双屏障保留，JPEG 私有 worker 早期分派保留。

## 素材与证据

旧几何、PNG、VT 的编译引用已退出，历史素材原文件保源；截图仅作视觉参考，光潮为原创程序化绘制；参考图未保存或捆绑为产品素材，未调用生图或外部图片处理服务。本轮复用 GPUI 内建软阴影，无新增图片、字体、依赖、背景模糊滤镜或 shader。原许可和发行门继续有效；依赖自身 shader 与最终构件仍须审查。Rust 机器 ledger 的旧 hash 保留为原快照证据；前轮本地 crate 拆分保留，本轮重绘沿用原依赖边。

P2–P7、旧集中验证及实际进程和 GUI 收据均仅覆盖各自旧快照。旧 UI 功能的实现及验收须在重建后逐项重新接回与验收，原认证、模型、费用、平台及发行门继续独立。前两版的静态复核保原范围；随后用户批准的离线构建、定向回归、纯背景窗口、GPU/帧节奏与截图收据保留如下。此次通用场景重构暂限静态复核，旧收据继续限定原快照。

## 本机定向收据（2026-11-14）

以下记录覆盖通用场景拆分前的合批版本，原错误、尺寸与 hash 保留。

- 无安装、联网、Agent、模型或 PTY。使用现有 Cargo/Rust 缓存，`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 成功；`cargo test --offline --locked --manifest-path native/gpui/Cargo.toml -p pion-ui --lib` 13 项、`--bin pion-native-dev background::tests` 1 项，以及 `node --test tests/native/native-background-source.test.mjs` 3 项通过。源码回归守背景唯一 Render、无业务接线、直接路径绘制和双关闭屏障。现有未使用代码 warning 保留；全量 types/测试未执行。
- 实际适配器：NVIDIA GeForce RTX 5090 / Vulkan，`is_software_emulated:false`，驱动 `620.70.06`。本机 Wayland/niri、缩放 1，输出当前 180 Hz。CPU 仍承担动态顶点更新；标准窗口短采样的进程 CPU 约 94%（单核口径），本轮未消除这部分开销。

| 场景 | Root render 节奏 | 帧间隔 p95 | 范围 |
| --- | --- | --- | --- |
| 原实现，1714×1382 | 约 4.7–4.8 Hz | 约 215–220 ms | 开发构建未优化、逐帧通用三角化；早期 `ps` CPU 约 99% |
| 合批版旧快照，1714×1382 | 54.3–59.9 Hz | 18.26–22.43 ms | 三个完整 active 样本窗 |
| 合批版旧快照，1584×993 | 55.7–60.7 Hz | 18.42–22.20 ms | 两个完整 active 样本窗 |
| 合批版旧快照，2716×1364 | 62.7 Hz | 20.04 ms | 一个完整 active 样本窗；其余采样期间发生焦点变化，未归入稳定结果 |

这些是短时开发窗口数据；未取 GPU timestamp 或 present trace。窗口被遮挡/失焦后部分记录约 1 Hz，保原样留存，前台表格分开记账；该观察只说明本机回调降频，完整 Suspended/暂停恢复矩阵仍待验。

- 实际检查了标准、宽窗及窄窗截图；请求窄宽 640 时窗口最小尺寸约束给出实际 720×900，按该实际尺寸记账。截图内缩窗口边缘 24 像素，仅作临时验证证据，无剪贴板写入或产品素材接入。减少动效、forced-colors 两次独立启动，各取两帧 PNG，所属模式两帧摘要一致；forced-colors 目视为黑色实底。外观仍待用户确认，高 DPI、其他设备/平台及长期性能继续独立。
- 各次所属窗口均以正常 close 收尾，启动器退出 0，日志确认 `sidecar stopped; process exit and stdout close observed`。最终尺寸窗口为 PID 2496339 / window 668，静态与黑底分别为 PID 2500211 / window 671、PID 2500411 / window 672。业务 owner 维持休眠。
- 中间渐变接线曾因 `Rgba` 未显式转 `LinearColorStop` 构建失败，补 `linear_color_stop` 后成功；失败日志保留。一次长时聚焦检查因焦点变化结束，该窗口正常关闭，已产生的三个 active 样本单列。GDB 附加被系统 ptrace 策略拒绝，未提权、未取得 CPU 调用栈，相关采样未用于性能表。

临时证据位于 `/tmp/pion-tidal-*`：`baseline-gui.log`、`mesh-v2-build.log`（中间失败）、`final-build.log`、`final-ui-tests.log`、`final-host-tests.log`、`final-gui.log`、`final-layout-gui.log`、`final-layout-samples.json`、`final-{standard,wide,narrow}.png`、`final-{reduced,forced}-{a,b}.png` 与各退出记录。`gdb.log` 保留附加失败。首版截图因窗口边缘混入已废弃，基线性能依原日志。

该次开发二进制 SHA-256：`9d0843d90cb6a44c3c3d5b7d3468b4677322eba899b5ec67beeed8a038d34cf8`。关键源码快照：

- `native/ui/src/background.rs`：`e12ceacec720dc0ffdfdaaf4dc812f044dd7deddc1d82ca90e24bc66321d6d4c`
- `native/ui/src/effects/tidal.rs`：`a36b46b2aa6f7219c648d6fa3e5f7287d211ac17bbd86d75aed987db11a1bf51`
- `native/ui/src/mesh.rs`：`4f7d4bc8e220166361e4d3d6b0b37460ccc1c384758a6ede4d977db69de7275d`

构建、短采样及当前截图仅覆盖上述快照；视觉签收、完整平台矩阵和发行许可继续分开跟踪。
