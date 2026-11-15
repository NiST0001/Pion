# GPU 光追开发窗口

`native/raytrace/` 提供 Linux Wayland/Vulkan 软件 BVH 光追、HDR 处理和 F12 同 surface 面板。统一入口 `scripts/dev-native.mjs` → `native/gpui` 的 `pion-native-dev` wrapper 与独立 bin 共用 `window::run_with_preferences`；前者保留 Node 诊断及关闭屏障，业务 UI 暂停，后者无 Node/Agent/认证/profile 接线。

## 面板与场景

F12 开合面板，确认值保实例内存，重启恢复默认；面板叠加在 tone map 后，隔离 HDR 历史及 Bloom。面板支持滚轮、Tab、方向键、Home/End 和 Enter/Space；对象左拖松开确认，右键或 Esc 回滚。焦点、几何或 seat 变化取消活动捕获。固定基线的曲线、发光粒子及玻璃进入 BVH，运动从基线求姿态并 refit。

| 参数 | 范围 | 默认 |
| --- | --- | --- |
| 反射强度 F0 | 0.04–0.40 | 0.04 |
| 反射粗糙度 | 0–0.35 | 0 |
| 反射边宽 | 0.004–0.070 | 0.040 |
| 玻璃颜色 RGB | 各 0–255 sRGB | 255/255/255 |
| 玻璃不透明度、毛玻璃粗糙度 | 0–1 | 0 |
| 锐化 | 0–10 | 2 |
| 玻璃采样/帧 | 1–512 | 64 |
| 俄罗斯轮盘赌起始反弹 | 1–12 | 1 |
| RR 方差抑制 | 0–1 | 0 |
| 曝光 EV | -6–6 | 1 |
| 曲线亮度、宽度、饱和度 | 0–4、0.25–4、0–2 | 各 1 |
| 粒子亮度、大小、饱和度 | 0–6、0.25–4、0–2 | 各 1 |
| 运动速度 | 0–3 | 1 |
| primary AA 采样 | 1–16 | 8 |
| 显示 AA 强度、阈值、半径 | 0–1、0.01–0.25、0.5–2 | 0.75、0.0625、1 |

默认玻璃、Bloom、降噪及 RR 开启，暂停关闭。反射沿 Fresnel/F0 概率选择，GGX 反射、Snell 折射、全反射与 Beer 吸收继续参与路径；旧暗反射 cutoff 已退出。边宽改变真实前/侧曲面并同步当前/rest、拾取与 SDF/法线，固定全厚 0.15、前表面 Z=0.295，XY 和圆角保持。

旧玻璃自发光覆层退出 HDR；glass shader 组合背景模糊与真实反射。resolve 在 tone map、AA 和最终锐化后按不透明度平方与 screen guide 软掩码混合受限 tint（线性 RGB × 0.08），并保护 tone 后的真实反射。tint 不随曝光扩白，也不进入 Bloom；真实场景反射与 Bloom 保留。毛玻璃参数模糊透射显示分量，0–1 经平方映射 trace 空间 sigma 0–32，半分辨率纹理复用 Bloom 临时图；奇数尺寸归一中心，小 sigma² 平滑混合。旧局部极值 clamp 曾抵消 0–2 锐化量，AA 后混入原图在强度 1 时也会抵消锐化。当前 resolve 先对 tone 后中心和四邻域采样，再执行至多两次切向采样的 AA；最终从 AA 中心输出，以原始中心减原四邻域均值的高频差计算有界亮度增益，避免 AA 中心恰等于邻域均值时再次抵消锐化，正 RGB 使用相同缩放守色相，暗侧最多减少中心亮度的 20%，亮侧受 RGB headroom 与半局部亮度范围预算限制。饱和通道、AA 后完全黑色和无高频内容保持各自边界。锐化量 0 精确旁路；噪声、饱和、缩放及高不透明度遮蔽细节待验。

AA 默认开启：primary jitter-stratified 采样 1–16、默认 8，另有局部边缘方向 display AA；关闭时有效背景批次为 1。中心 guide 判为玻璃的像素每帧使用实际玻璃路径预算 N，静态 base 目标默认 512，玻璃目标 `ceil(base目标/有效背景批次)×N`，默认 4096；部分批次按实际路径数归一。相同相机路径将贡献分成透射及反射，各自以 F32 多帧统计，再直接相加。primary Monte Carlo 仍保留，AA 使用软件采样与显示滤波。RR 在当前贡献后按吞吐存活概率终止、存活补权 `1/p`；方差抑制将概率向 1 混合，默认 0。高预算成本、孤立亮点及噪声需实际验收。

