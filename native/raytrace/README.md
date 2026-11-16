# GPU 混合渲染开发窗口

`native/raytrace/` 提供 Linux Wayland/Vulkan 背景光栅化、玻璃软件 BVH 光追、HDR 处理和 F12 同 surface 面板。统一入口 `scripts/dev-native.mjs` → `native/gpui` 的 `pion-native-dev` 由 GPUI 管理窗口，使用 `Renderer::new_shared/render_into/render_overlay` 在同一设备和 surface 合成背景、玻璃输入框、GPUI 内容与 F12；独立 bin 沿 `window::run_with_preferences` 使用同一渲染器。前者保留 Node 诊断及关闭屏障，业务后端休眠，后者无 Node/Agent/认证/profile 接线。

`glass_surface::GlassSurface` 将控件逻辑矩形与圆角映射到当前相机；Scene 同步当前、rest、baseline 玻璃并 refit BVH。相同布局保留历史，布局改变仅更新玻璃几何；光学路径、背景、雾和材质参数复用。当前承载输入框 3000 与附件按钮 3001，两块实体在 Z 轴分离并共用材质，screen ROI 合并、首/次级射线取最近命中；相交体积与任意多实例继续独立扩展。共享入口借用设备并沿 GPUI 的原错误状态，不覆盖其回调；capture 仍限独立窗口入口。共享入口的 CPU present 统计省略，GPU 时间仅在借入设备实际启用相应 feature 时可用。[接线及验证范围](../../docs/native/gpui-glass-composer.md)。

临时静态图片由宿主按显式路径解码一次，`set_image_background` 上传为 sRGB 纹理并居中 cover 到原 HDR 背景 scratch，resize 复用源纹理。媒体模式的玻璃次级光线只查询玻璃，真实命中有限 Z=0 后方平面且投影处于视口内时采样 cover 背景；朝前环境和平面外为黑，原普通媒体的全景环绕采样退出。平坦中心沿原法线反射朝前，弧边只有真实光线交后方平面才取媒体亮部；原曲线、粒子、光源与雾保持源码但跳过该模式的显示/推进，静态采样完成后 idle。图片与视频帧由 sRGB 纹理硬件解码，在线性空间参与光学、曝光（默认 EV 0）和 Bloom；媒体模式将曝光后 SDR 值截取到显示范围，原程序化场景保 HDR tone map。输出只按实际 attachment 执行一次 sRGB 编码，AA/锐化/coat 继续沿原顺序；uniform `counts.w` bit 0 标记 shader 编码、bit 1 标记 SDR 媒体，176 B ABI 保持。`update_media_background` 固定 source、拒旧 sequence，同尺寸帧原位上传并清玻璃历史；trace 复用原光栅背景 binding，resize/Glass toggle 保持同一有限平面路径，无逐帧重建全尺寸图像。清除本地配置并重启恢复原场景；无原图修改、上传或捆绑。

`set_ui_materials(UiMaterialSnapshot)` 接收额外玻璃与局部十字发光，纯布局映射见 `ui_material.rs`、同源求交见 `shaders/ui_material.wgsl`。64 B UI uniform 含实际第二玻璃索引和图标 XY scale（indices.yz 的 f32 位），局部轮廓围同一中心先旋转后缩放，路径无全场枚举；primitive/node buffer 预留 1/2 槽，动画 refit/upload 复用原图像资源。有限发光面位于两实体前，直视 seed 和 secondary 在最近实体前真实交面才累计 radiance，原光学概率保留；任一 UI 玻璃反射归原反射历史。源归零和最后屏内玻璃移除刷新旧光；全局 Bloom 仍默认关闭，柔光按十字两矩形并集轮廓距离形成双尺度亮核心与宽尾，并在有限范围归零；旧方向长束和平灰覆盖退出。按钮 `ELLIPSE_GLASS` 使用原圆形求交器的 XY 仿射、逆转置法线与同源 CPU 投影，真实压成微椭圆；GPU/primitive/BVH ABI 保持。宿主动效复用 `ui::animation`，无新 timer/线程/依赖；实际外观、Portal 与完整性能分层验收。

