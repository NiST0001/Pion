# GPU 混合渲染开发窗口

`native/raytrace/` 提供 Linux Wayland/Vulkan 背景光栅化、确定性玻璃光学、HDR 处理和 F12 同 surface 面板。统一入口 `scripts/dev-native.mjs` → `native/gpui` 的 `pion-native-dev` 由 GPUI 管理窗口，使用 `Renderer::new_shared/render_into/render_overlay` 在同一设备和 surface 合成背景、玻璃输入框、GPUI 内容与 F12；独立 bin 沿 `window::run_with_preferences` 使用同一渲染器。前者保留 Node 诊断及关闭屏障，业务后端休眠，后者无 Node/Agent/认证/profile 接线。

## 程序生成黎明、本机 SVG 与显式媒体

[「黎明海面（程序生成）」](src/shaders/dawn_procedural.wgsl)是 GPUI 与独立光追窗口默认且唯一内置背景。专用管线在背景 pass 按窗口尺寸、种子和宿主时钟绘制天空、银色斜带、岸线、太阳及海浪，像素薄雾与辉光直接由着色器生成。只有一个 32 B uniform，无输入纹理；输出线性 SDR，直视、Frost 和倒角倒影共用同一背景帧。种子 `dawn_seed` 是 u32，默认 619，外观页显式应用才保存。旧曲线／粒子背景光栅、独立体积雾平流／合成／深度积分及背景 Bloom 已退出。

作者本机彩色 SVG 继续可用；在「设置 → 外观」选「SVG 背景」，填写本机文件的完整绝对路径再应用，沿用 `svg` 偏好。颜色、透明度、大小和运动由独立 SVG 定义。现有背景 pass 居中等比放入完整画布，无裁切、拉伸或自动像素化；同一背景附件与有限后壁供玻璃透射和倒角倒影采样。无 HDR 亮部提升、前景灯或新全尺寸背景附件。

GPUI 侧负责加载及播放：文件至多 1 MiB，栅格输出至多 1600×900。支持 SVG XML 内联 SMIL 的数值透明度、几何属性及平移／缩放／旋转，含显式关键值与时点或起止值、线性／离散插值、时间偏移及有限／无限重复。脚本、外部资源、复杂运动和 CSS 动画运行时不支持，加载或兼容性失败明确报错。宿主时钟在暂停、隐藏、失焦或减少动效时冻结，强制色彩走黑底高对比路径；复用现有 GPUI 后台执行器，同一时间至多有一个栅格任务在途。

旧壁纸值（黎明位图 `dawn-raster`、旧黎明 SVG `dawn`、地平线 `horizon`、`scene` 及传统点阵动效 `cycle`／`wave`／`scan`／`ripple`／`orbit`／`static`）只在内存回落到黎明，沿用有效的已保存种子。启动不写回偏好，旧轮廓路径不自动作为彩色 SVG 读取；旧样式字段、未知字段、用户素材与媒体路径留存。

GPUI 显式 `--background-image` / `--background-video` 可选用本机媒体，或以 `--background-mode media` 使用本地 `backgroundImage` / `backgroundVideo`；仅保存媒体路径不会启用媒体。兼容 CLI `--background-mode dots` 选用壁纸路径，`--background-mode scene` 已退出。独立 raytrace bin 使用同一程序生成黎明和默认种子 619，不读取 GPUI 壁纸或媒体偏好；强制色彩仍走黑底。当前变更仅静态核对，历史收据各归其快照。

## 玻璃光学

GPUI、独立窗口及 probe 共用用户确认性能达标的唯一 Screen 配方。`lens_screen` 复用原 SDF 轮廓／L4 法线、chat hit、source／mount、同帧正文重放和几何归属。折射沿原法线乘有界虚拟厚度作单次 UV／RGB 偏移，磨砂沿原固定 4-tap 正权 mip 采样，零模糊走清晰采样，边缘用 2×2 AA 作面积近似。反射保持背景屏幕近似与有限 UI 灯形状屏幕光瓣，保真实灯面 Z、接收朝向和 clip 距离。用户拒绝的 mirror／compactbell 修整保持撤回。原 direct lamp、resolve、guide、锐利文字、输入／IME、重放预算及 owner 保持。用户性能确认与既有 CPU／GPU／窗口收据各守范围；唯一方案的离线构建、定向回归和小尺寸 GPU 核验已完成，详细范围见记录。见[Screen 玻璃记录](../../docs/native/history/gpui-screen-space-glass.md)。

