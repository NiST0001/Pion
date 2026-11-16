# GPUI 本地输入框与共享光追玻璃

## 当前范围

统一入口仍为 `scripts/dev-native.mjs` → `native/gpui`。GPUI 管理一个 Wayland 窗口，`composer_view.rs` 复用固定版本 `gpui-base` 的 `Textarea`、编辑状态和 Button，提供底部胶囊、加号、分隔线和暖金发送按钮。草稿仅存内存；Enter 与发送保持本地禁用并保留正文，输入框上方状态提示及占位行退出，发送与异常仅保必要的固定诊断日志；Shift+Enter 沿现成组件换行，IME 标记态拒本地提交；附件按钮经明确点击打开真实系统文件选择器，仅在内存保存本地路径结果。参考图仅供视觉参考，无图片或字体捆绑。

曝光默认 EV 0、反射边宽默认 0.005、辉光默认关闭；启动与 F12 恢复默认同源。输入框通过共享布局尺度放大 1.5 倍：最大宽 1710、最小高 102、正文 24、按钮 57/66，外围 24px 边距保原，窄窗沿可用宽度收拢；原 Textarea Entity 与 IME 坐标随真实布局保留。

Agent、认证、模型、附件字节读取/准备、发送、上传、PTY 和业务派发继续关闭。显式路径校验、Node 诊断 sidecar、休眠业务 owner 及各自关闭屏障保留，probe 路径保持无图形初始化。

## 材质与帧所有权

- `native/gpui/src/glass_window.rs` 注册实际窗口 handle，借用 GPUI 的 adapter、device、queue 和真实 target。
- `native/gpui-wgpu/` 为固定上游的项目内后端补丁：Underlay → GPUI scene（Load）→ Overlay → 原 GPUI present。未注册窗口和 headless 保原 Clear；逐帧无 CPU 图像读回或第二个可见窗口。
- Underlay 复用 `raytrace::Renderer::new_shared/render_into` 的背景、雾、BVH、折射、Fresnel/GGX 反射、全反射、Beer 吸收、模糊与显示管线。GPUI 的文字、光标和图标在该材质上方，隔离 HDR 历史与 Bloom。
- `glass_surface::GlassSurface` 依据 GPUI prepaint 得到的实际矩形和逻辑视口映射到原相机；Scene 同步当前、rest、baseline 玻璃并 refit BVH。相同布局保历史，布局变化只使玻璃几何失效。厚度和光学参数沿现有实现，边宽按实际圆角夹取。
- 输入框 ID 3000 与圆形附件 ID 3001 共用真实玻璃材质。按钮体积固定在输入框前方，背面 Z=0.325、正面 Z=0.475，与输入框正面 Z=0.295 分离；屏幕 XY 可重叠。最近命中和 ROI 合并覆盖两者，实际 BVH 索引由 CPU 写入 uniform，路径内无全场枚举。相交体积、任意多实例及逐实例参数继续另行扩展。
- Overlay 复用现有 F12 Panel 的绘制与交互，在 GPUI 文字之后绘制。F12 打开时禁用输入和按钮并保留 Entity/草稿；关闭恢复编辑。场景物体拖动仅保留独立 Lab 路径，输入框的形状和位置归 UI 布局。
- 重绘沿 GPUI frame callback；失焦、隐藏、暂停、减少动效和 forced-colors 冻结背景。forced-colors 使用黑底与高对比文字；输入组件保其自身光标和编辑生命周期。

## 可复用附件控件与发光

`native/ui/src/animation.rs` 提供无 IO/timer/GPU 的 `ScalarTransition`、`ButtonMotion`；宿主供活动秒数，重复目标保当前进度。`native/gpui/src/controls/` 持 GPUI 时钟适配与几何十字，`system/file_picker.rs` 单独持真实请求。`controls/icons.rs` 共用纯白几何十字和上箭头，发送图标退出字体基线与原深色前景。附件以固定按钮槽的一次 prepaint 生成 `ButtonGeometry`，同一中心/姿态供玻璃、图标和发光；先旋转后 XY 缩放，命中框保持固定，避开 hover 随变形反复进出。光源沿原 64 B uniform 的 `indices.yz` 传相同 scale；逻辑视口从实际 framebuffer/scale 取得，避免分数 DPI 取整偏移。原 Button 及其键盘焦点样式保留，普通圆圈描边退出。

悬浮轻放大并旋转 90°；鼠标按下即开始压缩，按住保持，松开/移出后恢复。点击路径首帧保持非零压缩约 80ms，再约 220ms 恢复，形变为 X +6%、Y −18%；失焦、隐藏或打开面板取消按压捕获，真实选择态保持。真实 picker pending 时保持发光，13/19 Hz 小幅叠加扰动总幅度至多约 3%。选择或取消回执才结束选择态，淡出回静态；隐藏与未知回执冻结时钟，选择器 pending 时可在可见但失焦的父窗口继续反馈，背景仍沿原失焦冻结。reduced-motion 保静态选择亮度，forced-colors 关闭发光/形变/抖动。事件及单个 GPUI frame callback 使用 `window.refresh()` 使 Root/Composer 缓存同帧失效，静态后停止请求动效帧；无新 timer/线程。

`Renderer::set_ui_materials(UiMaterialSnapshot)` 接收同一实测布局与动效快照。`ui_material.rs/.wgsl` 复用一个 64 B uniform（binding 15，含真实按钮 primitive index）；原主 uniform 176 B、BVH 节点 48 B 保持，primitive/node buffer 预留 1/2 个槽供拓扑变化，动画只 refit/upload。十字发光是 Z=0.495 的有限局部平面，按两矩形并集的有符号轮廓距离形成双尺度亮核心与宽尾：核心/宽尾 sigma 分别为图标边长的 0.055/0.15 倍，支持范围为 4 倍宽尾 sigma，kernel 权重为 2.2/0.65；功率 1.8 时边缘峰值为 5.13 linear。size 36 时 sigma 为 1.98/5.4px，支持范围 21.6px，为旧 6.48px 的 3.33 倍。保持中性白与纯白图标，旧四向长束和平灰覆盖退出。直视 seed 和各次级射线共用同一函数，真实交面且位于最近实体之前才贡献 radiance。原 Fresnel/GGX/Snell/TIR/Beer/RR 保留；任一 UI 玻璃的真实反射均归反射历史，零功率和移除末个屏内控件会清旧光。局部发光独立于默认关闭的全局 Bloom；源雾照明、体积相交与完整性能仍待扩展/验收。