## 面板与场景

F12 开合面板，确认值保实例内存，重启恢复默认；面板叠加在 tone map 后，隔离 HDR 历史及 Bloom。面板支持滚轮、Tab、方向键、Home/End 和 Enter/Space；对象左拖松开确认，右键或 Esc 回滚。焦点、几何或 seat 变化取消活动捕获。固定基线的曲线、发光粒子及玻璃进入 BVH，运动从基线求姿态并 refit。

| 参数 | 范围 | 默认 |
| --- | --- | --- |
| 反射强度 F0 | 0.04–0.40 | 0.04 |
| 反射粗糙度 | 0–0.35 | 0 |
| 反射边宽 | 0.004–0.070 | 0.005 |
| 玻璃颜色 RGB | 各 0–255 sRGB | 255/255/255 |
| 玻璃不透明度、毛玻璃粗糙度 | 0–1 | 0 |
| 锐化 | 0–10 | 2 |
| 玻璃采样/帧 | 1–512 | 40 |
| 俄罗斯轮盘赌起始反弹 | 1–12 | 1 |
| RR 方差抑制 | 0–1 | 0 |
| 曝光 EV | -6–6 | 0 |
| 曲线亮度、宽度、饱和度 | 0–4、0.25–4、0–2 | 各 1 |
| 粒子亮度、大小、饱和度 | 0–6、0.25–4、0–2 | 各 1 |
| 运动速度 | 0–3 | 1 |
| 玻璃累积步进 | 1–16 | 8 |
| 显示 AA 强度、阈值、半径 | 0–1、0.01–0.25、0.5–2 | 0.75、0.0625、1 |

默认玻璃及 RR 开启，Bloom、降噪与暂停关闭。反射沿 Fresnel/F0 概率选择，GGX 反射、Snell 折射、全反射与 Beer 吸收继续参与路径；旧暗反射 cutoff 已退出。边宽改变真实前/侧曲面并同步当前/rest、拾取与 SDF/法线，固定全厚 0.15、前表面 Z=0.295，XY 和圆角保持。

旧玻璃自发光覆层退出 HDR；glass shader 组合背景模糊与真实反射。resolve 在 tone map、AA 和最终锐化后按不透明度平方与 screen guide 软掩码混合受限 tint（线性 RGB × 0.08），并保护 tone 后的真实反射。tint 不随曝光扩白，也不进入 Bloom；真实场景反射与 Bloom 保留。毛玻璃参数模糊透射显示分量，0–1 经平方映射 trace 空间 sigma 0–32，半分辨率纹理复用 Bloom 临时图；奇数尺寸归一中心，小 sigma² 平滑混合。旧局部极值 clamp 曾抵消 0–2 锐化量，AA 后混入原图在强度 1 时也会抵消锐化。当前 resolve 先对 tone 后中心和四邻域采样，再执行至多两次切向采样的 AA；最终从 AA 中心输出，以原始中心减原四邻域均值的高频差计算有界亮度增益，避免 AA 中心恰等于邻域均值时再次抵消锐化，正 RGB 使用相同缩放守色相，暗侧最多减少中心亮度的 20%，亮侧受 RGB headroom 与半局部亮度范围预算限制。饱和通道、AA 后完全黑色和无高频内容保持各自边界。锐化量 0 精确旁路；噪声、饱和、缩放及高不透明度遮蔽细节待验。