`RenderOptions` 仅保 `render_scale`、`glass_reflections`、`ui_lights`；无 `screen_glass`、`reflection_quality`、`frost_sampling` 运行分叉和独立物理参考入口。旧实体出射、TIR、GGX／W 积分、Full／Coarse、Post／Kawase 与 lamp cache 退出，历史算法及收据见[透射成本](../../docs/native/history/gpui-glass-transmission-cost-cleanup.md)、[快速磨砂](../../docs/native/history/gpui-fast-frost-sampling.md)、[后模糊](../../docs/native/history/gpui-post-transmission-frost.md)和[顶栏对照](../../docs/native/history/gpui-topbar-line-pi-open-comparison.md)。历史未知 GPU owner、许可与验收范围保持。

所有入口的 F12 均退出旧「磨砂采样」控件。旧 `frost_sampling` JSON 原样兼容留存，无运行作用；显式 0、未知 JSON、稀疏偏好、坏读保源及原保存生命周期保持。

F12 → 玻璃 → 材质提供「色散强度」0–1，缺省 0.50，偏好键 `glass_dispersion`，沿原 RGB 屏幕采样偏移控制色散。全局／局部覆盖、Delete、默认值、取消与确认保存复用现有材质偏好链。

GPUI 的 `PION_NATIVE_UI_LIGHTS`、`PION_NATIVE_GLASS_REFLECTIONS` 缺省均为 `0`，严格接受 `0`／`1`。前者关闭时宿主停采灯表、角灯及灯专属状态帧，renderer 持空灯表和零附件发光；后者关闭 Screen 的屏幕反射近似。F12 → 渲染 → 效果在全局目标提供「动态灯光」和「玻璃反射」，沿原布尔控件即时切换并确认保存；偏好键 `ui_lights`、`glass_reflections` 只接受全局 `0`／`1`。已存显式值优先，缺键才取环境初值；未编辑开关保持稀疏，全局 Defaults 回本次启动初值并清显式键，局部 Defaults 保全局值。环境变量自身不写偏好，开关独立于强制色彩。切换沿唯一 Screen 配方，保原 resolve、设备、队列和帧图像，所属绑定随切换退休；重开灯等待新预绘快照。材质 RGB、不透明度、反射强度、粗糙度、模糊、色散及原局部／全局继承保持；`RenderOptions` 自身、独立窗口和 probe 的灯与反光初值保持开启。

无背景 Bloom、玻璃/UI 全屏 Bloom、跨帧玻璃历史或预热；历史像素读回各归所属快照。

Oneiron 的四枚橙色 Composer 角灯保留原切边端点 XY、宽度和功率。沿 Z 从 3000 实际正面朝原灯面移动两面间距的一半，位移最多 120 logical px。输入框自身正面、切边及外露的下层玻璃共用这四枚有限光源，直视时显示同一灯体；会话卡灯沿用原灯面。

Oneiron 的悬浮 Composer 覆在滚动消息之上，保留原滚动视口和末端留白，另按实测遮盖高度留滚动净空。`render_into_with_local_replays(lower, topbar, paint)` 接收两个可选物理矩形；Lower 的 owner 为 0（Composer 3000）或最前获准 Popup 的 guide ID，Topbar 固定为 3003。宿主先准入 Lower，再以 `admits_topbar_transcript_source(rect, lower)` 核双区几何及预算；Topbar 拒绝时保留已准入的 Lower，Topbar 也可单独准入。旧 `render_into_with_transcript`／`render_into_with_glass_replay` 仍走 Lower。一次回调借用既有 HDR 附件，按物理 scissor 在当帧线性壁纸上重放正文；三张局部裁剪 atlas 的 Topbar 行偏移是 Lower 高度（仅 Topbar 时为 0）。正文按可见归属进入透射 T 和 F12 涂层，一次 lens、一次 resolve。GPUI 按 HDR/guide 与覆盖率移除重复锐利墨迹，前景控件、反射和直视灯保持原路径。无全窗拷贝、CPU 读回或跨帧正文输入。