选择器仅明确点击派发 GPUI `prompt_for_paths`，构造/状态读取无 OS 操作。只存路径 metadata，无正文读取、SDK、附件 prepare 或外发；取消保原草稿/IME，完成保当前焦点。原 request/token/receiver 由窗口共享 owner 私有持有，重复和迟到操作拒绝；选中/取消正面回执才释放槽，通道/服务错误保 unknown 且无自动重试。普通窗口 close 在原选择器持槽时拒绝；App quit 在 GPUI 清窗及限时 shutdown 前通过原 foreground executor 同步等原 receiver，未知保原 App/窗口/请求，随后才执行原 GPU/Node 关闭屏障。实际 Portal、选择/取消、焦点与退出矩阵仍待用户操作验收。

## 临时静态背景

`--background-image /absolute/path` 或忽略的 `native/gpui/dev-runtime.local.json` 中 `backgroundImage` 可指定本机 PNG/JPEG，CLI 优先。按真实内容识别格式，文件最多 64 MiB、边最多 8192、像素最多 1600 万；一次解码/上传，原文件保留。probe 不携本地背景，显式 probe+图片参数拒绝；图片配置独立于 SDK/业务路径。

本轮使用用户指定的 `20261116-005906-05fccc2c.png`（实际 PNG，2880×2880），路径仅保存于忽略的本地配置，不复制进产品素材。纹理按 sRGB 硬件解码，居中等比铺满；曝光、Bloom、AA 与锐化继续生效，媒体模式使用线性 SDR 显示映射，程序化场景保原 HDR tone map。当前原图无 gAMA/sRGB/iCCP/cHRM/cICP chunk，按 sRGB 解释；通用 ICC 管理继续另行扩展。图片模式跳过旧曲线/粒子/雾与光源，玻璃真实次级光线仅在有限后方 Z=0 平面及视口内命中时采样 cover 背景，朝前和平面外为黑。普通照片/视频的 lat-long 环绕路径依本轮反馈退出，原法线/Fresnel/GGX/Snell/TIR/Beer 保留；可自由放置的多媒体 UI 平面仍属独立扩展。Fresnel/GGX/Snell/TIR/Beer 路径保留，反射沿原分量累积。RGBA 源纹理额外 33,177,600 B，解码和上传临时资源另计，上传后释放 CPU 快照。静态玻璃采样完成可 idle；改变 F12 显示参数继续复用已有 HDR。

背景读取失败直接报告，保原文件；移除配置并重启恢复程序化背景。用户提供图片仅限当前本地预览，上传、捆绑或发行素材许可继续独立。

## 媒体色彩与字形描边

媒体源纹理一直为 `Rgba8UnormSrgb`，采样时由硬件解码。此前通用 ACES-like HDR tone map 会改变 SDR 灰阶，尤其压暗暗部；曝光 EV 0 下，sRGB 32 会约变为 22，中灰 128 则会约变为 154。当前以 `counts.w` bit 1 选择媒体显示映射：在线性光学、曝光和 Bloom 后截取到 SDR 范围，原程序化场景保 HDR tone map；bit 0 仅在 Unorm attachment 上执行 shader sRGB 编码，sRGB attachment 由硬件编码一次，176 B uniform ABI 保持。超过 1 的媒体高光会截顶。用户实际观感仍受曝光、光学和 AA/锐化等后处理影响；源图片不改写，无通用 ICC 转换声明。

`UnderlayFrame::text_outline` 仅按 Textarea 外层 prepaint 实测编辑区 opt in，含输入正文和占位；按钮、提示及其他控件文字保原色/原 quad/LCD，无字形描边，按钮边框与键盘焦点样式保留。布局缺失或无效时跳过；resize/scale 变化退休旧文本范围，等新布局。顶点阶段按变换后四角与 ROI 判相交，ROI 外完整沿原字形路径；F12 仍走独立后绘路径。当前保原浅色 foreground，约 1 logical px 的黑描边随 DPI 转物理半径（上限 4px）；原字形 quad 依变换后的轴长外扩，纹理坐标同步扩展，八邻域 coverage 生成黑轮廓，tile 内 clamp 和 zero-border 权重隔离相邻 glyph。填充与黑边先作一次形状组合，再整体乘父级 alpha；原 gamma/AA/content-mask 保留，描边 LCD 区域转灰度，彩色 glyph 与光标保持。原 Textarea、编辑、IME、主题与设置保持。

动态黑白、背景快照、逐 glyph batch 的 pass 中断/复制及 surface COPY_SRC 门已退出。仅 32 B uniform 属原 GPU owner，普通/headless 默认禁用，forced-colors 跳过；无 CPU 图片读回、截图文件、timer 或新线程。旋转/缩放沿实际字形变换，极端非正交变换与完整视觉/性能另验。

## 视频帧与后方媒体平面

前轮按环境贴图解释普通照片，会使平坦中心朝 +Z 的反射采到图片中部，形成统一染色；此次改为有限后方平面。方向由原法线计算，射线先求 Z=0 正交点距离并核真实视口范围；朝前、平行或平面外为黑，倾斜/弧边真实可达的交点才采媒体，原程序化 sky/BVH/雾分支保持。无方向经验 mask 或额外 tint。旧媒体 trace binding 15/16、环境 sampler 和无用 trace groups 重绑已退休，binding 15 当前用于独立 UI 发光 uniform，binding 16 当前仅作光学降噪导向写入；媒体复用 binding 13 光栅背景与原 176/16 B ABI；透明源仍按 alpha 合黑。

`Renderer::update_media_background(source, sequence, ...)` 只接纳本实例固定来源的更新帧；旧序列忽略，其他来源和尺寸改变拒绝。初帧创建媒体 raster 资源，后续同尺寸原位上传，trace 继续复用原光栅背景绑定；每个接纳帧使背景 dirty 并清玻璃旧累积，保同一帧内的光学采样和 post 调参。静态图 source 0 与视频来源分开。

视频仅经显式本地 `backgroundVideo` / `--background-video` 和完整 `ffmpegPath`、`ffprobePath`（CLI `--ffmpeg`、`--ffprobe`）启用。CLI 明确媒体选择可覆盖另一种本地默认源，本地同时配置两种源拒绝；probe 仅读诊断，跳过本地媒体和 helper。当前本地配置保用户图片，仅记录系统 helper 路径，未选择用户视频。

FFmpeg/ffprobe 通过 argv、窄环境和 `file,pipe` 协议白名单处理 `mov,matroska,avi` flat 容器（含相应 MP4/MOV、MKV/WebM）；无 shell、网络、音频、字幕或自动回退。视频需明确 BT.709/sRGB 的 SDR 元数据、固定尺寸且无容器旋转，HDR/未知色彩及其余子集继续待扩展。现成 colorspace filter 转换到 sRGB RGBA，按真实 showinfo `n/pts/time_base` 配对；时钟取实际 PTS 差及活动单调时间，VFR 沿真实间隔播放。