AA 默认开启，玻璃累积步进 1–16、默认 8，关闭时有效步进为 1；另有局部边缘方向 display AA。关闭 AA 时背景采用硬覆盖、显示 AA 关闭，玻璃相机 Monte Carlo 继续保原子像素抖动。玻璃路径预算 N 默认 40，静态进度目标默认 512，玻璃目标沿公式 `ceil(目标/有效步进)×N` 默认为 2560；进度计数代表玻璃累积，背景无每像素多路径采样。相同相机路径将贡献分成透射及反射，各自以 F32 多帧统计，再直接相加。玻璃关闭或移出屏幕时停止累积；动态玻璃保 EMA；静态场景缓存几何与 prefix，玻璃采样的每次 seed 前重绘背景，采样完成后 idle，纯 UI 且无采样/背景变化仅运行原 post。RR 在当前贡献后按吞吐存活概率终止、存活补权 `1/p`；方差抑制默认 0。高预算成本、孤立亮点及噪声需实际验收。

RGB、不透明度、模糊、锐化、曝光及 AA 强度/阈值/半径调整保采样历史；F0、反射粗糙度、几何、RR、预算及 AA 开关/累积步进改变时清历史。AA 开关与 Defaults 使背景缓存失效。静态降噪开关保历史，动态 EMA 切换清历史。右侧 380 宽面板以两行三列显示 Scene 场景、Curves 曲线、Particles 粒子、Glass 玻璃、Render 渲染、Sampling 采样六分类，默认 Render；13 个可折叠 section 覆盖全部 39 项和 7 个 Ramp，滑条约 44、其他行约 32、分组约 28 高。分类滚动与分组展开各自保实例内存，关闭 F12 保状态、重启复位；绘制、命中、Tab 和焦点可见性共用 items 布局，Enter/Space 切换分类或分组，仅可见项参与 Tab，隐藏前取消捕获并退休焦点。分类变化仅属 UI，场景、默认值和 GPU 资源门保持。编辑区开合及 resize 后重新 reveal 当前焦点；宽小于 260 或高小于 180 时仅显示放大提示并暂停隐藏参数交互，放大保原面板状态。7 个 Ramp 共用按需打开的顶部编辑器，顶部对齐 `header_height`（上限为窗口高度的 0.3）；“完成”关闭并保值，切换分类或折叠所属分组同样关闭并保确认值。首次激活关闭的 Ramp 只打开，已打开时再次激活切插值。灰度渐变、曲线、节点标记、位置/值滑条、增删和三种插值共用固定 210 高内容与独立滚轮视口，小窗裁剪，列表独立滚动。端点位置固定、删除禁用，内部节点位置受相邻节点约束，最多 8 节点。Tab 先取消当前编辑；焦点、seat、尺寸、F12、右键或 Esc 变化回滚完整 Ramp 快照，后续移动和松开失效；活动捕获期间重复按下保持原捕获。键盘上下选择节点，左右调整位置、Shift+左右调整值，Home/End 对应 0/1，Insert 添加、Delete 删除，I 或 Enter/Space 切换插值。

曲线宽度和粒子大小 Ramp 默认线性：按各组原始 baseline 半径最小/最大值归一化横坐标，输出映射回半径并乘全局倍率；平直 Ramp 统一各组大小，等值范围使用 0.25r–1.75r，identity 保持原始 bit，端点显式 clamp。曲线/粒子亮度和饱和度四个 Ramp 使用真实对象 ID 稳定 hash 横坐标，0–1 输出映射 0–2 倍率，默认平直 0.5；同一曲线各 capsule 一致，每帧沿 baseline 派生，饱和度最终 clamp 0–2 并守负值。原六个全局参数保留为倍率，速度保持全局控制。曲线和粒子参数从不可变 rest/材质基线派生；半径同步 current/rest、BVH、拾取与灯表，零亮度退休灯源并预留恢复容量。速度调整先结算原速度区间，0 冻结，设置仅留当前实例。曲线以薄层 sheet 多层合成：`p.b.w=1` 标记曲线，`emission.w` 为独立 opacity，能量与覆盖分离；旧 capsule 使用 0。透明层按深度续行，opacity 0 跳过可见 guide、1 遮挡后方，阴影独立累积透射；相邻曲线深度间隔 0.00001，以独立 0.000001 epsilon 沿真实平面续行，曲线束总深度约 0.00167，几何、BVH、拾取与反射同源。场景采用左右 Bezier 导向线组成 ruled surface 后生成曲线，曲线 profile 提供 0–1 变化；opacity 暂无独立 F12 项。粒子按真实 Arc 轨道身份继承所属曲线的整体位移及拖动，保自身偏移；当前采用 37 秒静态采样基线，沿轨进度与完整面形变动画继续独立。每次姿态更新按真实 motion ID 计算一次运动，并缓存对象位移供同曲线的 128 段及关联粒子复用；曲线保持各自运动。