两区使用各自的 Frost：同一 seed 和逐级 reduce 的 Z 维派发每个已准入且需要磨砂的层。各层只读取本区裁剪及其外的干净壁纸，所有 mip、边界 tap 和过渡两侧均固定在该层。单区磨砂用层 0；双区 Lower 用 0、Topbar 用 1。基础壁纸链仍为一层；Screen 在这些同源 mip 上用原固定四采样轻量核，零模糊精确旁路。Oneiron 3000 和 3003 无显式模糊值时均为 0.40；局部／全局显式值（含 0）优先，3003 的其他材质字段及非 Oneiron 默认保持。Rust 公共签名与 GPUI 去重 32 B 参数 ABI 保持；Raytrace `LensInput` 保留 16 B base + 32 B 裁剪坐标，`glass_optics.w` 写 Lower/Topbar 位 1/2。Frost seed/reduce 的绑定 3 为 storage array view，reduce 5、lens 7/10 为 sampled array view，局部 atlas 仍用 2D view。布局与验证范围见 [GPUI 接线记录](../../docs/native/gpui-glass-composer.md#当前契约状态与编辑行共用-composer-玻璃)。

模型卡片与思考滑条位于 Composer 内，沿 3000 原重放源。前景菜单、斜杠面板和二级对话框复用上述局部源。每帧至多一个前景重放目标，优先于 Composer；最前玻璃的稳定 ID 与像素覆盖控制源采样及重复锐利墨迹去除，较低玻璃保持原光学栈。浮层自身文字后绘，退场恢复 Composer，沿原裁剪和总图像预算，无新增 pass。光学绑定按已准入的前景源、owner 与裁剪失效。限定 GPU／窗口结果及初始化超时见[交互补齐记录](../../docs/native/history/gpui-workspace-interaction-glass-polish.md)。

确定性缓存架构保持：背景、Frost 金字塔、光学 HDR/R/guide 分别按各自失效门复用；复用相同布局描述符，纯显示调整与状态前景沿原缓存路径。光学输入（含实测玻璃与灯）变化时一次全帧 dispatch，命中时零次。脏帧直接 resolve 一次到本帧目标；GPUI 静态壁纸仅在输入已接纳且未变、目标支持复制且预算充足时建立或复用同设备已 resolve 的精确底图。附加图像限 32 MiB，并计入 1 GiB 总帧图像门。无分区调度、灯缓存或光学历史。

几何变化时，光学通道只向实际场景下标补写位置或内容有变的基础玻璃记录，每帧至多四条（192 B）。玻璃几何变化不单独使壁纸背景失效。直视灯多于八项时，resolve 按原顺序分成至多四组；依据最终像素足迹跳过整组未覆盖该像素的灯。组内覆盖和独立附件十字沿用原直视计算，玻璃反射统一采用 Screen 有限灯形状屏幕光瓣。

`glass_surface::GlassSurface` 将控件逻辑矩形与圆角映射到当前相机。输入框 3000、附件按钮 3001、侧栏 3002 与顶栏 3003 共用材质模型，可逐字段覆盖。Oneiron 登记实测 Composer 3000 与常驻顶栏 3003，首页、对话及设置共用顶栏表面；以下基础板件接合适用于仍登记各板件的路径。附件沿 Z 分离；侧栏与顶栏实测贴合且侧栏覆盖接缝高度时，侧栏保持原深度，顶栏在实测接缝平切，前面下座至侧栏倒角唇口之后，仅留数值 ε；侧栏唇口 Z 为中心深度 + 半厚 − 有效倒角。接缝保持单层归属，间隙、重叠或禁用恢复独立几何。GPUI 的工作区分隔玻璃（竖向 16 / 横向 14 logical px）与聊天气泡等从实测布局注册到现有裁剪临时光学表面列表。Oneiron 的可见普通会话卡（含未选中项）登记为长条八边形玻璃，四个 45° 切角各取 `min(9, 0.20 × 宽, 0.20 × 高)` logical px，完整卡面与裁剪独立。大面积橙色覆层和树层级导线退出。选中态的四枚短橙色有限线段沿四条切边放置；悬停复用相同轮廓、功率较低。光源受可见范围裁剪，参与 Screen 屏幕光瓣照明及原直视合成。会话右键菜单仍使用更靠前的独立玻璃槽。历史导航为逐枚实测、独立裁剪的短条玻璃，整轨玻璃底板退出。以下圆形挂载能力保留为 renderer API 与历史夹具，当前侧栏未采用：圆玻璃可独占一个挂载槽，放在侧栏 3002 前方。该小圆玻璃按半径收限实体倒角（至多半径的 1/24）与厚度（至多半径的一半），保留原背面座位和 36 logical px 圆形轮廓。暂存描述符复用圆形可推导的角半径槽来存倒角上限；透射、曲面受光、倒影与遮挡均读取同一轮廓。屏幕来源及有限灯裁剪沿用 Screen 规则。每帧合计至多 64 个可见描述符在同一 dispatch 内用临时 workgroup 包围盒掩码保守剔除，逐像素保绘制顺序，无 Y 带索引。重叠边缘沿用最多两道覆盖分界的像素积分规则。前景矩形与挂载圆玻璃在裁剪后沿描述符后缀连续打包；同一帧 uniform 公布分界，供光学候选掩码及前景专属遮挡查询直接跳过普通表面。顺序、取样、预算和遮挡范围保持。描述符分别保存完整表面与可见区域 clip；裁剪截断面积贡献，裁边不生成新的玻璃边缘。分隔条复用已支持的光学通道，无纯色填充或新增 pass；强制色彩下由 GPUI 提供静态高对比分隔条。共享入口沿用 GPUI 设备和错误状态，capture 仅独立入口支持。

内容叠层复用同一临时表：Base 沿普通面，Raised 为前方有限薄板；最近 Raised 可接续一块实际命中、独立且无遮挡的普通 Base，各层沿 Screen 屏幕偏移和各自 Frost 求值。`set_oneiron_layout_glass_scoped` 另收真实 transcript 的 Raised，位于同一前景后缀并保 popup 在末尾。该类面沿实际有效 Composer 3000 的有限轮廓扣除覆盖，保两侧和切角外露；光学归属、反射、有限光段及直视灯共用裁剪和正权像素积分。模型／思考 Raised 沿原 Composer 重放源；常驻顶栏与源裁剪获分离证明时可准入，编码前再核实际裁剪。资源门、屏幕反射、色散偏好、一次 lens／resolve 保持；限定 GPU 和未验范围见[叠层内容玻璃记录](../../docs/native/history/gpui-layered-content-glass.md)。

`set_image_background` 上传显式选取的静态图像，resize 复用源纹理；`update_media_background` 固定 source、拒旧 sequence，同尺寸视频帧原位上传。媒体先经 sRGB 解码；直视取居中 cover 原图，壁纸和媒体连同亮部完整留在有限后方 Z=0 平面供透射与命中的倒角反射采样。前向与平面外无媒体，普通媒体无环绕采样。曝光默认 EV 0；黎明、彩色 SVG 与媒体沿 SDR 显示路径在曝光后截取显示范围，按实际 attachment 仅编码一次 sRGB。下次启动撤去显式媒体选择即可恢复壁纸偏好，缺省为黎明；无原图修改、上传或捆绑。

`set_ui_materials(UiMaterialSnapshot)` 接收额外玻璃与局部十字本体，布局映射见 `ui_material.rs`，有限灯形状见 `shaders/light_support.wgsl`。48 B UI uniform 含玻璃索引和图标姿态，直视与表面照明共用本体；primitive/node buffer 预留 1/2 槽。按钮 `ELLIPSE_GLASS` 使用 XY 仿射、逆转置法线与同源 CPU 投影；宿主动效复用 `ui::animation`，无新 timer/线程/依赖。

## 面板与场景

F12 开合面板，外观实时预览，确认设置可沿显式路径持久化；面板叠加在 tone map 后，隔离 HDR 光学。面板支持滚轮、Tab、方向键、Home/End 和 Enter/Space。拖动松开确认，右键或 Esc 回滚；焦点、几何或 seat 变化取消活动捕获。玻璃几何继续使用 BVH 拾取。

| 参数 | 范围 | 默认 |
| --- | --- | --- |
| 反射强度 | 0–4 | 0.4 |
| 表面粗糙度 | 0–0.35 | 0.1 |
| 色散强度 | 0–1 | 0.50 |
| 反射边宽 | 0.004–0.070 | 0.005 |
| 玻璃颜色 RGB | 各 0–255 sRGB | 255/255/255 |
| 玻璃不透明度 | 0–1 | 0 |
| `毛玻璃模糊` | 0–1 | 常规 0；Oneiron 输入框 0.40 |
| UI 光源亮度倍率、玻璃透射亮度倍率 | 各 0–4 | 各 1 |
| 锐化 | 0–10 | 2 |
| 曝光 EV | -6–6 | 0 |
| 运动速度 | 0–3 | 1 |
| 显示 AA 强度、阈值、半径 | 0–1、0.01–0.25、0.5–2 | 0.75、0.0625、1 |

默认玻璃开启，暂停关闭。边宽改变真实前/侧曲面并同步当前/rest、拾取与 SDF/法线，独立板全厚 0.15，输入框及贴边板名义前面 Z=0.295，附件前面 Z=0.475，有限 UI 灯发光平面 Z=0.495；接合深度以实际边宽为准。贴边侧栏/顶栏的 XY 圆角为零，光学 bevel 独立于 XY 圆角，按三轴半尺寸夹取。

resolve 在 tone map、AA 和最终锐化后按不透明度平方与 screen guide 软掩码混合受限 tint（线性 RGB × 0.08），并保护 tone 后的反射。tint 独立于曝光扩白。玻璃专用滤镜完成后，仅直视 UI 灯按最终目标像素覆盖率合成于前景，灯与场景共用曝光和一次输出转换，再绘文字与 F12。HDR 的 alpha 记录显示滤镜归属：倒角足迹受保护，外部与各玻璃平面分开。缩放保留常规双线性重建；AA 和锐化的额外邻域仅采用同属采样，避免让边外壁纸出现反光。resolve 先对 tone 后中心和四邻域采样，再执行至多两次切向采样的 AA；最终从 AA 中心输出，以原始中心减原四邻域均值的高频差计算有界亮度增益，避免 AA 中心恰等于邻域均值时再次抵消锐化，正 RGB 使用相同缩放守色相，暗侧最多减少中心亮度的 20%，亮侧受 RGB headroom 与半局部亮度范围预算限制。饱和通道、AA 后完全黑色和无高频内容保持各自边界。锐化量 0 精确旁路；噪声、饱和、缩放及高不透明度遮蔽细节待验。

AA 默认开启，保局部边缘方向显示 AA；关闭时旁路显示 AA。右侧面板最宽 380，保「场景／玻璃／渲染」三类及可折叠分组，默认「渲染」。「场景」保暂停、运动速度和默认值操作；曲线／粒子分类、六个旧标量与六条 Ramp 已退出，不再影响渲染。分类滚动与分组展开保实例内存。参数组使用共享双向折展，渐变高度控制后续行位置与本组裁剪；隐藏前取消捕获并退休对应输入。绘制、命中、Tab 和焦点使用同一布局，Enter/Space 切分类或分组，仅可见项参与 Tab。关闭 F12 保状态；宽小于 260 或高小于 180 时只提示放大并暂停隐藏参数交互，复原窗口可继续操作。

玻璃/UI 的 Bloom/halo、旧辉光 Ramp 与 LUT 保持退出；有限 UI 灯芯及其玻璃反射保留。显式媒体路径的顶栏 ID 9000 是单盏填充圆角梯形灯：名义上底/下底×高 48/80×5.5 logical px、相切圆角半径 0.8 logical px、独立基准功率 1.87。下底齐实测顶栏下沿，沿实测槽滑动，窄槽与短栏按可用空间收限。

贴齐顶栏下沿时，以实测下倒角唇口与玻璃座面（含接合下座）调整单一灯面的 Z 向间距：支架贴近倒角，抬升以留足座面净空，止于公共灯面；XY 轮廓与源功率保持。玻璃反射沿 Screen 背景近似和有限灯形状屏幕光瓣求值，保持实际灯面 Z、接收朝向及 clip 距离。直视复用轮廓，在玻璃滤镜后按最终正方形物理像素积分覆盖率，并按实际灯面 Z 核前景遮挡；SDR 先对有灯和无灯端点分别限幅，再按覆盖率在线性显示空间混合，最后统一输出转换。

状态金波沿实测阶段滑动，蓝波依局部指针独立定位；两波均在固定导线上方，各自基准功率为原基线的 2 倍。有限胶囊段按轨道裁剪，段内功率平滑插值，相邻端点同功率。活动边与导线围成一张预裁剪的有限微发光薄膜，分段积分覆盖，重叠面积只计一次；薄膜和胶囊段均沿 Screen 有限形状屏幕光瓣参与反射，直视沿原覆盖合成；玻璃 SDF 法线与 2×2 边缘面积近似保持。平面透射与直视保持原路径。状态条与详情共用一张透明玻璃面，圆端按 Composer 基准和实测尺寸收限；页头随玻璃升降，详情视口固定，布局见 [GPUI 说明](../gpui/README.md)。背景图片内烘焙光晕随原文件保留。

## 实例外观与表面反射

纯 appearance 模型 `UiOverrides` 保存稀疏覆盖，按全局值解析，不保存 resolved 值。F12 按名称选择全局或已登记的稳定实例，包括基础玻璃 3000–3003 和原有有限光源；聊天的可见描述符独立于该选择器。玻璃 RGB、不透明度、边宽、反射强度、反射粗糙度、模糊、启用和透射亮度均可逐字段覆盖；附件另有本体亮度，已登记普通光源可覆盖亮度及 RGB 倍率。旧灯 ID 300–303 和 9001 保留在未知 JSON 中。F12 →「玻璃」中，目标选「输入框」或「全局」，在「反射与模糊」调 `毛玻璃模糊`。Oneiron 3000 的各 RGB 通道、不透明度、反射强度、粗糙度、透射亮度和模糊均优先取显式局部值，再取显式全局值。两者均缺省时保留原输入框预设（含模糊 0.40）；旧 v1 全局键按保存值恢复，包含零及等于普通默认的数值。仅玻璃后的壁纸及准入的同帧正文参与磨砂，编辑文字与控件保持锐利。局部 Delete 清当前字段并恢复跟随，局部 Defaults 清该对象覆盖；全局 Defaults 重置全局并保留局部。曝光、AA 与动画继续全局控制。GPUI 的 v1 偏好对旧曲线／粒子标量与 Ramp 只保留原始 JSON，不应用；确认保存仍保留这些值和其它未知字段。`UiBrightness` 控制 UI 光源倍率，`GlassBrightness` 控制透射倍率，均为 0–4、默认 1，彼此及曝光独立，玻璃/UI 的 Bloom 后处理保持退出。持久化入口和失败语义见 [GPUI 说明](../gpui/README.md)。

## 可复用 UI 本体集合

`Renderer::set_ui_lights` 接收稳定 ID、实测 logical-pixel 几何、线性 RGB 与功率，支持 Disc、空心 Ring、圆端 Segment 与连续轴向淡出的 FadedSegment（侧栏仅尾段 ID 250 使用，无重复发光体）；重复 ID 或无效几何拒绝，容量遵守设备限额。附件 Cross 在自身玻璃反射中排除，直视本体及其他玻璃中的照明保留；仅真实 picker 请求期间启用 HDR 功率，其他阶段保持白色十字，unknown 沿原请求冻结。

## 滚动

F12 三个分类分别持纯 `pion_ui::scroll::SmoothScroll`，显示位置共用于绘制和命中。离散轮滚按宿主帧时钟临界阻尼，precise pixel/finger、减少动效与 forced-colors 即时；键盘 reveal、分类/折叠、几何/范围变化、按下/捕获、关闭/失焦取消旧惯性。GPUI 与独立 Wayland 入口各沿现有帧回调，无新 timer/thread；GPUI 通用 ScrollHandle 适配归 `native/gpui/src/controls/scroll.rs`，Textarea caret/IME 保原 owner。

直视灯的前景遮挡由 `shaders/lens_direct_visibility.wgsl` 复用同帧表面描述符、实际灯面 Z 与有限轮廓求值。宿主前景几何登记独立于单一重放源准入，仍共用 64 描述符预算。只在活灯覆盖的最终像素内粗筛较近前景；圆角和独立裁剪与灯体共用同一足迹，按覆盖并集扣除。源的边、圆弧转折及足迹交点参与正权重积分分段，细线／薄环与部分像素保真实共同面积，无遮挡精确旁路。反射、透射、功率、色散和 pass 数量保持；限定 GPU 证据见[菜单层级记录](../../docs/native/history/gpui-menu-light-layers-local-drafts.md)。

## 渲染资源与范围

CPU 场景 BVH 使用 median 分割，leaf 至多 4 个 primitive，校验最大深度 64；近端优先、同距 right 优先，保 closest-hit 拾取。面板 GPU 合并同物理 scissor、顶点连续的相邻批次，保混合顺序、裁剪和 atlas。

每套全分辨率帧图像（背景、HDR、反射、guide）为 40 B/渲染像素，另加 `FrostFrame::byte_size` 计入一条半分辨率起始壁纸 Frost mip 链。先校验设备纹理尺寸，再以 checked 算术守 1 GiB 图像准入门；超限报错，不自动降尺度。正文重放按需要计入 0／1／2 层同规格 Frost：以 `FrostFrame::byte_size × 层数` 计费（3840×2160 每层 22,112,160 B，双区两层 44,224,320 B）。局部线性裁剪（8 B/px）和两张显示裁剪（各 4 B/px）仍共用三张 atlas，按 `max(两区宽) × (两区高之和) × 16 B` 计费，合计至多 16 MiB。裁剪与 Frost 层均计入原 1 GiB 门。媒体等固定资源、driver、在途资源与 swapchain 另计。

`PION_NATIVE_BACKGROUND_REFERENCE=1` 启用固定尺寸、暂停、隐藏玻璃的比较 fixture，常规默认行为保持。显式 `PION_NATIVE_CAPTURE_PPM` 指定绝对新 `.ppm` 路径，`PION_NATIVE_CAPTURE_SIZE=WIDTHxHEIGHT` 可指定预期 buffer 尺寸；仅复制所属 surface 的真实渲染结果，等待实际 GPU 收口，未知时保留资源。此路径独立于剪贴板、系统输入及全屏捕获。截图仅在实际 buffer 尺寸匹配时完成，高 DPI 下的精确尺寸准入与不匹配收口继续待验。

`PION_NATIVE_REDUCED_MOTION` 与 `PION_NATIVE_FORCED_COLORS` 严格接受 0/1；减少动效冻结，强制色彩采用黑底高对比 UI。F12 独立字形 atlas 保原填充并加约 1 logical px 黑描边，强制色面板保黑底高对比配色。`cosmic-text` 使用系统字体，无字体捆绑、上传或联网；依赖许可与最终构件沿 G7 审查。

GPU profile 按原视口、动静、pass mask、反射及动态灯开关分组，无 Screen／物理或磨砂档位分组及 `post_frost` 阶段；保原背景、Frost、lens、resolve 阶段。这些区间只覆盖所属 GPU pass，整窗帧率与呈现另测。

## 历史收据与独立运行

用户签收的 soft glass 330 形状、历史构件及窗口收据均限各自快照；v555 艺术反射快照已被用户拒绝。旧反射回退快照已有获准离线构件、定向回归及新窗口收据；先前轴向 Ramp 快照已有获准限定离线构件、定向回归及所属新窗口收据；锐化与分类面板快照已有获准离线构件、定向回归及所属新窗口收据。辉光亮度 Ramp 修正的离线构件、定向回归及新窗收据限其历史快照；混合渲染源码与所属验证收据见集中记录；参考外观继续迭代。旧曲线／粒子背景、流动体积雾、点阵 Bloom 与 Ramp 的实现和证据见[背景记录](../../docs/gpui-ui-background-reset.md)，仅适用于所属快照；当前 GPU、present 与跨平台证据另行记录。构件、失败历史及窗口/退出记录均按所属快照查阅。

实际 GPU、Wayland 窗口、视觉和性能收据按实例及源码快照另记于[接线记录](../../docs/native/gpui-glass-composer.md)与[背景记录](../../docs/gpui-ui-background-reset.md)。旧实时与分区 GPU、粗格/火花抑制和计时数据仅属历史；#3/#21 及旧 GPU 287205 的未知完成状态保原 owner。

独立运行可在 `native/raytrace/` 使用 `cargo run --offline --locked --`；`--render-scale` 接受 0.25–1，默认 1。统一入口使用 `./dev.sh`；持续离线视觉迭代的授权范围见项目 `AGENTS.md`，本轮自有 surface 指定新路径 PPM 与尺寸截图已获授权；其他截图、新依赖、联网、系统输入、剪贴板、业务及发行另行授权。