RGB、不透明度、模糊、锐化、曝光及 AA 强度/阈值/半径调整保采样历史；F0、反射粗糙度、几何、RR、预算及 AA 开关/采样数改变时清历史。静态降噪开关保历史，动态 EMA 切换清历史。右侧 380 宽面板以两行三列显示 Scene 场景、Curves 曲线、Particles 粒子、Glass 玻璃、Render 渲染、Sampling 采样六分类，默认 Render；13 个可折叠 section 覆盖全部 39 项和 7 个 Ramp，滑条约 44、其他行约 32、分组约 28 高。分类滚动与分组展开各自保实例内存，关闭 F12 保状态、重启复位；绘制、命中、Tab 和焦点可见性共用 items 布局，Enter/Space 切换分类或分组，仅可见项参与 Tab，隐藏前取消捕获并退休焦点。分类变化仅属 UI，场景、默认值和 GPU 资源门保持。编辑区开合及 resize 后重新 reveal 当前焦点；宽小于 260 或高小于 180 时仅显示放大提示并暂停隐藏参数交互，放大保原面板状态。7 个 Ramp 共用按需打开的顶部编辑器，顶部对齐 `header_height`（上限为窗口高度的 0.3）；“完成”关闭并保值，切换分类或折叠所属分组同样关闭并保确认值。首次激活关闭的 Ramp 只打开，已打开时再次激活切插值。灰度渐变、曲线、节点标记、位置/值滑条、增删和三种插值共用固定 210 高内容与独立滚轮视口，小窗裁剪，列表独立滚动。端点位置固定、删除禁用，内部节点位置受相邻节点约束，最多 8 节点。Tab 先取消当前编辑；焦点、seat、尺寸、F12、右键或 Esc 变化回滚完整 Ramp 快照，后续移动和松开失效；活动捕获期间重复按下保持原捕获。键盘上下选择节点，左右调整位置、Shift+左右调整值，Home/End 对应 0/1，Insert 添加、Delete 删除，I 或 Enter/Space 切换插值。

曲线宽度和粒子大小 Ramp 默认线性：按各组原始 baseline 半径最小/最大值归一化横坐标，输出映射回半径并乘全局倍率；平直 Ramp 统一各组大小，等值范围使用 0.25r–1.75r，identity 保持原始 bit，端点显式 clamp。曲线/粒子亮度和饱和度四个 Ramp 使用真实对象 ID 稳定 hash 横坐标，0–1 输出映射 0–2 倍率，默认平直 0.5；同一曲线各 capsule 一致，每帧沿 baseline 派生，饱和度最终 clamp 0–2 并守负值。原六个全局参数保留为倍率，速度保持全局控制。曲线和粒子参数从不可变 rest/材质基线派生；半径同步 current/rest、BVH、拾取与灯表，零亮度退休灯源并预留恢复容量。速度调整先结算原速度区间，0 冻结，设置仅留当前实例。曲线以薄层 sheet 多层合成：`p.b.w=1` 标记曲线，`emission.w` 为独立 opacity，能量与覆盖分离；旧 capsule 使用 0。透明层按深度续行，opacity 0 跳过可见 guide、1 遮挡后方，阴影独立累积透射；相邻曲线深度间隔 0.00001，以独立 0.000001 epsilon 沿真实平面续行，曲线束总深度约 0.00167，几何、BVH、拾取与反射同源。场景采用左右 Bezier 导向线组成 ruled surface 后生成曲线，曲线 profile 提供 0–1 变化；opacity 暂无独立 F12 项。粒子按真实 Arc 轨道身份继承所属曲线的整体位移及拖动，保自身偏移；当前采用 37 秒静态采样基线，沿轨进度与完整面形变动画继续独立。

Glow Ramp 横轴左 0 为高亮、右 1 为暗。Bloom 提取取 2×2 downsample 的 HDR 颜色 `c`，计算曝光前相对线性亮度 `L = dot(c, (0.2126, 0.7152, 0.0722))`，以 `x = 1/(1+L)` 压缩输入，高亮趋近 0、黑色为 1；采样与几何位置无关。LUT gain 仅在提取原 threshold 和 soft shoulder 时乘一次，RGB 同比例保持色相；阈下和黑色保持零。默认平直 1 保原 Gaussian 和默认 Glow，平直 g 将强度缩放为 g，平直 0 关闭 Glow。水平与垂直空间模糊均使用标准 dense Gaussian。257 点 LUT 的 Constant 阶跃至多 1/256 平滑过渡属于亮度压缩输入域。调整仅影响显示 Bloom，保采样历史、几何、真实光源、玻璃背景模糊及涂层。

## 渲染资源与范围