Glow Ramp 横轴左 0 为高亮、右 1 为暗。Bloom 提取取 2×2 downsample 的 HDR 颜色 `c`，计算曝光前相对线性亮度 `L = dot(c, (0.2126, 0.7152, 0.0722))`，以 `x = 1/(1+L)` 压缩输入，高亮趋近 0、黑色为 1；采样与几何位置无关。LUT gain 仅在提取原 threshold 和 soft shoulder 时乘一次，RGB 同比例保持色相；阈下和黑色保持零。默认平直 1 保原 Gaussian 和默认 Glow，平直 g 将强度缩放为 g，平直 0 关闭 Glow。水平与垂直空间模糊均使用标准 dense Gaussian。257 点 LUT 的 Constant 阶跃至多 1/256 平滑过渡属于亮度压缩输入域。调整仅影响显示 Bloom，保采样历史、几何、真实光源、玻璃背景模糊及涂层。

## 滚动与降噪

F12 六分类/Ramp 分别持纯 `pion_ui::scroll::SmoothScroll`，显示位置共用于绘制和命中。轮滚按宿主帧时钟临界阻尼，precise pixel/finger 直接沿平台输入；键盘 reveal、分类/折叠、几何/范围变化、按下/捕获、关闭/失焦取消旧惯性。GPUI 与独立 Wayland 入口各沿现有帧回调，无新 timer/thread；GPUI 通用 ScrollHandle 适配归 `native/gpui/src/controls/scroll.rs`，Textarea caret/IME 保原 owner。

降噪以真实 Snell/Fresnel/Beer 的确定性 delta 透射及首反射生成导向，再对随机残差作两尺度辐射/几何导向过滤，首级空间残差方差约束第二层。累计路径达到 128 时撤去空间滤波，原 MC/RR、F32 历史和 primary guide 保持；静态开关保历史。导向和残差重用两张 scratch，后者重建回 Composite，Bloom/resolve 共读同一输出，删去重复 filtered bind groups。DenoiseSmall 区间含导向及首级过滤，沿同一 validated BVH 容量编译两条管线；图像分辨率/预算与 4K 准入保持。导向额外计算两条无 RR 的 delta 近似路径，仅属显示重建；粗糙反射、高阶分支、完整动态外观和成本矩阵继续待验。方案参考与限定 GPU 收据见[接线记录](../../docs/native/gpui-glass-composer.md)。

## 渲染资源与范围

BVH 使用 median 分割，leaf 至多 4 个 primitive，校验最大深度 64；遍历保持 near 优先、距离相等时 right 优先和 closest-hit。validated 场景的真实最大深度直接生成专用 WGSL 常量栈；场景拓扑增长超过当前容量时，在 validation error scope 内沿原 layout 重编译 trace。节点保原 48 B ABI，`min.w/max.w` 为 0，无 parent bits 或 stackless 路径；玻璃 secondary 光学路径与雾场保持。

显示顺序为 tone → AA → final sharp → coat → sRGB → F12，锐化统计不反馈历史，未新增 pass、纹理或 uniform；单像素至多 7 次 `display_color`，即 56 次 HDR/Bloom load，另有条件性的 mask 17 次和 reflection 1 次，属于访问上界而非帧率指标。面板 GPU 将相邻同物理 scissor 且顶点范围连续的批次合并，保混合顺序、裁剪、atlas 和预算，跨裁剪区域保持原顺序。

