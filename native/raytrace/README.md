# GPU 混合渲染开发窗口

`native/raytrace/` 是 GPUI 使用的 Vulkan 渲染库，负责背景、玻璃光学、HDR 和画面参数。`scripts/dev-native.mjs` → `native/gpui` 的 `pion-native-dev` 管理窗口与输入，调用 `Renderer::new_shared` 和 `render_into` 系列接口，复用同一设备、队列和目标。

## 内置程序背景、本机 SVG 与显式媒体

[「黎明海面」](src/shaders/dawn_procedural.wgsl)是 GPUI 默认背景。专用管线在背景 pass 按窗口尺寸、种子和宿主时钟绘制天空、银色斜带、岸线、太阳及海浪，像素薄雾与辉光直接由着色器生成。只有一个 32 B uniform，无输入纹理；输出线性 SDR，直视、Frost 和倒角倒影共用同一背景帧。种子 `dawn_seed` 是 u32，默认 619，保留旧值，外观页省去编辑入口。旧曲线／粒子背景光栅、独立体积雾平流／合成／深度积分及背景 Bloom 已退出。

[像素城市](src/landscape/)共用 `Canvas`、建筑、植被与人物笔刷，四套构图见 [scenes.rs](src/landscape/scenes.rs)。安装时生成所选场景的一张 1280×620 RGBA8Unorm 材质图（3,174,400 B），左侧 1100×620 为景物，右侧分区存放人物上身与衣摆、旗帜、固定腿脚，末行另存枫树枝头坐标。景物四通道依次存灰度、自发光、橙光散射和材质编号。[landscape.wgsl](src/shaders/landscape.wgsl) 用 16 B 视口／时间／场景参数，在原背景 pass 内绘制风动、环光和雾。衣摆随风形变后覆盖原位的腿脚。赛博废墟的长发由三层交叠的发束组成，轮廓光沿发束边缘绘制。风沿整列像素上下移动发束和高光，发根固定，相邻列的相对位移至多一格。奥术环城在同一 draw 中按枝头位置生成枫叶，阵风、局部回旋和每圈独立的起点带动翻转缓落。两处水景按连续波相在 4 或 8 倍方块上采样倒影，岸线和成带的反光随波移动。赛博废墟的各波相按废墟圣环频率的 2/3 取整圈，保持 256 秒循环连续。工作灯及光束偶发闪断，只有 `DISPLAY` 材质参与屏幕错行。赛博废墟的十字灯、工业核心的 A-07 和下方发光文件图标用 `STEADY_DISPLAY` 保持原亮度与散射，奥术环城的 Oneiron 招牌沿 `DECK` 绘制。方块按基准格的 1、2、4、8 倍绘制。画面边界按窗口物理像素计算，画外只显示石墨灰。景物与落叶共用向内的渐变带，宽度取单侧留白的两倍，最多 105 个场景单位。窗口缩放复用材质图，稳定帧复用原背景与 Frost；时钟每 256 秒循环，原尺寸直视沿黎明的硬像素路径。

首次进入外观页，[WallpaperGallery](src/dot_matrix/gallery.rs) 用相同的黎明与城市着色器和实际种子绘制 512×288 的五张静帧。后台准备，窗口队列一次提交，后台只读独立 BGRA8 sRGB 小图，GPUI 在本窗复用。当前壁纸、时钟、玻璃合成与正常帧路径保持。点击卡片切换并保存。

作者本机彩色 SVG 继续可用；在「设置 → 外观 → 背景」填写本机 SVG 文件的完整绝对路径，按回车或点击「SVG 背景」卡片切换，沿用 `svg` 偏好。颜色、透明度、大小和运动由独立 SVG 定义。现有背景 pass 居中等比放入完整画布，无裁切、拉伸或自动像素化；同一背景附件与有限后壁供玻璃透射和倒角倒影采样。无 HDR 亮部提升、前景灯或新全尺寸背景附件。

GPUI侧负责加载及播放：文件、栅格、节点、轨道等软件小门已退出，沿实际XML/usvg及设备尺寸。支持 SVG XML 内联 SMIL 的数值透明度、几何属性及平移／缩放／旋转，含显式关键值与时点或起止值、线性／离散插值、时间偏移及有限／无限重复。未适配动画沿现有renderer静态回落，无新增脚本或网络加载能力；实际读取／XML错误报所属失败。宿主时钟沿明确暂停、减少动效和强制色彩控制，额外隐藏／失焦冻结已退出，强制色彩走黑底高对比路径；复用现有 GPUI 后台执行器，同一时间至多有一个栅格任务在途。

旧壁纸值（黎明位图 `dawn-raster`、旧黎明 SVG `dawn`、地平线 `horizon`、`scene` 及传统点阵动效 `cycle`／`wave`／`scan`／`ripple`／`orbit`／`static`）只在内存回落到黎明，沿用有效的已保存种子。启动不写回偏好，旧轮廓路径不自动作为彩色 SVG 读取；旧样式字段、未知字段、用户素材与媒体路径留存。

GPUI 显式 `--background-image` / `--background-video` 可选用本机媒体，或以 `--background-mode media` 使用本地 `backgroundImage` / `backgroundVideo`；仅保存媒体路径不会启用媒体。兼容 CLI `--background-mode dots` 选用壁纸路径，`--background-mode scene` 已退出。独立 raytrace bin 使用同一程序生成黎明和默认种子 619，不读取 GPUI 壁纸或媒体偏好；强制色彩仍走黑底。

## 玻璃光学

### Screen 逐层合成

GPUI 在实测玻璃与灯提交后借用 `Renderer::glass_frame()`，正文准入、guide 和编码只做一次跨层重叠判定。[分层计划](src/renderer/layered.rs)在需要合成时才排序、合并等深层并计算灯面分界，侧栏单独重放仍按分层路径处理。计划随借用结束释放。