单 worker 同时 drain 两条非阻塞管道；帧通道容量 1，PTS 队列至多 8、行缓冲至多 32 KiB，完整行先消费，满槽同时背压 stderr/stdout。解码、接纳、待呈现和上传各有私有有界帧；解码器内部、OS pipe 与 driver 内存另计。暂停、失焦、隐藏、减少动效和 forced-colors 冻结呈现并保持有界预取，关闭再守实际过程；EOF 保末帧且无自动重启。GPUI 以单个已有 frame callback 检查到期帧，未到期仅续 callback，采样收敛且暂停/结束后 idle。

视频关闭先请求原 helper 停止，再等 child 实际退出、两条 stdio EOF 与 worker join，随后 GPU finish；普通解码失败与关闭未知分层。Arc 中保原 Child/FD，worker panic 或关闭未知继续持所属资源和 App。未加载视频时构造 UI、读配置、probe 均不探测或启动 FFmpeg；外部 decoder 属用户系统组件，无 Rust 新依赖或随包构件选择。

## 失败与关闭

借入设备沿 GPUI 原有的设备错误回调；窗口保存其真实错误状态。合成注册与设备/格式替换错误永久锁存，拒新提交并退出至关闭屏障，无自动替换 Pion renderer。初始化前即持有共享设备，初始化失败同样等待真实完成。

正常窗口关闭及 App quit 均同步执行 GPU 完成屏障，先于 GPUI 清除窗口；完成未知时持原调用栈、App、窗口与设备 park。注册 guard 随该实例保留，正常完成后才退休；Node 诊断和业务 owner 再走原双屏障。设备丢失保持完成未知；普通已收口错误保留原原因。

独立 `native/raytrace` bin 继续使用自身 surface 的 acquire/present 与截图路径。共享入口省略 CPU present 统计，GPU 时间仅在 GPUI 借入设备实际启用 TIMESTAMP_QUERY 时可用；当前补丁维持上游 device features。

## 固定来源与许可

`native/gpui-wgpu/README.md` 记录 `gpui-pre-wgpu 0.3.10` / Zed revision `08cbb88a152c3751a43e853425a70e9f631a5918`，保留 Apache-2.0 正文和原源码通知。合成回调、目标保留、错误投影及字形黑描边为本地补丁；系统 Cargo 缓存保持原样。恢复 `gpui-base 0.8.1` 与 GPUI platform 的历史锁条目以供离线解析，原有包版本保留，无联网安装。shader 的附加通知继续归[素材与字体许可记录](licenses/gpui-license-current-assets.md)，最终构件、目标平台和发行许可仍保 G7。

## 平滑滚动、按压与光学降噪