176 字节 uniform 供 trace、bloom、glass、resolve、denoise 使用，玻璃另有 16 B 私有 uniform binding 14（实际索引、ROI origin XY、媒体模式 0/1），binding 13 为共读的光栅 HDR 背景；旧环境纹理/sampler 已退休，binding 15 复用为 64 B UI 材质，16 复用为 RGBA16F 光学导向写入；panel 保持独立 ABI，Bloom 独立 storage LUT 为 257 个 f32、1028 B；`quality.w` 为 AA 强度，`post.yzw` 为阈值、半径和开关；resolve 增加 guide 与 raw reflection binding，跟随当前 history ping-pong buffer，无新增每帧图像。Base、反射和 guide 各两张 F32 图，Composite 和滤波使用 RGBA16F，最终显示 alpha 为 1、有限值上限 65504；首级残差 scratch 保有符号 RGB 与空间方差 alpha。Bloom 三张半分辨率图先供背景模糊、后覆盖用于 Bloom；顺序为模糊、composite、denoise、Bloom、resolve、F12。背景 target 复用首级 denoise 的 `f[0]` RGBA16F scratch，精度保持：每次 seed 依次执行背景光栅、seed/玻璃 ROI 读取、composite，再由 denoise 覆盖 scratch；无采样/背景变化的普通 UI 帧沿 post；开启降噪的 post-only 帧亦重绘光栅以重建光学导向，避免复用已被残差覆盖的背景。静态玻璃累积期间每次 seed 重绘背景，prefix 仅 dirty 时重建，几何缓存、GPU 顶点缓冲复用。单套帧资源估算为全分辨率 120 B/像素、半分辨率 24 B/像素，沿 1 GiB 图像准入门且无自动降尺度；4K 1× 为 1,045,094,400 B，可通过该门。雾和 prefix 纹理、CPU field、顶点、staging、density、atlas、driver、旧资源、在途和 swapchain 另计，完整峰值及平台待验；物理路径、分辨率、采样预算与精度保持。

背景直接光栅化同一 Scene 的 168 条各 128 段曲线及 3600 粒子，保真实 opacity；共享 miter strip 连接及端帽避免重叠双算，几何保守扩展 1 physical pixel，以 fwidth 计算可见亚像素 coverage，球体使用 hemisphere 发光近似。顶点 stride 60 B，约 15 万顶点随 profile 变化；缓冲复用、按需 grow 和写入。`MeshWorkspace` 复用 segments、normals、固定双 slot 端点 Join 表及输出缓冲，排序缓存核完整参与的 index/depth float bit keys；私有数值 EndpointHasher 与 paired miters 减少哈希和长度计算，几何与浮点位键仍由真实数据生成，哈希仅用于内部几何处理。`last_pose_affects_background` 与正功率雾标志独立；玻璃姿态、F0、粗糙度、边宽及纯显示调整跳过背景 mesh，黑背景姿态、一般尺寸、颜色、Scene Ramp 与 Defaults 仍使其失效，无实际几何变化的速度调整保缓存；仅雾变化时重建 prefix。Scene.validate 要求背景全部 bounds.max.z 小于实际玻璃背面，XY 拖动及尺寸 Ramp 沿范围校验，几何无自动改写。玻璃 ROI 由真实 box bounds 加 2 px halo 求得：全屏 seed 仅复制背景并清 guide/ref，不查询 BVH 或雾；ROI 首次求交真实玻璃 SDF；中心 miss 仍接纳真实子像素命中，全部 N 条路径共同归一。子像素 miss 复用已作覆盖积分的背景像素，避免 ROI 内二次空间滤波；中心 guide 继续供降噪与显示覆层使用。secondary 查询同一 BVH 和雾并保真实光学路径。ROI 按宽高 dispatch，每像素一个 64 lane workgroup；lane 按 `i=lane; i<N; i+=64` 处理 1–512 条路径，两个各 64 项的 shared vec3 数组约占 2 KiB，经树形归约后由 lane 0 输出 guide、历史及共同 N 归一结果。低 N 有空 lane 开销，完整预算性能矩阵独立验收。seed 保 8×8；路径 seed 由像素、实际序列及路径索引确定，Fresnel 使用共同 phase 分层并保持源概率。随机排列与 f32 归约顺序变化，玻璃噪声图随之变化；像素及统计按所属快照验收。