层叠帧复用输入缓冲、选择器表和绑定；用编码器顺序复制当前层参数，重放 Frost 另用独立输入。从末层倒推读写顺序，原 HDR／guide 各与一张同规格纹理交替，直视灯只换颜色。首层直接读背景及已有壁纸 Frost；上层从前一层颜色生成磨砂，每条 Frost 链在同一个 compute pass 内按 mip 顺序调度。末层写回固定 HDR／guide，resolve 与 GPUI 保持原视图。无 UI 灯和附件发光时跳过直视灯阶段。限定对照见[帧耗时优化](../../docs/native/history/gpui-frame-cost.md)。

可见表面的实测包围盒出现跨层重叠时，按 `renderer/layered.rs` 定义的顺序合成：BodyBase／BodyRaised → Composer／Topbar → localRaised／附件 3001 → Popup。附件与局部 Raised 共用 rank 4，按真实 frontZ 排序；3000／3002／3003 保 rank 3，退场、零尺寸及未登记形状／材质的结构面退出层计划。有限 UI 直视灯按真实 mount-plane 的深度区间穿插，只合成一次，后方灯随下层颜色透过上层玻璃。同一语义层按真实前面 Z 分组，同 Z 逆绘制替代，所有已准入描述符完整参与。scope 继续决定最前显示归属，后方光学表面保留。每个组复用同一 Screen 配方，从已着色下层重建 Frost，再求折射、反射和逐采样涂层；无重叠路径保原单次 optical 输出。

Lower／Topbar 来源初始化为已合成 Body；Popup 来源按真实 foreground owner 的描述符索引取得语义 rank／frontZ，在该 seat 前紧邻捕获已合成下层，包含更低深度的 Popup。来源 crop 仅在所属 seat 保留，rank 4 的合法 foreground 同样准入，结构 rank 3 保 Lower／Topbar，权限与提问面板所在层复用 Lower。每个 band 回调仍只调用一次。回调签名保持；`transcript_guide_view()` 仅在层叠时提供固定视图，Popup 回调前按需同步该裁剪区内的 base-5 coverage；已合成的下层 RGB 与不透明 alpha 在同一次局部绘制写入下一张颜色纹理，作为重放临时画布；单面返回 None 并跳过 HDR 退休快照。Popup 源紧邻实际 owner 的语义层及深度捕获，保留下方不同深度 Popup 的完整着色。guide 最终 owner 仍取前层；覆盖数字逐层累积，供锐利正文去重。旧单回调 API 继续调用一次；逐来源时序由 `render_into_with_glass_sources` 提供。

层叠新增交替用的 RGBA16F 颜色图（8 B/px）、RGBA32F 归属图（16 B/px）和一层 scratch Frost；复用原 HDR／reflection／guide 工作集。Popup 一组 before／after HDR16 退休快照共两张，按 16 B/crop-px 在 admission 预留，`composited_source_temporary_bytes` 暴露同一 checked 计算。图像保设备尺寸和 checked 算术校验；1 GiB 软件总量拒门已移除，实际分配错误沿原设备路径报告。玻璃 compute 与直视光 capture 按灯面深度穿插，输入／输出纹理分离。整像素均由同一平面覆盖时复用中心命中，四个采样点仍各算坐标、透射、反射与涂层。涂层在真实几何 2×2 样本内完成并逆映射回曝光前线性空间；中间 capture 无显示 AA、锐化和编码，最终 resolve 统一执行一次。有限直视灯在其灯面阶段合成一次，Popup 后续沿下层色透射。