- `native/ui/src/scroll.rs` 提供可复用 f64 临界阻尼数值模型；GPUI `controls/scroll.rs` 适配原 `ScrollHandle`，内容子节点先于父 Div 消费轮滚，原 Textarea caret/IME 保留。F12 六分类及 Ramp 独立持位，绘制/命中共读显示位置；离散轮滚平滑，精确 pixel/touch 直接沿平台惯性。反向、外部定位/scrollbar、类别/折叠/范围/几何变化、reveal、关闭/失焦/捕获取消均退休旧目标；减少动效/forced-colors 即时，单个既有宿主帧回调，无新 timer/thread。
- 附件按压增至 X +6%/Y −18%，held/quickClick/键盘激活与回弹仍沿同一 `ButtonMotion`，图标/玻璃/发光共中心和 pose，固定命中框保持。
- 原降噪只按玻璃表面 normal/depth 平均整幅玻璃内颜色，透射图纹随之失焦。当前 `build_optical_guide` 复用真实 Snell/Fresnel/Beer 与 BVH，生成确定性透射/首反射 delta 导向；过滤有符号随机残差，再加回导向。两尺度共享辐射/几何边缘权重，首级空间残差方差约束第二层；按实际历史路径权重减弱滤波，达到 128 后撤去空间重建。原 MC/RR、F32 历史、primary guide、HDR/SDR 变换保持，静态开关保历史，未接 NRD/OIDN 二进制或模型。
- 重用 `f[1]` 作导向、`f[0]` 作残差，最终重建回 Composite，Bloom/resolve 共享原 binding；无新增图像，原 120 B/像素和 1 GiB/4K 准入保持。binding 16 现为导向 storage 输出。降噪的 post-only 帧也先重绘光栅，以免读到被残差覆盖的背景。DenoiseSmall 的单个计时 stage 含导向与第一过滤 dispatch；两条 BVH 管线共同沿 validated 深度重编译。额外两条无 RR 的 delta 路径只供显示导向，粗糙反射、高阶分支与完整动态质量/成本矩阵继续待验。
- 研究参考：[NRD integration/PSR](https://github.com/NVIDIA-RTX/NRD)、[SVGF](https://cwyman.org/papers/hpg17_svgf.pdf)、[OIDN feature guidelines](https://www.openimagedenoise.org/documentation.html)。NRD 需要独立信号、hit distance 和 motion 数据；OIDN 特别建议透明/镜面使用后续命中特征。此处采用适合现有 WGSL/离线依赖与资源预算的光学导向残差过滤，空间方差与既有时域历史有别于完整 SVGF 时域矩。
- 当前定向模型/动效 7 项、adapter 1 项、panel 11 项已通过；真实 GPU 四种 RGBA/BGRA × Unorm/sRGB 的 1-path 合成棋盘对照 512-path：像素 MSE 约 1174→222，棋盘对比度约 95，对照 90；包含未覆盖背景不变、静态开关保历史、关闭恢复原输出及 post-only 重绘稳定。该改善仅限此合成样本，完整图像/交互/动态与性能仍待用户验收。日志 `/tmp/pion-scroll-{core,adapter,panel}.log`、`/tmp/pion-optical-denoise-gpu.log`；28 项 shader 契约及独立 scratch 顺序回归通过，见 `/tmp/pion-optical-denoise-contracts.log`、`/tmp/pion-optical-denoise-scratch.log`。locked 离线 GPUI 与独立 bin 构件通过，日志 `/tmp/pion-scroll-denoise-build.log`、`/tmp/pion-scroll-denoise-standalone.log`。
- 新自有预览 PID `3076065` / window `1469`，本工作树 cwd、缓存 target 的实际 exe 与 SHA-256 `608431f42d41f28700fb89d3b0f8302df37cf62650c9d8f35cfbd6a77b0b385e` 已核。`/tmp/pion-scroll-denoise-preview-1794848205.log` 记 Vulkan DiscreteGpu、EV 0、`1714×1382` 共享帧提交及业务关闭。旧自有 PID `2974596` / window `1449` 在本轮任何关闭请求前已退出，`/tmp/pion-hot-glow-preview-1794845558.exit` 为 0，原日志记 sidecar exit/stdout close；其他已有 PID `3033943` / window `1459` 保留，本轮未发送窗口关闭或系统输入。新窗实际滚动/按压/降噪外观与最终退出仍待发生/用户确认。
- 源码摘要：`ui/scroll.rs` 为 `b6f7464c987f36f7cda1f75e96f29b0db6a121881e653e5515131aff72e65f06`，`ui/animation.rs` 为 `e3ada6ad6e2e64281065c41fcbd79ad7f45eddc6f2d8153dee84bd9f0736a4d3`，`gpui/controls/scroll.rs` 为 `01fdee14b7d8749a768dda507769698b2b990af334bb19f2a5b23ca775114fef`；`denoise.wgsl` / `trace.wgsl` 分别为 `5ccd3f1b160e587ebc29de22691863b87cde6bad0af8b63c42aafb915139397a` / `c31a07328cf204b15ab13b88959dbd3ddce6ee07956c0a6f82b9742de412b540`。输入框与原图摘要仍分别为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3` / `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 验证边界：最初独立 UI manifest 无锁被 `--locked` 拒绝，随后沿 app 既有锁运行显式 source integration target；未创建新锁。GPUI 默认 test 发现无关 `readonly_lifecycle` fixture 缺 `node_pty_root/notification_executable` 后，改用本轮所属 `--bin/--test`，未扩修该业务 fixture 或声称全 suite 通过。首轮 shader 的两项旧源码拼接断言随 mode 分离更新后，所属 28 项全通过；实际 GPU fixture 曾正确拒绝媒体尺寸变化，改为同设备独立 renderer 后通过，生产准入保持。并行批次取消后无实现报告，SDK 执行已返而未回报用量/底层收费收口仍未知，未自动重派。本轮无依赖安装、源图上传、系统输入/剪贴板、窗口截图、认证/真实模型或全仓检查；静态定向 diff 检查通过。

## 双尺度轮廓辉光

- `ui_material.rs/.wgsl` 使用同一中心、旋转和 scale 的双尺度轮廓源，有限平面同时供直视和真实次级光线；64 B uniform、默认 Bloom 关闭、EV 0 与白色图标保持。当前默认 SDR 显示链路经曝光截取后近源达白；媒体色管、AA、锐化与 coat 保持，非默认 blur/opacity 可能影响 main 3000 区域，完整外观继续待验。
- 少量授权验证：`/tmp/pion-hot-glow-material.log` 的 4 项 focused 与 `/tmp/pion-hot-glow-gpu.log` 的 1 项 actual GPU 通过。四种 RGBA/BGRA × Unorm/sRGB 目标覆盖生产功率 1.8 下近源 ≥245/255、外衰中远 >0、支持范围外 ≤2/255、原旋转/scale 下轮廓同距、真实反射，以及功率归零后直视亮核/宽尾和反射清余光。locked 离线 GPUI/独立 raytrace 构件通过，日志为 `/tmp/pion-hot-glow-build.log`、`/tmp/pion-hot-glow-standalone.log`。
- 新预览 PID `2974596` / window `1449`，cwd 为本工作树，实际 exe 为缓存 target 下 `pion-native-dev`，SHA-256 `ff17c434d693bbbf05dcbea6b007db977a76ed3c87f3325b66fbb4e56b588ae6`；`/tmp/pion-hot-glow-preview-1794845558.log` 记 Vulkan DiscreteGpu、EV 0、`1714×1382` 共享帧提交和业务关闭。新帧正常后再次核旧自有 PID `2933265` / window `1422`、cwd/exe/hash `6301b63780483eabd900057b8b5886362c0fccaacaa61e7a2bdd5a74737d73f8`，仅请求该窗正常关闭；旧 PID 已退出，`/tmp/pion-no-status-preview-1794844451.exit` 为 0，原日志记 sidecar exit/stdout close。新窗最终退出及实际发光/选择交互另验。
- 当前 `ui_material.rs` / `.wgsl` 摘要分别为 `b9bead4bfa5e3387a835fa2ca8cf6c02dddcad5d9e0cf3817d5f3bbb580e3366` / `404c29de4343e4bda8f975aa76043235c7c6cc14c1665cda99a5b6147a8a717c`。输入框源码及原图摘要仍分别为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3` / `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。定向 tracked/untracked 空白检查通过，无新依赖、联网、全仓检查、系统输入/剪贴板或截图；工具未打开实际 picker，平滑滚动继续暂停。

## 输入框上方提示移除收据

- 按用户要求移除 notice 状态、选择/取消/发送提示行和间距占位；真实 picker 的选中/取消仍结束选择动效，unknown 持原请求槽，固定诊断日志保原因类别，原草稿/IME/焦点与关闭屏障保持。Agent/发送/上传保持关闭，平滑滚动实现任务保留待继续，本轮未混入该实现。
- `/tmp/pion-no-status-host.log` 的 7 项定向回归通过（含无状态行源码契约与原 picker/控件），locked 离线构件见 `/tmp/pion-no-status-build.log`。`composer_view.rs` SHA-256 为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3`。定向 tracked/untracked 静态检查通过，无新依赖/联网/全仓检查/系统输入/截图。
- 新预览 PID `2933265` / window `1422`，cwd/exe/hash `6301b63780483eabd900057b8b5886362c0fccaacaa61e7a2bdd5a74737d73f8` 已核；`/tmp/pion-no-status-preview-1794844451.log` 记初始 `1714×1382` 共享帧提交，随后 compositor 元数据为 `2401×1382`。实际视觉/完整交互与最终退出继续分层待验。
- 旧 PID `2883821` / window `1416` 在本轮任何工具关闭请求前已退出，`/tmp/pion-icon-center-preview-1794843065.exit` 为 0，所属日志记 sidecar exit/stdout close；本轮未发送窗口关闭或输入操作。原图摘要保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。

## 纯白图标与共同变换中心收据

- 附件十字和发送上箭头统一为 `controls/icons.rs` 的纯白几何路径，发送金色底保持；forced-colors 使用黑底白边维持白图标对比。固定按钮槽的 `ButtonGeometry` 一次 prepaint 快照提供共同中心、icon 框与 frame；图标先旋转后缩放，玻璃与 HDR 柔光同源，命中框固定。光源沿 64 B uniform 的空余 indices.yz 传 scale 位，原实际 primitive index/176 B 主 uniform/48 B BVH ABI 保留。视口以真实 framebuffer/scale 映射，避免分数 DPI 取整偏移。
- locked 离线 GPUI/独立 raytrace 构件通过：`/tmp/pion-icon-center-build.log`、`/tmp/pion-icon-center-standalone.log`。宿主 6 项、布局/DPI 3 项与 UI/Scene 4 项定向回归通过：`/tmp/pion-icon-center-{host,dpi,material}.log`；包含纯白、几何箭头、非整像素中心、各向异性 pose 和 1/1.25/1.5/2 比例投影。`/tmp/pion-icon-center-gpu.log` 的真实 Vulkan 四格式扩展用例通过，生产轮廓内核在非零旋转/非等比缩放下保同中心、等距衰减与远端零光；原反射与熄灭检查保持。合成 GPU 及 frame 提交与实际图标/动效视觉分层记账。
- 新预览 PID `2883821` / window `1416`、target `1714×1382`，cwd/exe/hash `87fbb1111f62b2ad32b061efcae1f2089f97f56cfc0406ac972799598a07de40` 已核；`/tmp/pion-icon-center-preview-1794843065.log` 记共享帧提交、EV 0 和 Agent/业务关闭。新帧正常后核旧自有 PID `2837690` / window `1390`、cwd 和原 hash `dccbf84500891e868b55d55dd38e1a362ef466a645c3c9bf818cc25b3c9d4884`，仅正常关闭旧窗；旧 PID 已消失，`/tmp/pion-contour-preview-1794841834.exit` 为 0，原日志记 sidecar exit/stdout close。新窗最终退出及实际交互仍待发生/用户确认。
- 当前源码：`icons.rs` 为 `94b13cec597e4f730570d4a1956d3125af2163d2a72d0da6d3114b3b3be48e79`，`controls/glass_button.rs` 为 `3d4ae571cb67bd37a07481a31100c1dfc0b297b877e6376cfc64b5c42a0c6712`，`composer_view.rs` 为 `733653e5ebb812d37445a12e78b544c37a9b9789e92552aad1ff3aa20bbba4da`，`glass_window.rs` 为 `f37e9f5fc1c9b3babd5409dc353b8424e3879fa7c5c1792f29bafa79ba04faf5`，`ui_material.wgsl` 为 `d5414634e81a86c7563b09db08cc3205c9779019e3e15fc73075039cbef4f830`。定向 tracked/untracked 静态检查通过；原图 hash 保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。无新依赖、联网安装、全仓检查、系统输入/剪贴板或截图，原 owner/picker 与业务门保持。以下旧快照收据各守原范围。

## 轮廓柔光与微椭圆修正

用户实际反馈上一版光球/长束外观错误，点击形变未见。本轮删除 `ButtonFrame` / `UiEmission` 的 beam 参数与方向光计算，仅保真实轮廓柔光。按压增加 mouse-down/held/up/out 生命周期，快速点击首帧即压缩；选择器仍仅在原 Click 启动，无提前 OS 动作或模拟选择完成。新增 `ELLIPSE_GLASS` primitive kind，沿原圆形玻璃求交器将射线起点/方向作同一 XY 仿射变换（方向保原长度，t 沿原单位），法线逆转置回世界坐标；CPU 拾取、Scene actual/rest/baseline、BVH、ROI 和媒体 secondary 同源，原 48/64/176 B ABI、分离 Z 层和光学预算保持。

- locked 离线 GPUI 与独立 raytrace 构件通过：`/tmp/pion-contour-build.log`、`/tmp/pion-contour-standalone.log`。宿主 7 项、纯动效 4 项、UI/Scene 4 项、shader 28 项与 ROI 4 项定向回归通过：`/tmp/pion-contour-{host,motion,material,shaders,region}.log`。无新依赖、联网安装、全仓检查、系统输入/剪贴板或截图。
- `/tmp/pion-contour-gpu.log` 的真实 Vulkan GPU 扩展用例通过：四格式的颜色/帧替换、原反射与熄灭保持；圆形按钮压缩后，旧顶部像素 guide 从 3001 变 3000、中心保 3001，确认实际求交形变。直接执行生产 `ui_material.wgsl` 内核，tip/side/corner 离轮廓相同距离亮度一致，有限支持外为零；仅合成目标/64 B 样本回读，完整实际视觉/输入/性能仍待验。
- 新预览 PID `2837690` / window `1390`、target `1714×1382`；cwd、实际 exe 与 SHA-256 `dccbf84500891e868b55d55dd38e1a362ef466a645c3c9bf818cc25b3c9d4884` 已核。`/tmp/pion-contour-preview-1794841834.log` 已记 Vulkan DiscreteGpu、EV 0、有限媒体平面与共享帧提交，业务/Agent 关闭。工具未主动打开 picker 或注入按键/鼠标；新窗实际 hover/press/选择/取消与最终退出继续保待验。
- 新帧正常后核旧自有 PID `2752483` / window `1370`、原 exe hash `9626d078b29a6a05bb7da17bdfa3a81e166468d53048a5b55be183b81d587a50` 及 cwd，只正常关闭该窗。旧 PID 已消失，`/tmp/pion-attachment-preview-1794839487.exit` 为 0，原日志记 sidecar exit/stdout close；无其他实例关闭请求。原图摘要保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 当前实现快照：`animation.rs` 为 `1cc2e22fb2cf00628ba8af929e174eef47bc656240c6d1ca4e94943b7aa41068`，`composer_view.rs` 为 `2129043ffc883c55a21b480248e03b884a9c04c110598768ef740a01be7d4c27`，`trace.wgsl` 为 `261f6d5009ff6d0272f5065800a39d50d67e3ea0f1d2f814ea22a46abc80f05f`，`ui_material.wgsl` 为 `48002ff38c53ae44985fd28cc53044a4827f43ab789239d2beda624813b73983`。定向 tracked/untracked 静态检查通过；以下旧快照收据保原范围。

## 旧附件四向光快照收据

- 本轮 GPUI/独立 raytrace 的 locked 离线构件通过：`/tmp/pion-attachment-build.log`、`/tmp/pion-attachment-standalone.log`。宿主 7 项定向回归通过（居中几何、时钟/picker 偏好、原请求与 unknown 槽、编辑区换算及布局），见 `/tmp/pion-attachment-host.log`；纯动效 3 项见 `/tmp/pion-attachment-motion.log`。Scene/UI 转换与 shader 契约 4 项见 `/tmp/pion-attachment-raytrace.log`；相关 shader 28 项、ROI 4 项见 `/tmp/pion-attachment-shaders.log`、`/tmp/pion-attachment-region.log`。
- `/tmp/pion-attachment-gpu.log` 的真实 Vulkan 非 CPU GPU 用例通过。128×64 合成目标覆盖四种 RGBA/BGRA × Unorm/sRGB：原有限媒体平面与六阶灰、帧替换、非空 UI 快照、两玻璃 XY 重叠时 guide=3001、真实 UI 源的反射正例、零功率清反射、最后屏内玻璃移除后 guide/ref 清零、相同快照保历史。回读仅合成目标的颜色/guide/reflection，实际字体/整形、曲面完整外观、窗口交互与峰值性能继续待验。
- 集成时修正：浮点转换测试按容差核验；最近玻璃 miss 保无命中哨兵，避免媒体次级路径误吸收；任一 UI 玻璃反射归反射通道；末个屏内玻璃移除触发 seed；错误分支显式收 validation。只读复核提出 Entity 缓存疑点后，已核固定 GPUI `view.rs` 的 `!window.refreshing` 缓存门，保复用 `window.refresh()` 的 Root/Composer 同帧失效路径；选择完成保持当前焦点。最初跨独立 manifest 的 `-p pion-raytrace-lab` 调用被 Cargo 拒绝，随后用所属 manifest 完成上述验证。
- 前轮按钮排除的真实 mono GPU 两项与编辑区换算两项已通过：`/tmp/pion-button-outline-gpu.log`、`/tmp/pion-button-outline-region.log`。本轮正文/占位描边与按钮原样范围保留，几何十字无 glyph 描边；相关后端未新增改动。
- 新预览 PID `2752483`、compositor window `1370`、target `1714×1382`；cwd、实际 exe 与构件 SHA-256 `9626d078b29a6a05bb7da17bdfa3a81e166468d53048a5b55be183b81d587a50` 已核。`/tmp/pion-attachment-preview-1794839487.log` 记录 EV 0、Vulkan DiscreteGpu、有限媒体平面、1px atlas 描边与共享帧提交，Agent/业务保持关闭；最终退出尚待实际发生。
- 新帧正常后，再核旧自有 PID `2311811` / window `1365`、cwd/exe 及原 hash `98adfb33518042664f751d9838b79e378982f5e12faa300f3ac87cdcec0bd154`，仅发送该窗正常关闭。旧 PID 已退出，`/tmp/pion-outline-preview-1794827029.exit` 为 0，所属日志已记 sidecar process exit/stdout close。手动 PID `2229620` 本轮查询已不存在，工具未对其发送关闭或输入。
- 源码快照：`animation.rs` 为 `33eacfef86a9b4aad6503c70c7d80b01797b10cdef6ecba161a0662a7dc44a16`，`composer_view.rs` 为 `bd43169560b1b30130627b8d2944a1e1729c8638733f6c80d6c44cff1bdf902b`，`glass_window.rs` 为 `89d9bc4606d71fd51f2ea44d82686e588430618d43c0847b7e09dc3b24422c12`，`file_picker.rs` 为 `763cf33862eb28fb7d63620a30dc756bcdd30790adc72eb5ca06efe671b50576`；`renderer.rs` 为 `57335b3f6d2d506f38039e9139d998d1e100b4f8a0ae2dbe9a3dfd0bae325713`，`trace.wgsl` 为 `d2cb59a679f86c3ebee189cb290af6ca48aaa7c23da5e50af9a0ee4cdd071bc2`，`ui_material.wgsl` 为 `87ea53dfaade858671ca182b9ca093ea42e75ae08df8c5712a425aefb1e4a6a0`。
- 原图片 SHA-256 仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。定向 tracked/untracked 静态检查通过，无新依赖、联网安装、系统输入/剪贴板、桌面/窗口截图或全仓检查。工具侧未主动打开选择器；实际 hover/press/选择/取消/关闭与 IME、减少动效/forced-colors、视频完整矩阵和视觉性能保待验。

## 黑描边、有限媒体平面与 1.5 倍布局收据

- 最终 locked 离线 GPUI/独立 raytrace 构件通过，日志 `/tmp/pion-outline-final-build.log`、`/tmp/pion-outline-final-standalone.log`。无新依赖、联网、系统输入、剪贴板、窗口截图或全仓检查；原图及忽略的本地媒体选择保持。
- `/tmp/pion-outline-final-gpui.log` 的注册 1 项与描边 2 项通过。GPU 用例使用维护中的真实 `vs_mono_sprite`/`fs_mono_sprite`、112 B sprite 与合成 atlas，覆盖四种 RGBA/BGRA × Unorm/sRGB、原 quad 外新增黑环、浅色填充、父级半透明一次应用、可见 content-mask 正负例、禁用和相邻 tile 隔离；仅合成目标回读，无真实字体或桌面采集。subpixel 源码已接，实际 LCD/整形/IME/forced-colors 与非正交变换矩阵继续待验。
- `/tmp/pion-outline-final-layout.log` 的一项布局尺度回归通过，核最大宽 1710、最小高 102、正文 24、按钮 57/66；原 Input Entity、外围边距与响应式收拢源码保留，实际多行/最小窗口几何仍待验。
- `/tmp/pion-outline-final-raytrace.log` 的 5 项通过：默认 Bloom 关闭/原边宽与 EV、媒体平面反射几何、SDR 灰阶、WGSL 合同和真实 GPU 媒体回读。四种 attachment 下后方黑列而其它图域高亮彩色时，平坦玻璃中心 RGB 各通道 ≤2/255；红蓝通道、全绿换帧与六档灰阶仍通过。倾斜镜面真实可达后方平面的正例为纯几何黄金；实际弧边/完整粗糙度视觉继续独立验收，原光学分支与 F0/RR 保原。
- 当前新窗 PID `2311811`、compositor window `1365`、target `1714×1382`，cwd 已核为本工作树、exe 为缓存 `pion-native-dev`，SHA-256 `98adfb33518042664f751d9838b79e378982f5e12faa300f3ac87cdcec0bd154`。日志 `/tmp/pion-outline-preview-1794827029.log` 确认 finite cover plane、1.00 physical px atlas-only outline、EV 0、Vulkan DiscreteGpu、同 surface 共享帧及业务/Agent 关闭。新窗保留供用户确认，其最终退出收据待实际发生；该窗口收据为启动与命令提交，目视效果继续待验。
- 旧自有 PID `2054705` 在本轮启动前已退出，所属 `/tmp/pion-color-contrast-preview-1794823419.exit` 为 0，原日志记 sidecar process exit/stdout close；手动 PID `2229620` / window `1362` 未发送关闭请求或系统输入。原图 SHA-256 仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 本轮关键摘要：`trace.wgsl` 为 `fefa8384188cf6e16864a07fb55a6cffe6d952910f3ccdc10a5522425c6fc1a3`，raytrace `renderer.rs` 为 `33294c8d21961e06c5919a8d149e1e3665a6d789b013a928dc8b6b33fa58cc07`，`text_outline.wgsl` 为 `97996d75910224e04e0e8190a29496a86b5319a14d4149573d4b2e9eb48bfc63`，后端 `wgpu_renderer.rs` 为 `76a515a8c85cca11609ff706ef1665924f05fbfba05c44494a49dd116eaffd21`，`composer_view.rs` 为 `171346828cb696fd7d3217dc0f852e6d736cb40ed797425ceb2d84e9b52f45a7`。以下旧动态反色/全景映射收据仅对应原历史快照。

## 边宽、SDR 色彩与局部字形对比收据

- 默认反射边宽已统一为 0.005，范围与 F0 保原。Raytrace 精确默认值、SDR 转换/Naga 与实际 Vulkan GPU 媒体回读通过（`/tmp/pion-color-contrast-raytrace.log`）；默认 Scene 的真实测试名为 `scene::tests::glass_default_is_neutral_dielectric`，其单项通过见 `/tmp/pion-color-contrast-scene-default.log`。前一集中命令中的 `scene_tests::...` 未匹配，未据此声明执行。
- 实际 GPU 媒体用例覆盖 RGBA/BGRA × Unorm/sRGB attachment，0/32/64/128/192/255 灰阶输出差值至多 2/255，并核红蓝通道、环境反射及全绿换帧清历史。该隔离用例关闭 Bloom/锐化；实际图片继续沿已确认的曝光、AA、Bloom 和锐化，因此完整显示像素仍随这些控制变化。
- `/tmp/pion-color-contrast-gpui.log` 的注册回归及 3 项局部对比回归通过。GPU 用例编译受维护的真实 `fs_mono_sprite`，先画背景/selection-like 底色，再调用与窗口共用的 ROI copy helper，Load 续绘后回读；RGBA/BGRA × Unorm/sRGB 均覆盖黑、白、96/128 灰、红色、ROI 外原色、clip、alpha/coverage 及禁用对照。subpixel 接线有源码契约，完整原生 scene dispatch/字体整形、强制色彩及交互仍待本机矩阵验收。
- 首次编译因 helper 类型名 `wggpu` 拼写失败，原日志 `/tmp/pion-contrast-gpu.log` 保留；修正后定向回归通过。最终 GPUI 和独立 raytrace locked 离线构件通过，日志 `/tmp/pion-color-contrast-build.log`、`/tmp/pion-color-contrast-standalone.log`；无新依赖、联网、系统输入、剪贴板、窗口截图或全仓检查。
- 当前图片窗口 PID `2054705`、compositor window `1358`，target `1714×1382`。已核 cwd 为本工作树、exe 为缓存 `pion-native-dev`，SHA-256 `77d83683c30dde45c61c7e3146b678f28a616c364e808deae24480e6aca83724`。日志 `/tmp/pion-color-contrast-preview-1794823419.log` 记录 Bgra8Unorm、实际 1140×68 输入 ROI 的 glyph 前 GPU copy、EV 0 和共享帧提交；局部快照 310,080 B，另有 32 B uniform，driver/在途/峰值另计。业务与 Agent 保持关闭。新窗保留供用户确认，实际外观、阅读舒适性与完整输入/F12 待验，最终退出待实际发生。
- 启动前旧自有 PID `1945411` 已退出，原 `/tmp/pion-media-environment-preview-1794820508.exit` 为 0，所属日志已记 sidecar process exit 与 stdout close；本轮未额外发送关闭或系统输入。原图片摘要仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`，文件与本地媒体选择保持原样。
- 当前核心摘要：`glass_shape.rs` 为 `2239c754143fcdcaa1d5549adbfaad4974760781acf9930e58248600f1a910c2`，`resolve.wgsl` 为 `37075f53baac837e8423c31b4dc4c8fb5560d8aff4c045f6ed01427598229870`，后端 `wgpu_renderer.rs` 为 `88e95da7d19587cc95ad492733e23f99c13af6306fc67a8927e7257a5226328b`，`text_contrast.wgsl` 为 `8b118b9a9f0495a3c323debf882f04b1e76ce839e9ccd612f511e2777fc52d22`，`glass_window.rs` 为 `e3e30a4ae53a8897d7875e8a0b6698bc197e2b172cacc2af226438c054b7f5f2`。旧收据保所属快照。

## EV 0 与媒体环境反射收据

- 最终 `cargo build --offline --locked` 的 GPUI wrapper 与独立 raytrace bin 通过；日志 `/tmp/pion-media-final-build.log`、`/tmp/pion-media-final-standalone.log`，沿原离线缓存和锁，无安装或联网。
- `/tmp/pion-media-final-raytrace.log` 的 5 项定向回归通过：EV 0 默认、方向 cardinal、WGSL/Naga 与 media miss 契约、source/sequence 门，以及显式实际 Vulkan 非 CPU 设备的离屏像素回读。后者用左红右蓝源验证玻璃反射见蓝、背板只见红，再上传全绿帧核旧红蓝清除；回读仅合成测试 target，无桌面或应用窗口截图。
- `/tmp/pion-media-final-video.log` 的 5 项通过，覆盖视频参数、VFR/暂停/后退时钟、实际 n/PTS/time_base 配对及行缓冲背压，以及真实系统 FFmpeg 解码。显式合成 `/tmp/pion-media-env-fixture-1794819260-tagged.mp4` 为 32×16、PTS 0/0.2/0.6/1.2 秒的 BT.709 H.264；实际 RGBA 顺序/暂停/正常 EOF 与第二实例满槽停止均已核，退出另核原 Child 槽清空、stdio 与 join 收口。helper 实际版本为本机 FFmpeg/ffprobe n9.0.2，仅对应当前系统组件。
- 最初两份 FFV1/MKV 与 MP4 fixture 的 encoder 参数未形成 primaries/transfer 元数据，严格探测拒绝；失败原日志 `/tmp/pion-video-process-smoke.log`、`/tmp/pion-video-process-smoke-mp4.log` 保留。显式 `setparams` 标注后的独立 fixture 通过，未放宽媒体准入。另一次默认值筛选命令匹配 0 项，最终回归已按真实完整测试名执行。
- Node 的背景/视频配置与 CLI 覆盖 2 项通过，收据为本轮工具输出；纯单元初轮与最终集中验证分开，未运行全仓类型检查或全仓测试。
- 当前图片新窗 PID `1945411`、compositor window `1351`，target `1714×1382`。已核 cwd 为本工作树、exe 为 `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`、SHA-256 `3ed54da16a50f05c9572e4e98eadc1bceeb024216024abdbecccdb805f6c94c9`；日志 `/tmp/pion-media-environment-preview-1794820508.log` 确认 source 0 原图纹理与方向环境、EV 0、Vulkan DiscreteGpu、同 surface 帧提交及 Agent/业务关闭。原图片摘要仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 此新窗保持打开，最终退出收据待实际发生。此前自有图片窗 PID `1767749` 已退出，所属 `/tmp/pion-image-background-preview-1794816300.exit` 为 0，原日志记实际 sidecar exit/stdout close；本轮未向手动实例 `1801123` 发送关闭动作，其后续进程已消失，关闭事实保所属来源。
- 实际视频 GUI 播放、用户实片兼容性、中文 IME/Shift+Enter/F12/按钮及视觉完整矩阵继续待用户验收；本轮视频证据限真实 decoder/clock 与分离的真实 GPU 媒体反射，完整窗口视频闭环与性能峰值待验。关闭未知/设备丢失/worker panic 仅源码保守路径，故障注入待验。未执行系统输入、剪贴板或业务调用。
- 当前核心源码摘要：`renderer.rs` 为 `5cc59b8f9dc45c807c5eb6a67850e7c049ed3573633a7e5c7fda82c7b5bc09dc`，`trace.wgsl` 为 `3487c3c0e23b4f1a354f3e971c97d68f3b232a8ad8cccc87dd731332380cb0b2`，`background_video.rs` 为 `3f0b3a038fd52a51f85b1050c415c7a47817bb6f49bf158d9a2856c064b23085`，`video_clock.rs` 为 `b6da425efe05a6e233f2084c9a8069184402bf131787139046493a7e421c4b11`，`glass_window.rs` 为 `f820d2c6d0fdd8f0ae1d6d8004aed47c090a56c5539c0d08c846dfdfac50f4d7`。下列旧收据保所属快照。

## 临时图片背景验证收据

- 图片 `./20261116-005906-05fccc2c.png` 经文件头确认 PNG、2880×2880；SHA-256 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。读取前后摘要一致，源文件保留。
- 用户指定路径只写入已核 Git 忽略的 `native/gpui/dev-runtime.local.json`。现有 image codec 增加 JPEG feature，固定版本与离线锁保持；`cargo build --offline --locked` 通过，日志 `/tmp/pion-image-background-build.log`。
- 定向 `image_background` 的 3 项覆盖字节预算、center-cover 与图片/玻璃 shader 契约和解析；Rust 显式背景/probe 参数及 Node 背景配置参数各一项通过。日志 `/tmp/pion-image-background-tests.log`、`/tmp/pion-image-background-args.log`，Node 收据为本轮工具输出；未运行全仓检查。
- 统一入口新窗口 PID `1767749`、compositor window `1333`，标题 `Pion — Glass UI · F12`，实际 target `1714×1382`。已核 cwd 为本工作树、exe 为缓存 target 的 `pion-native-dev`，SHA-256 `859e381c5cd23c7582d851f790f09aa59b182a5832ffc97c1063f07a2abc3e20`。日志 `/tmp/pion-image-background-preview-1794816300.log` 确认离散 Vulkan、图片上传、center-cover、玻璃共读与共享帧提交；实际外观与完整输入交互继续待用户验收，未执行截图或系统输入。
- 新窗正常提交后，按原 PID/cwd/exe/hash 与 compositor ID 复核，仅请求旧自有 window `1327` 正常关闭；旧入口 `/tmp/pion-glass-ui-preview-1794815160.exit` 为 0，日志已记录 sidecar stopped、process exit 与 stdout close，旧 PID `1722873/1722874` 均退出。该收据限旧实例正常关闭；新图窗口继续保留供用户查看，其最终退出与故障矩阵另记。
- 图片快照的 `renderer.rs` 摘要为 `1b3c9123223926de68a7ccfc69853d3b3440853a5125915dccedeb1bac956cf6`，`image_background.rs` 为 `35fa9165f1bbcbd1b8684e2d499a6989c9e59bde84b749af975fdfd81e7fd823`，`trace.wgsl` 为 `f6a261bb76178db6582e883417e70faf8d19839c1878ee0e27d7b40457f24a29`。

## 初始输入框验证

- 用户已批准现有缓存离线更新锁文件、构建、少量定向回归和新预览窗口；系统输入、剪贴板与真实业务保持独立许可。
- 已通过统一入口离线构建、玻璃布局/真实 ROI 投影回归及注册唯一性/退休/错误锁存回归。首次离线解析因缓存中的 yanked transitive 失败，沿历史已锁条目恢复；后续 locked 构建通过。
- 上游后端的直接 lib-test 编译因其发布包未带完整 headless 测试依赖而失败；注册测试随后由应用侧 integration target 引用同一受维护源码，定向回归通过。该失败保留，未启用或运行上游 GPU 测试集合。
- 新预览已提交真实共享帧，见下节；编辑、中文 IME、F12 与完整视觉仍需本机操作验收，源码、构建与窗口事实分别记账。

### 初始输入框快照收据

- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml` 与独立 `native/raytrace` bin 构建通过，日志为 `/tmp/pion-glass-ui-build-final.log`、`/tmp/pion-glass-ui-standalone.log`。
- 定向 `glass_surface`、`frame_underlay` integration target 与 `shader_tests::shaders_parse_and_validate` 通过；对应日志为 `/tmp/pion-glass-ui-geometry.log`、`/tmp/pion-glass-ui-registry-focused.log`、`/tmp/pion-glass-ui-shaders.log`。上游完整 lib-test 编译失败日志为 `/tmp/pion-glass-ui-registry.log`，未冒充该集合通过。
- 统一开发入口以已构建 binary 显式启动，无业务路径。窗口 PID `1722873`，cwd 为本工作树，exe 为 `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`，SHA-256 `d9d130e8a908dd8f7b6777cbda9a23a37af29bf61e1073be15b91908a0b9d5ea`；已核 `/proc` 身份及 compositor window `1327`，标题 `Pion — Glass UI · F12`，实际尺寸 `1714×1382`。
- 日志 `/tmp/pion-glass-ui-preview-1794815160.log` 确认诊断 sidecar、`Vulkan DiscreteGpu`、共用设备/surface，以及 glass/GPUI frame submitted。该记录证明本机启动及命令提交；合成器实际像素、焦点、文本/IME/F12 交互及性能继续待用户确认。
- 启动前未发现旧预览实例，本次未关闭他者窗口。新窗口保留供目视，正常关闭及 Node 双屏障实机收据待该实例实际退出；未知完成隔离分支尚无新故障注入实证。未执行系统输入、剪贴板、认证、远端模型、全仓类型检查或全仓测试。
- 本次源码核心摘要：`glass_window.rs` 为 `b82c00cfe91b8992dd3747245cd6ccfc49fa86fa7a7325e8dcb72fedbf1378a0`，`composer_view.rs` 为 `ce48dde9986c2ab722f2a02f129d6d2c98b62c947d5daa39d97dfa78ffb7fa65`，`renderer.rs` 为 `3df750d8e8c610dd7166a7ac1fa43e1ee13341368570b81f7b708437b8c79faa`，本地后端 `wgpu_renderer.rs` 为 `dd990a9f055177ce27a1ce502922bd18b607871d5ab6995f314a9632bf551c5e`。历史收据继续守各自源码范围。