背景雾为 80×50×12 `Rgba16Float` 三维场：RGB 保存局部入射光估计，A 保存独立密度。当前预设用 59 个柔边三维 Gaussian 密度团沿曲线叠加；细团半径覆盖多个格点、左侧渐入放宽，Z 中心 0.02、Z 半径 0.030 使密度贴近实际发光几何。取预设 37 秒快照作为静态供雾 base，GPU 动态平流密度；照明随真实源更新；散焦粒子本体和 Bloom 独立参与画面。当前真实球与曲线几何的位置、尺寸、emission 和曲线 opacity 形成源功率，以 0.025 world 源格三线性分配并在线性 RGB 累加；局部支持半径 0.105、近源软化 0.006。三维 Gaussian 密度自身无发光；旧自发光雾/Glow planes 与人为 curve hotspot mask 已退出当前渲染。正交相机沿 -Z 生成 80×50×13 RGBA16F prefix（416,000 B），12 区间各两次 midpoint，以 Beer 和 albedo 积分共 24 次；材质按实际深度取 prefix L/T，与 farSky 作 premultiplied alpha 合成。玻璃 secondary 仍沿真实路径查询同一雾场。低分辨率插值、曲线接合与球体 body 均为背景近似。曲线薄带面积及角分布采用近似；源光到雾的阴影、全局 GI 和多重散射留待后续，参考外观与完整性能继续待验。

`GpuFog` 持有 CPU `FogVolume` 和 density 快照：密度实际变化时重算供雾 base A，源变化时更新 f64 照明 RGB 并上传；密度沿三轴预计算 Gaussian。GPU 使用解析 curl 涡流与小扰动、半拉格朗日平流及指数消散补雾，动态 A 与真实几何照明 RGB 合成同一三维场，直视 prefix 和玻璃 secondary 共读；雾自身无发光。该近似省略完整压力求解与碰撞。流动仅沿宿主 `scene_seconds` 推进，暂停、减少动效、失焦或速度为零时冻结；单步 dt 上限 0.1 秒，超出部分丢弃，无补帧。首次、Defaults 和真实密度变化重种；仅照明变化保留动态密度并重新合成。clock plan 在 submit、validation 和既有 poll 成功后提交，未知完成沿原 owner 持有；无新线程、timer、等待或依赖。体素和有界稠密源格 scratch 复用，active 索引按旧字典序累加，保照明源、精度及采样预算。`Scene::last_pose_affects_fog` 仅对实际正 RGB 功率源的位移置位；玻璃姿态、F0/粗糙度/边宽及纯显示调整无需因此更新雾，光源尺寸、颜色、亮度、opacity、相关 Ramp 与 Defaults 的变化走 dirty 更新。初始化及玻璃开关重建场景缓冲时冷建雾；resize 重建帧资源并沿用场景缓冲。

额外内存按资源分账：CPU field 约 768,000 B，RGBA16F 纹理 384,000 B；稠密源格 77×53×21、共 85,701 个 f64 RGB cells，2,056,824 B（约 1.96 MiB），occupied 与 active 另计。density 快照约 59×28 B；GPU 流动额外使用两张 RGBA16F 3D 密度 ping-pong 和一张固定合成输出，共 1,152,000 B，私有 uniform 64 B。每帧小型 motion maps、上传暂存及其他资源另计；实际容量和 allocator 开销随实例变化。离线、实际 GPU 及本机流动窗口的限定结果见[集中收据](../../docs/gpui-ui-background-reset.md)，完整动画视觉、平台及资源峰值待验。