用户截图中的失层来自旧最前面近似、history scope 的下层剔除和仅 Base 涂层。用户本轮明确批准沿轻量 Screen 补逐层，再核开销；旧实体重物理路径保持退出。限定离屏 GPU 与真实 GPUI source／guide 联用收据见 [Screen 记录](../../docs/native/history/gpui-screen-space-glass.md#逐层补齐与限定开销)。真实窗口观感与整帧性能待验；下面单 dispatch 旧时序限无跨层重叠快速路径。

GPUI 与 probe 共用用户确认性能达标的唯一 Screen 配方。`lens_screen` 复用原 SDF 轮廓／L4 高度、chat hit、source／mount、同帧正文重放和几何归属；切角倒角内用有限连续着色法线，轮廓与覆盖保持。折射沿原法线乘有界虚拟厚度作单次 UV／RGB 偏移，磨砂沿可调密度的正权 mip 采样（低／中／高为 4／8／16 tap，默认高），零模糊走清晰采样，边缘用 2×2 AA 作面积近似。反射沿同帧壁纸／已准入正文源取完整 RGB 和轻量 mip 环境足迹；环境平面响应降至此前的 1/4，真实倒角增强，source／clips 保持。有限灯按真实灯面 Z 和精确镜像交点定位，亮部与柔和衰减共用单一面积归一平方柯西光瓣，宽度为 `0.65 × roughness × hypot(真实 gap, 4A/P)`；面积 A／周长 P 定义的有限源横向足迹保贴面灯粗糙度响应，镜像位置与接收角度仍取真实灯面，保物理像素足迹；接收余弦与半向量 Fresnel 连续调制面内及倒角响应。镜面与实际接收点的局部粗糙传输沿同一平方柯西轮廓、宽度和单次面积预算作凸组合；镜面方向失效只退休该分量，正向倒角保粗糙受光。平面两取样位重合时复用镜面计算，粗糙度 0 保锐利；部分源裁剪的最近点继续沿原 clip-box 近似，无新增形状采样积分或图像 pass。发光／反射强度各保持线性 0–4 控制及原偏好。曝光、三源、模糊质量与几何保持；跨层重叠按本轮批准增加阶段与合成图像，按实际图像足迹核算，真实 GUI 观感与整帧性能待验。此前被拒快照保历史范围。原 direct lamp、resolve、guide、锐利文字、输入／IME、重放预算及 owner 保持。用户性能确认与既有 CPU／GPU／窗口收据各守范围；唯一方案的离线构建、定向回归和小尺寸 GPU 核验已完成，详细范围见记录。见[Screen 玻璃记录](../../docs/native/history/gpui-screen-space-glass.md)。

`RenderOptions` 仅保 `render_scale`、`glass_reflections`、`ui_lights`；无 `screen_glass`、`reflection_quality`、`frost_sampling` 运行分叉和独立物理参考入口。旧实体出射、TIR、GGX／W 积分、Full／Coarse、Post／Kawase 与 lamp cache 退出，历史算法及收据见[透射成本](../../docs/native/history/gpui-glass-transmission-cost-cleanup.md)、[快速磨砂](../../docs/native/history/gpui-fast-frost-sampling.md)、[后模糊](../../docs/native/history/gpui-post-transmission-frost.md)和[顶栏对照](../../docs/native/history/gpui-topbar-line-pi-open-comparison.md)。历史未知 GPU owner、许可与验收范围保持。

F12 → 渲染 → 清晰度与采样 →「模糊质量」提供 1／2／3（低／中／高，4／8／16 tap），默认 3。`blur_quality` 为 global-only 稀疏偏好；Delete 清显式值并恢复继承，Defaults 回 3。质量只改变采样密度，零模糊精确旁路；`RenderOptions` 三项保持。旧 `frost_sampling` 仍作 opaque JSON 留存，无运行作用，旧控件保持退出；显式 0、未知 JSON、坏读保源及原保存生命周期保持。

F12 → 玻璃 → 材质提供「色散强度」0–1，缺省 1.00，偏好键 `glass_dispersion`，沿原 RGB 屏幕采样偏移控制色散。全局／局部覆盖、Delete、默认值、取消与确认保存复用现有材质偏好链。

GPUI 的 `PION_NATIVE_UI_LIGHTS`、`PION_NATIVE_GLASS_REFLECTIONS` 缺省均为 `1`，`0`／`1`显式选择，非法环境值回缺省。前者关闭时宿主停采灯表、角灯及灯专属状态帧，renderer 持空灯表和零附件发光；后者关闭 Screen 的屏幕反射近似。F12 → 渲染 → 效果在全局目标提供「动态灯光」和「玻璃反射」，沿原布尔控件即时切换并确认保存；偏好键 `ui_lights`、`glass_reflections` 只接受全局 `0`／`1`。已存显式值优先，缺键才取环境初值；未编辑开关保持稀疏，全局 Defaults 回本次启动初值并清显式键，局部 Defaults 保全局值。环境变量自身不写偏好，开关独立于强制色彩。切换沿唯一 Screen 配方，保原 resolve、设备、队列和帧图像，所属绑定随切换退休；重开灯等待新预绘快照。材质 RGB、不透明度、反射强度、粗糙度、模糊、色散及原局部／全局继承保持；`RenderOptions` 自身和 probe 的灯与反光初值保持开启。

无背景 Bloom、玻璃/UI 全屏 Bloom、跨帧玻璃历史或预热；历史像素读回各归所属快照。

`UiLight::message_strip` 在气泡左侧（AI，橙色）或右侧（用户，淡蓝色）挂载 2.5 logical px 圆端光条。每个准入槽独立登记，按角色解析稀疏 RGB 和亮度，缺省取预设色乘全局色、亮度取全局一半。沿 `corner_light_plane` 实测挂载，kind 2.75 共用 `MountedSegment` 的 64 B 布局、裁剪与有限光瓣，复用顶栏灯的保色灯芯和反光压缩。

Oneiron 的四枚橙色 Composer 角灯保留原切边端点 XY、宽度和功率。沿 Z 从 3000 实际正面朝原灯面移动两面间距的一半，位移最多 120 logical px。输入框自身正面、切边及外露的下层玻璃共用这四枚有限光源，直视时显示同一灯体；GPUI 会话卡与输入框角灯沿唯一 `corner_emitters` 共用 `ui_material::corner_light_plane`，均采用所属正面到公共灯面的半距、至多 120 logical px 抬升，并统一生成 `MountedSegment`。同几何／同材质下光场一致，卡片光场独立于输入框显隐；原端点、功率与渐变保持。`ComposerCorner` 动态 owner 入口保 renderer API 兼容，生产 GPUI 复用上述唯一构造。

Oneiron 的悬浮 Composer 覆在滚动消息之上，保留原滚动视口、末端留白和实测遮盖净空。光学 atlas 重放分为独立 Composer／Topbar／Popup 三源，band 位分别为 1／2／4，各守 barriers、crop、ink 与 owner。逐来源执行局部初始化 → paint → copy atlas，与逐层 Screen 有序交替，最终显示 AA／锐化／编码一次；浮层开启时 Composer 继续保有自身来源。旧互斥与空间相离准入 gate 退出。模型卡片与思考滑条沿 Composer 源。权限与提问面板使用 `GlassPose::request_panel`，与 Composer 共用 Lower 的正文绘制区间和磨砂贴图，磨砂下限 16 logical px。面板及其操作控件在 Z=0.56／0.59，位于菜单和悬停项下方；菜单仍取独立 Popup 源。思考滑条的 `GlassPose::STAR` 贴面只保留由四段内凹圆弧切出的四角星，沿用 Screen 的 L4 倒角和底板所在层，星外按采样点露出原玻璃。最前菜单／悬浮面板沿 Popup 源，自身文字后绘，各源按实际 owner 和覆盖移除重复锐利墨迹。GPUI `paint_transcript_source_for_composited` 按真实 Scene marker 分段，退休已合成 Lower／Topbar 墨迹，保 Composer 前景和 Popup 自字；层间使用 GPU 合成图像，无 CPU 读回或跨帧正文输入。

Composer 部分裁剪保完整 bounds 的轮廓与实际 clip，空 clip 才退出；Lower 的重放 crop 取 Composer 与请求面板可见区域的包围盒，各自按实际轮廓计覆盖。临时玻璃统一使用 effective global 材质（含 Oneiron 缺省），各字段显式 0 保持。三源各按实际磨砂使用独立 replay Frost，最多三层；各层 mip、边界 tap 及过渡两侧固定在自身来源。wall／replay Frost 采用显式 specialization，旧 dummy 尺寸猜测退出；基础壁纸 Frost 仍独立计费。局部 atlas 仍为原三张 2D 图像。

侧栏未读玻璃在实测 0.54 层独立接收列表墨迹（宿主 band 8）。用 HDR 暂存该局部底图，GPUI 在合成图像上画列表，生成该层原有的 wall Frost 后立即还原底图。两面共享一次重放。投影后半厚度遇浮点舍入中点时向内取相邻值，确保中心深度加半厚度精确还原同一正面 Z，保留 5 logical px 透明磨砂；侧栏与 Composer 空间分离，实际玻璃 AA 覆盖复用 Lower 计数。仅侧栏重放也走分层，沿用原光学 atlas 和绑定。

`LensInput` 保 80 B：16 B base、三个 16 B crop 和 16 B Composer world clip；base.y／z 携层 selector，binding 19 绑定 previous-guide。`glass_optics.w` 写 Composer／Topbar／Popup 的 1／2／4 位；`guide.w` 以 base-5 独立计数编码三源覆盖（每源 0–4，按 256 缩放），GPUI 去重参数为 32 B，并携带来源 band。每源独立核裁剪、ink 和 owner，旧单 Lower／双源／48 B ABI 属历史快照。当前验证范围见 [Screen 玻璃记录](../../docs/native/history/gpui-screen-space-glass.md)。

确定性缓存架构保持：背景、Frost 金字塔、光学 HDR/R/guide 分别按各自失效门复用；复用相同布局描述符，纯显示调整与状态前景沿原缓存路径。光学输入（含实测玻璃与灯）变化时重算光学图：无跨层重叠沿单次全帧 dispatch，重叠按层执行，命中时零次。脏帧直接 resolve 一次到本帧目标；GPUI 静态壁纸仅在输入已接纳且未变、目标支持复制时建立或复用同设备已resolve精确底图。`gpui/src/glass_window/graphics_frame.rs`原32MiB缓存资格门与1GiB总帧图像软件门均已退出，实际source／尺寸／格式／COPY_DST资格及真实分配保持。无分区调度、灯缓存或光学历史。

几何变化时，光学通道只向实际场景下标补写位置或内容有变的基础玻璃记录，每帧至多四条（192 B）。玻璃几何变化不单独使壁纸背景失效。直视灯多于八项时，resolve 按原顺序分成至多四组；依据最终像素足迹跳过整组未覆盖该像素的灯。平坦玻璃的镜像与接收点重合，反射沿用同组包围盒，向外扩展灯的 256 logical px 作用半径和顶栏灯位移。`UiStyle.indices.w` 存活跃灯的最大 logical px 世界长度，按原 288 B 布局传递。倾斜面、倒角及顶栏反射保留完整遍历；组内光瓣、能量、直视覆盖与附件十字保持。

`glass_surface::GlassSurface` 将控件逻辑矩形与圆角映射到当前相机。输入框 3000、附件按钮 3001、侧栏 3002 与顶栏 3003 共用材质模型，可逐字段覆盖。Oneiron 登记实测 Composer 3000 与常驻顶栏 3003，首页、对话及设置共用顶栏表面；以下基础板件接合适用于仍登记各板件的路径。附件沿 Z 分离；侧栏与顶栏实测贴合且侧栏覆盖接缝高度时，侧栏保持原深度，顶栏在实测接缝平切，前面下座至侧栏倒角唇口之后，仅留数值 ε；侧栏唇口 Z 为中心深度 + 半厚 − 有效倒角。接缝保持单层归属，间隙、重叠或禁用恢复独立几何。GPUI 的工作区分隔玻璃（竖向 16 / 横向 14 logical px）与聊天气泡等从实测布局注册到现有裁剪临时光学表面列表。Oneiron 的可见普通会话卡（含未选中项）登记为长条八边形玻璃，四个 45° 切角各取 `min(9, 0.20 × 宽, 0.20 × 高)` logical px，完整卡面与裁剪独立。大面积橙色覆层和树层级导线退出。选中态的四枚短橙色有限线段沿四条切边放置；悬停复用相同轮廓、功率较低。光源受可见范围裁剪，参与 Screen 屏幕光瓣照明及原直视合成。会话和任务右键菜单使用独立前景玻璃槽。菜单及悬停项保留 9 logical px 中性磨砂和单位透射增益，厚度位移、倒角折射及可选反光与其他 Screen 玻璃共用。历史导航为逐枚实测、独立裁剪的短条玻璃，整轨玻璃底板退出。以下圆形挂载能力保留为 renderer API 与历史夹具，当前侧栏未采用：圆玻璃可独占一个挂载槽，放在侧栏 3002 前方。该小圆玻璃按半径收限实体倒角（至多半径的 1/24）与厚度（至多半径的一半），保留原背面座位和 36 logical px 圆形轮廓。暂存描述符复用圆形可推导的角半径槽来存倒角上限；透射、曲面受光、倒影与遮挡均读取同一轮廓。屏幕来源及有限灯裁剪沿用 Screen 规则。每帧合计至多 256 个可见描述符，在每层共享的 dispatch 内用临时 workgroup 包围盒掩码保守剔除，逐像素保绘制顺序，无 Y 带索引。重叠边缘沿用最多两道覆盖分界的像素积分规则。前景矩形与挂载圆玻璃在裁剪后沿描述符后缀连续打包；同一帧 uniform 公布分界，供光学候选掩码及前景专属遮挡查询直接跳过普通表面。顺序、取样、预算和遮挡范围保持。描述符分别保存完整表面与可见区域 clip；裁剪截断面积贡献，裁边不生成新的玻璃边缘。分隔条以短边的 1/4 为厚度，正面保原 Base 位置，以 `CHAT_DIVIDER` 标记复用圆角玻璃。轮廓反向缩放抵消 `LensShape.scale` 的 2 倍 XY 标度，保圆角与厚度；L4 单侧倒角在屏幕上加宽至 2 倍，至多占短边 1/4，覆盖与反射斜率共用该标度。临时玻璃倒角由 `screen_roll_span` 计算每个 AA 样本覆盖的法线斜率区间，`screen_filtered_site` 以有限灯包围盒估算投影相交范围，部分覆盖沿交集中点取样、按覆盖比例分配镜面贡献；平面及其余接收面沿原路径。关闭箭头沿 `MountedSegment` 与 `corner_light_plane` 共用会话卡的灯面，照亮可受光的各处玻璃；GPUI 前景整笔渐红，黑描边随悬停减淡。见[修复与限定验证](../../docs/native/history/gpui-divider-arrow-mount.md)。强制色彩下由 GPUI 提供静态高对比分隔条。共享入口沿用 GPUI 设备和错误状态，capture 仅独立入口支持。

悬浮玻璃沿同一 Screen 材质。GPUI 以实测卡面和指针位置计算抬升与双轴投影，文字和命中留在原槽。完整可见的悬浮玻璃在实测裁剪内抬升，保留滚动造成的真实局部裁剪。每个临时描述符保留 48 B，Uniforms 在 256 枚描述符之后追加 64 个 vec4u（1 KiB），按实际裁剪后顺序每面 4 B 存 XY 有符号倾角、抬升量和模型卡材质标记。相同投影下倾角变化也更新光学。倾角调整透射与反光共用的面法线，抬升调制倒角与面内明暗；模型卡沿 Composer 之后的局部 Raised 层取已合成正文与图片，透射磨砂 σ 至少 16 logical px（沿原 32 渲染像素上限），环境反光同步取宽足迹。模型卡静止与悬停均保透射亮度，省去常量铺色、悬浮压暗和临时玻璃涂色，文字保锐利。绑定、图像与阶段保持。

共享下拉的底板、搜索框和选项使用 `GlassPose::picker`，沿选择卡加强磨砂。正面深度与裁剪保持，半厚度上限从 0.020 提到 0.040，仍受实测短边和可用深度限制，沿原倒角法线计算折射。

内容叠层复用同一临时表：Base 沿普通面，Raised 为前方有限薄板；跨层重叠按语义 rank 与真实 frontZ 分组，各层沿 Screen 屏幕偏移、Frost 和涂层求值，下层着色进入上层输入；同语义且同 Z 逆绘制替代。`set_oneiron_layout_glass_scoped` 另收真实 transcript 的 Raised，位于同一前景后缀并保 popup 在末尾。该类面的 scope 仅确定最终 owner，Composer 下方保留光学；各面沿自身实际 clip 与正权像素积分。模型／思考 Raised 沿 Composer 重放源；常驻顶栏和 Popup 各守独立源、实际裁剪与 owner，编码前再核。资源共门、屏幕反射与色散偏好保持；逐层额外阶段沿本轮批准，最终显示处理一次；限定 GPU 和未验范围见[叠层内容玻璃记录](../../docs/native/history/gpui-layered-content-glass.md)。

`set_image_background` 上传显式选取的静态图像，resize 复用源纹理；`update_media_background` 固定 source、拒旧 sequence，同尺寸视频帧原位上传。媒体先经 sRGB 解码；直视取居中 cover 原图，壁纸和媒体连同亮部完整留在有限后方 Z=0 平面供透射与命中的倒角反射采样。前向与平面外无媒体，普通媒体无环绕采样。曝光默认 EV 0；内置程序背景、彩色 SVG 与媒体沿 SDR 显示路径在曝光后截取显示范围，按实际 attachment 仅编码一次 sRGB。下次启动撤去显式媒体选择即可恢复壁纸偏好，缺省为黎明；无原图修改、上传或捆绑。

`set_ui_materials(UiMaterialSnapshot)` 接收额外玻璃与局部十字本体，布局映射见 `ui_material.rs`，有限灯形状见 `shaders/light_support.wgsl`。48 B UI uniform 含玻璃索引和图标姿态，直视与表面照明共用本体；primitive/node buffer 预留 1/2 槽。按钮 `ELLIPSE_GLASS` 使用 XY 仿射、逆转置法线与同源 CPU 投影；宿主动效复用 `ui::animation`，无新 timer/线程/依赖。

## 面板与场景

F12 直达「设置 → 外观 → 画面参数」，再次按 F12 返回工作区。主题、背景和画面参数共用一个滚动区，侧栏保持原分类。「场景」「玻璃」「渲染」分别折叠，默认展开「渲染」。选择全局或具体对象后只显示适用参数，单项可恢复默认或继承。滑杆支持方向键、Home／End，拖动即时预览，松开确认；右键、Esc、窗口失焦、尺寸变化或离页回滚。Delete 清除局部覆盖或可重置的全局字段。确认值沿原工作树偏好保存，显式 0、稀疏继承和未知字段保留。

新安装无偏好时与「恢复全局默认」共用下表的默认值。下表为滑杆交互刻度；持久化沿真实数学域接纳有限合法值，可超刻度上端。bool／模糊质量仍为原离散类型，render scale为正finite。

| 参数 | 滑杆刻度 | 默认 |
| --- | --- | --- |
| 反射强度 | 0–4 | 4 |
| 表面粗糙度 | 0–0.35 | 0.05 |
| 反光曝光 EV、反光衰减 | 各 -50–50 | 4.50、3.65 |
| 色散强度 | 0–1 | 1.00 |
| 反射边宽 | 0.004–0.070 | 0.004 |
| 玻璃颜色 RGB | 各 0–255 sRGB | 255/255/255 |
| 玻璃不透明度 | 0–1 | 0 |
| `毛玻璃模糊` | 0–1 | 常规 0；Oneiron 全局、输入框和顶栏 0.40 |
| 模糊质量 | 1／2／3 | 3（高） |
| UI 光源亮度倍率、玻璃透射亮度倍率 | 各 0–4 | 4、1 |
| 光源曝光 EV | -50–50 | 0 |
| 光源衰减 | -50–50 | 0（保原照明） |
| 锐化 | 0–10 | 0 |
| 曝光 EV | -6–6 | 0 |
| 运动速度 | 0–3 | 1 |
| 显示 AA 强度、阈值、半径 | 0–1、0.01–0.25、0.5–2 | 0.75、0.0625、1 |

默认玻璃开启，暂停关闭。边宽改变真实前/侧曲面并同步当前/rest、拾取与 SDF/法线，独立板全厚 0.15，输入框及贴边板名义前面 Z=0.295，附件前面 Z=0.475，有限 UI 灯发光平面 Z=0.495；接合深度以实际边宽为准。贴边侧栏/顶栏的 XY 圆角为零，光学 bevel 独立于 XY 圆角，按三轴半尺寸夹取。

原单面快速路径在 resolve 的 tone map、AA 和最终锐化后，按不透明度平方与 screen guide 软掩码混合受限 tint（线性 RGB × 0.08），并保护 tone 后的反射；层叠路径在每层真实 2×2 样本内应用同配方涂层，逆映射回曝光前线性空间供上层读取，末端显示处理一次。tint 独立于曝光扩白。单面路径的玻璃专用滤镜完成后，直视 UI 灯按最终目标像素覆盖率合成于前景；层叠路径沿 mount-plane 区间只合成一次，灯与场景共用曝光和一次输出转换，再绘文字与 F12。HDR 的 alpha 记录显示滤镜归属：倒角足迹受保护，外部与各玻璃平面分开。缩放保留常规双线性重建；AA 和锐化的额外邻域仅采用同属采样，避免让边外壁纸出现反光。resolve 先对 tone 后中心和四邻域采样，再执行至多两次切向采样的 AA；最终从 AA 中心输出，以原始中心减原四邻域均值的高频差计算有界亮度增益，避免 AA 中心恰等于邻域均值时再次抵消锐化，正 RGB 使用相同缩放守色相，暗侧最多减少中心亮度的 20%，亮侧受 RGB headroom 与半局部亮度范围预算限制。饱和通道、AA 后完全黑色和无高频内容保持各自边界。锐化量 0 精确旁路；噪声、饱和、缩放及高不透明度遮蔽细节待验。

显示 AA 默认关闭。`panel_layout` 组织分类与分组，`panel` 提供参数定义、显示值和编辑动作，滑杆刻度沿 `control_spec`。曲线／粒子及 Ramp 仅保留旧数据。

玻璃/UI 的 Bloom/halo、旧辉光 Ramp 与 LUT 保持退出；有限 UI 灯芯及其玻璃反射保留。显式媒体路径的顶栏 ID 9000 是单盏填充圆角梯形灯：名义上底/下底×高 48/80×5.5 logical px、相切圆角半径 0.8 logical px、独立基准功率 1.87。下底齐实测顶栏下沿，沿实测槽滑动，窄槽与短栏按可用空间收限。

Oneiron 选中橙短线以 `UpwardSegment` 挂载 3003 下倒角内唇，共享 `lens_mounted_light`，与角灯共用正面到公共灯面的半距、至多 120 logical px 抬升。直视按覆盖保橙，该灯的反射只进入 3003，避免滚动正文玻璃再带回一层灯影。反射沿会话卡、输入框角灯的原粗糙度和有限光瓣，按曝光后的峰值等比压高光，合成时在 SDR 余量内按近似感知亮度相加；Topbar 同帧正文保透射，环境取该层底色，避免同一文字重复作为反光。批组粗筛沿当帧倒角宽度覆盖位移；resize 即时采用新实测槽，正常切页保原动效。分栏顶行对话复用原 `ReplayBody`／Topbar 源透射正文，保 Dock 几何，分区标题及占位退出。实现及限定收据见[统一光感与顶栏接续](../../docs/native/history/gpui-unified-light-topbar-reflow.md)。显式媒体顶栏梯形灯登记为 `UpwardRoundedTrapezoid`。两者显式标记上射，在 Screen 有限灯反射中按实际 receiver 与源底边比较，底边及下方贡献精确为 0；普通 Segment／RoundedTrapezoid 保持原响应。方向以 GPU kind + 0.25 编码，64 B 灯 ABI 保持；直视实体轮廓、clip、像素 AA、颜色功率与 F12 覆盖保持。Oneiron 单灯沿原 `ScalarTransition` 在 240ms 内滑移变宽，快速目标变化从当前显示位置衔接。限定 GPU、几何回归及待验范围见[顶栏上射与切页恢复](../../docs/native/history/gpui-topbar-upward-page-motion.md)；跨区域 clip 的实际视觉与最终预览仍待核。

贴齐顶栏下沿时，以实测下倒角唇口与玻璃座面（含接合下座）调整单一灯面的 Z 向间距：支架贴近倒角，抬升以留足座面净空，止于公共灯面；XY 轮廓与源功率保持。玻璃反射沿 Screen 背景近似和有限灯形状屏幕光瓣求值，保持实际灯面 Z、接收朝向及 clip 距离。直视复用轮廓，在玻璃滤镜后按最终正方形物理像素积分覆盖率，并按实际灯面 Z 核前景遮挡；SDR 先对有灯和无灯端点分别限幅，再按覆盖率在线性显示空间混合，最后统一输出转换。

状态金波沿实测阶段滑动，蓝波依局部指针独立定位；两波均在固定导线上方，各自基准功率为原基线的 2 倍。有限胶囊段按轨道裁剪，段内功率平滑插值，相邻端点同功率。活动边与导线围成一张预裁剪的有限微发光薄膜，分段积分覆盖，重叠面积只计一次；薄膜和胶囊段均沿 Screen 有限形状屏幕光瓣参与反射，直视沿原覆盖合成；玻璃 SDF 法线与 2×2 边缘面积近似保持。平面透射与直视保持原路径。状态条与详情共用一张透明玻璃面，圆端按 Composer 基准和实测尺寸收限；页头随玻璃升降，详情视口固定，布局见 [GPUI 说明](../gpui/README.md)。背景图片内烘焙光晕随原文件保留。

## 实例外观与表面反射

纯 appearance 模型 `UiOverrides` 保存稀疏覆盖，按全局值解析，不保存 resolved 值。F12 按 `visible_targets()` 选择全局、基础玻璃 3000–3003、顶栏灯 9000 和消息光条 9200／9201。旧侧栏灯 100–103、200–202、250、400 只保原登记与偏好；聊天的可见描述符独立于该选择器。玻璃 RGB、不透明度、边宽、反射强度、反射粗糙度、模糊、启用和透射亮度均可逐字段覆盖；附件另有本体亮度，已登记普通光源可覆盖亮度及 RGB 倍率。旧灯 ID 300–303 和 9001 保留在未知 JSON 中。F12 →「玻璃」中，目标选「输入框」或「全局」，在「反射与模糊」调 `毛玻璃模糊`。Oneiron 3000 的各 RGB 通道、不透明度、反射强度、粗糙度、透射亮度和模糊均优先取显式局部值，再取显式全局值。两者均缺省时仅玻璃色调和模糊（0.40）取 Oneiron 预设，其余取共享默认值；旧 v1 全局键按保存值恢复，包含零及等于普通默认的数值。仅玻璃后的壁纸及准入的同帧正文参与磨砂，编辑文字与控件保持锐利。局部 Delete 清当前字段并恢复跟随，局部 Defaults 清该对象覆盖；全局 Defaults 重置全局并保留局部。场景曝光、AA 与动画继续全局控制。GPUI 的 v1 偏好对旧曲线／粒子标量与 Ramp 只保留原始 JSON，不应用；确认保存仍保留这些值和其它未知字段。`UiBrightness` 控制 UI 光源倍率，`GlassBrightness` 控制透射倍率，范围均为 0–4、默认分别为 4 和 1，彼此及曝光独立，玻璃/UI 的 Bloom 后处理保持退出。持久化入口和失败语义见 [GPUI 说明](../gpui/README.md)。

F12 →「渲染」→「曝光」新增 `光源曝光(EV)` 与 `光源衰减`，沿全局／已登记单灯及附件 3001 的逐字段覆盖。前者将原光源功率乘 `2^EV`，+1 翻倍、-1 减半，保场景曝光、背景与正文。后者仅调玻璃收到的有限灯照明，直视灯芯保持；按真实有限形状最近点及实际灯面到接收点的三维距离，取 `d = 距离 / 100 logical px`，正衰减乘 `1 / (1 + a × d²)`，负衰减乘 `1 + |a| × d²`，按距离增强；0 精确保原配方。灯位、轮廓、粗糙度及原光瓣保持。两个新字段未编辑时保持稀疏，显式 0 有效；Delete 清字段，局部 Defaults 清对象，全局 Defaults 保局部覆盖。

F12 →「玻璃」→「反射与模糊」另提供 `反光曝光(EV)` 和 `反光衰减`，范围均 -50–50，默认分别为 4.50 EV 和 3.65。`reflection_exposure` 将该玻璃的环境及有限灯反光总和乘 `2^EV`；`reflection_attenuation` 与光源衰减独立相乘，正值按 `1/(1+a*d²)` 衰减、负值按 `1+|a|*d²` 增强，d 同样以 100 logical px 为单位。有限灯／Cross 按真实源距，环境沿现 Screen 取样点与有限背景平面 Z=0 估距。仅调整反光，透射与直视灯芯保持。全局和 3000–3003 逐字段稀疏覆盖，临时玻璃继承 effective global；零值、Delete、取消拖动及 Defaults 沿原规则。曝光结果沿既有 HDR16 输出域归一，两项显式设为 0 时保留原运算路径。

反光参数复用 176 B `GpuUniforms` 的闲置 lane，基础玻璃沿自身实测逻辑标度、临时玻璃沿同次接纳布局的 viewport 计算距离；resize 退休旧布局标度。288 B UiStyle、64 B 灯、80 B LensInput、bindings、图像及 pass 保持。

灯记录仍为 64 B，沿原 binding 17 在 N 条真实灯之后附 `ceil(N/16)` 个 64 B 衰减块，每块装 16 个 f32；真实灯数、批组包围盒及直视遍历均只取前 N 条。实际 buffer 按 `64 × capacity_blocks` 核算，容量至少覆盖 `N + ceil(N/16)` 并沿原扩容规则增长，保设备 limits 与 checked 算术；附件衰减复用 `look.y`。无新增 binding、纹理或 pass。限定收据见[光源参数接续](../../docs/native/history/gpui-unified-light-topbar-reflow.md#光源曝光与距离衰减)。

## 可复用 UI 本体集合

`Renderer::set_ui_lights` 接收稳定 ID、实测 logical-pixel 几何、线性 RGB 与功率，支持 Disc、空心 Ring、圆端 Segment 与连续轴向淡出的 FadedSegment（侧栏仅尾段 ID 250 使用，无重复发光体）；重复 ID 或无效几何拒绝，容量遵守设备限额。附件 Cross 在自身玻璃反射中排除，直视本体及其他玻璃中的照明保留；仅真实 picker 请求期间启用 HDR 功率，其他阶段保持白色十字，unknown 沿原请求冻结。

## 滚动

画面参数由 GPUI `glass_window/graphics_settings.rs` 绘制，沿用设置页滚动、焦点、对象选择器与 `Disclosure` 折展。

直视灯的前景遮挡由 `shaders/lens_direct_visibility.wgsl` 复用同帧表面描述符、实际灯面 Z 与有限轮廓求值。宿主前景几何登记独立于三源重放准入，共用 256 描述符预算。只在活灯覆盖的最终像素内粗筛较近前景；圆角和独立裁剪与灯体共用同一足迹，按覆盖并集扣除。源的边、圆弧转折及足迹交点参与正权重积分分段，细线／薄环与部分像素保真实共同面积，无遮挡精确旁路。反射、透射、功率和色散沿原参数；无重叠沿原单面阶段，重叠按 mount-plane 区间进入逐层图，限定历史 GPU 证据见[菜单层级记录](../../docs/native/history/gpui-menu-light-layers-local-drafts.md)。

## 渲染资源与范围

[`renderer.rs`](src/renderer.rs) 组织帧与编码顺序。[`renderer/`](src/renderer/) 内，`resources` 创建和核算 GPU 资源，`background` 更新背景与时钟，`layout` 接收材质与实测玻璃布局，`settings` 处理参数，`layered` 规划分层，`transcript` 管理正文重放，`reflections` 准备反射。

CPU 场景 BVH 使用 median 分割，leaf 至多 4 个 primitive，校验最大深度 64；近端优先、同距 right 优先，保 closest-hit 拾取。

每套全分辨率帧图像（背景、HDR、反射、guide）为 40 B/渲染像素，另加 `FrostFrame::byte_size` 计入一条半分辨率起始壁纸 Frost mip 链。校验设备纹理尺寸，并以 checked 算术计算实际占用；原 1 GiB 图像软件拒门已移除。正文重放按需要计入 0／1／2／3 层同规格 Frost，以 `FrostFrame::byte_size × 实际层数` 计费。局部线性裁剪（8 B/px）和两张显示裁剪（各 4 B/px）仍共用三张 atlas，按 `max(三源宽) × 分配行数 × 16 B` 计费。含 Composer 时三源总高向上对齐至 256 行以复用折展中的贴图，补齐部分止于视口高度；其余按实高。每个来源仍按当帧紧排偏移与实际尺寸写入、采样，原 16 MiB 软件拒门已移除。层叠再计 composite RGBA16F 8 B/px、previous-guide RGBA32F 16 B/px 与一层 Frost；Popup 两张 HDR16 退休快照共 16 B/crop-px，宿主resolve cache按实际尺寸，与基本图像、wall／replay Frost、atlas 一起核算实际占用，保设备能力与整数溢出校验。媒体等固定资源、driver、在途资源与 swapchain 另计。原32MiB缓存门及256MiB实例buffer门已退出，实例容量沿真实device texture/storage/buffer limits；256描述符、8字mask、三source/crop、80B LensInput与32B去重参数参与host/shader实际布局。全部103分组删除／保留证据见[实账](../../docs/native/audits/defensive-measures/cleanup-status.md)，旧快照预算收据保持历史范围。默认 GPUI GPU 后端沿原业务依赖；真实 Raytrace 联用测试仅经显式 optional feature `raytrace-test-support` 引入。

独立 Wayland 实验窗口、旧面板绘制及窗口截图入口已移除。像素读回与 PPM 辅助函数仅供离屏测试。

`PION_NATIVE_REDUCED_MOTION`与`PION_NATIVE_FORCED_COLORS`以0/1显式选择，非法值回默认；减少动效冻结，强制色彩采用黑底高对比 UI。设置文字沿 GPUI 字形路径。`cosmic-text` 使用本机字体，GPUI 可指定本机字体文件，另内置 Noto Color Emoji（OFL-1.1），无上传或联网；依赖许可与最终构件沿 G7 审查。

GPU profile 按原视口、动静、pass mask、反射及动态灯开关分组，无 Screen／物理或磨砂档位分组及 `post_frost` 阶段；保原背景、Frost、lens、resolve 阶段。这些区间只覆盖所属 GPU pass，整窗帧率与呈现另测。

## 历史收据与独立运行

用户签收的 soft glass 330 形状、历史构件及窗口收据均限各自快照；v555 艺术反射快照已被用户拒绝。旧反射回退快照已有获准离线构件、定向回归及新窗口收据；先前轴向 Ramp 快照已有获准限定离线构件、定向回归及所属新窗口收据；锐化与分类面板快照已有获准离线构件、定向回归及所属新窗口收据。辉光亮度 Ramp 修正的离线构件、定向回归及新窗收据限其历史快照；混合渲染源码与所属验证收据见集中记录；参考外观继续迭代。旧曲线／粒子背景、流动体积雾、点阵 Bloom 与 Ramp 的实现和证据见[背景记录](../../docs/gpui-ui-background-reset.md)，仅适用于所属快照；当前 GPU、present 与跨平台证据另行记录。构件、失败历史及窗口/退出记录均按所属快照查阅。

实际 GPU、Wayland 窗口、视觉和性能收据按实例及源码快照另记于[接线记录](../../docs/native/gpui-glass-composer.md)与[背景记录](../../docs/gpui-ui-background-reset.md)。旧实时与分区 GPU、粗格/火花抑制和计时数据仅属历史；#3/#21 及旧 GPU 287205 的未知完成状态保原 owner。

独立运行可在 `native/raytrace/` 使用 `cargo run --offline --locked --`；`--render-scale`沿正finite数学域，默认1，原0.25–1产品拒门已退出。统一入口使用 `./dev.sh`；持续离线视觉迭代的授权范围见项目 `AGENTS.md`，本轮自有 surface 指定新路径 PPM 与尺寸截图已获授权；其他截图、新依赖、联网、系统输入、剪贴板、业务及发行另行授权。