显示顺序为 tone → AA → final sharp → coat → sRGB → F12，锐化统计不反馈历史，未新增 pass、纹理或 uniform；单像素至多 7 次 `display_color`，即 56 次 HDR/Bloom load，另有条件性的 mask 17 次和 reflection 1 次，属于访问上界而非帧率指标。面板 GPU 将相邻同物理 scissor 且顶点范围连续的批次合并，保混合顺序、裁剪、atlas 和预算，跨裁剪区域保持原顺序。

176 字节 uniform 供 trace、bloom、glass、resolve、denoise 使用，panel 保持独立 ABI，Bloom 独立 storage LUT 为 257 个 f32、1028 B；`quality.w` 为 AA 强度，`post.yzw` 为阈值、半径和开关；resolve 增加 guide 与 raw reflection binding，跟随当前 history ping-pong buffer，无新增每帧图像。Base、反射和 guide 各两张 F32 图，Composite 和滤波使用 RGBA16F，显示 alpha 为 1、有限值上限 65504。Bloom 三张半分辨率图先供背景模糊、后覆盖用于 Bloom；顺序为模糊、composite、denoise、Bloom、resolve、F12。旧单套估算全分辨率 120 B/像素、半分辨率 24 B/像素，4K 共 1,045,094,400 B，低于 1 GiB；新增体积纹理 384,000 B（约 375 KiB）另计，CPU field、staging、density、atlas、旧资源、在途和 swapchain 另计，此估算留作历史口径。

背景雾为 80×50×12 `Rgba16Float` 三维场：RGB 保存局部入射光估计，A 保存独立密度。当前真实球与曲线几何的位置、尺寸、emission 和曲线 opacity 形成源功率，以 0.025 world 源格三线性分配并在线性 RGB 累加；局部支持半径 0.105、近源软化 0.006。三维 Gaussian 密度自身无发光；旧自发光雾/Glow planes 与人为 curve hotspot mask 已退出当前渲染。shader 对每段最多 24 次硬件三线性采样，按 Beer 透射与单散射积分；场分辨率、有限步数及多层透明续行带来近似。曲线薄带面积及角分布采用近似；源光到雾的阴影、全局 GI 和多重散射留待后续，本轮已有获准离线构件、定向回归及所属 surface 截图收据；参考外观与完整性能继续待验。

`PION_NATIVE_BACKGROUND_REFERENCE=1` 启用固定尺寸、暂停、隐藏玻璃的比较 fixture，常规默认行为保持。显式 `PION_NATIVE_CAPTURE_PPM` 指定绝对新 `.ppm` 路径，`PION_NATIVE_CAPTURE_SIZE=WIDTHxHEIGHT` 可指定预期 buffer 尺寸；仅复制所属 surface 的真实渲染结果，等待实际 GPU 收口，未知时保留资源。此路径独立于剪贴板、系统输入及全屏捕获。截图仅在实际 buffer 尺寸匹配时完成，高 DPI 下的精确尺寸准入与不匹配收口继续待验。

`PION_NATIVE_REDUCED_MOTION`、`PION_NATIVE_FORCED_COLORS`、`PION_NATIVE_BACKGROUND_DIAGNOSTICS` 严格接受 0/1；减少动效冻结，强制色彩采用黑底高对比 UI，诊断输出 CPU cadence。`cosmic-text` 使用系统字体，无字体捆绑、上传或联网；依赖许可与最终构件沿 G7 审查。

用户签收的 soft glass 330 形状、历史构件及窗口收据均限各自快照；v555 艺术反射快照已被用户拒绝。旧反射回退快照已有获准离线构件、定向回归及新窗口收据；先前轴向 Ramp 快照已有获准限定离线构件、定向回归及所属新窗口收据；锐化与分类面板快照已有获准离线构件、定向回归及所属新窗口收据。辉光亮度 Ramp 修正的离线构件、定向回归及新窗收据限其历史快照；本轮体积背景已有离线构件、定向回归及所属 surface 截图收据；参考外观继续迭代。Ramp 交互和视觉、GPU/present、512 高预算及跨平台矩阵继续独立跟踪，见[背景记录](../../docs/gpui-ui-background-reset.md)。当前构件、失败历史及窗口/退出收据集中记于背景记录；新窗口最终退出继续独立验收。

独立运行可在 `native/raytrace/` 使用 `cargo run --offline --locked --`；`--samples 1..4096` 为 base 静态目标，默认 512，`--bounces 1..12` 默认 6，`--render-scale 0.25..1` 默认 1。统一入口使用 `./dev.sh`；持续离线视觉迭代的授权范围见项目 `AGENTS.md`，本轮自有 surface 指定新路径 PPM 与尺寸截图已获授权；其他截图、新依赖、联网、系统输入、剪贴板、业务及发行另行授权。