`PION_NATIVE_BACKGROUND_REFERENCE=1` 启用固定尺寸、暂停、隐藏玻璃的比较 fixture，常规默认行为保持。显式 `PION_NATIVE_CAPTURE_PPM` 指定绝对新 `.ppm` 路径，`PION_NATIVE_CAPTURE_SIZE=WIDTHxHEIGHT` 可指定预期 buffer 尺寸；仅复制所属 surface 的真实渲染结果，等待实际 GPU 收口，未知时保留资源。此路径独立于剪贴板、系统输入及全屏捕获。截图仅在实际 buffer 尺寸匹配时完成，高 DPI 下的精确尺寸准入与不匹配收口继续待验。

`PION_NATIVE_REDUCED_MOTION`、`PION_NATIVE_FORCED_COLORS`、`PION_NATIVE_BACKGROUND_DIAGNOSTICS` 严格接受 0/1；减少动效冻结，强制色彩采用黑底高对比 UI，诊断输出 CPU cadence 和普通成功帧的 CPU 分段 mean/max（acquire、场景准备、编码、submit/present 调用、scope pop/poll 与总计），按实际 render 调用至少间隔 5 秒聚合；截图、forced-colors 和失败帧排除；静态玻璃采样最后一帧可 flush 已记录成功样本，无额外 poll 或重绘。默认关闭；显式诊断且 adapter 支持 `TIMESTAMP_QUERY` 才启用 16 stage GPU 时间，含 FogPrefix、BackgroundRaster、BackgroundSeed，FogAdvect 与 FogCompose 追加且保留旧索引，缺支持时保留 CPU 诊断。每实例自有 3 槽、每槽 32 queries，按 stage 256 B stride 使用各 4096 B resolve/readback buffer，显式 buffer 共 24,576 B，query 和 driver 资源另计；默认无 feature 或资源。submitted 后立即登记 pending，validation 和既有 device poll 成功后 accept 才可发布；map 未知持原槽，失败帧、截图 request pending 和 forced-colors 帧排除。随已有回读结果至少间隔 5 秒报告；静态完成可直接 flush 已收结果（包括不足 5 秒），无需额外 poll 或帧，末尾 pending 或槽满可能缺样，缺 pass 为 unmeasured。无新增等待、线程、timer 或强制帧。GPU 时间区间可能包含调度抢占，与 CPU present 调用及合成器实际展示分别计量，不报告 FPS。`cosmic-text` 使用系统字体，无字体捆绑、上传或联网；依赖许可与最终构件沿 G7 审查。

用户签收的 soft glass 330 形状、历史构件及窗口收据均限各自快照；v555 艺术反射快照已被用户拒绝。旧反射回退快照已有获准离线构件、定向回归及新窗口收据；先前轴向 Ramp 快照已有获准限定离线构件、定向回归及所属新窗口收据；锐化与分类面板快照已有获准离线构件、定向回归及所属新窗口收据。辉光亮度 Ramp 修正的离线构件、定向回归及新窗收据限其历史快照；混合渲染源码与所属验证收据见集中记录；参考外观继续迭代。Ramp 交互和视觉、GPU/present、512 高预算及跨平台矩阵继续独立跟踪，见[背景记录](../../docs/gpui-ui-background-reset.md)。当前构件、失败历史及窗口/退出收据集中记于背景记录；新窗口最终退出继续独立验收。

独立运行可在 `native/raytrace/` 使用 `cargo run --offline --locked --`；`--samples 1..4096` 为 base 静态目标，默认 512，`--bounces 1..12` 默认 6，`--render-scale 0.25..1` 默认 1。统一入口使用 `./dev.sh`；持续离线视觉迭代的授权范围见项目 `AGENTS.md`，本轮自有 surface 指定新路径 PPM 与尺寸截图已获授权；其他截图、新依赖、联网、系统输入、剪贴板、业务及发行另行授权。
