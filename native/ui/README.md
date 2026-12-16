# Oneiron UI：纯场景数据

`native/ui/` 提供纯 Rust 颜色、材质、`ValueRange`、`ScalarRamp` 与 `effects` 场景计算：`BackgroundScene` 组合曲线、粒子、雾和光源；`TidalPreset` 提供光潮配方，`RibbonSurface` 由左右 Bezier 导线生成 ruled surface 与 isoline，Track 与共享 Arc 保留几何和粒子轨道；曲线 opacity profile 独立于能量。`native/raytrace/` 消费这些数据，窗口、时钟、设备和绘制归宿主。库无 IO、timer 或 GPU。

旧 GPUI 背景 renderer、Slider 和 F12/gizmo 已退出。历史性能与验收收据保留于[背景记录](../../docs/gpui-ui-background-reset.md)，各自限定原快照。Ramp 收据限所属历史快照，本轮导向面与透明度已获纯库定向回归，宿主体积背景已有离线构件及所属 surface 截图收据，参考外观继续待验；最终目标依赖、许可和构件沿 G7 审查。

主要接口：`color` 提供 sRGB/线性 RGB 与饱和度，`material` 提供纯材质计算，`ValueRange` 提供有限值约束；`ScalarRamp` 提供 2–8 个稳定 ID 节点、固定位置 0/1 且值可调的端点，以及内部节点增删和位置调整，支持 Linear、Smooth、Constant 插值，`from_parts` 验证持久化节点、稳定 ID、next_id 与插值；光追宿主复用场景原六条曲线及其稳定 ID；源扩散曲线已退休；`effects` 组合曲线、粒子、雾、光源及亮度数学；`effects::motion::bump` 提供在指定半径平滑衰减至零的权重，供曲线和状态栏波形共用；额外辉光 API 已退出，场景自发光源与受光雾保留。曲线使用共享 `Arc<CurveTrack>`，显式活动秒数驱动采样，`BezierSpline` 保留主形编辑数据。

`animation::Disclosure` 让各处折展共用同一显示进度，满程展开 135ms、收起 85ms，中途反向按剩余行程缩时。`animation::SelectionFade` 供顶栏、状态栏和设置开关共用，选中时 160ms 渐亮，取消时 220ms 渐暗，反向从上帧显示亮度接续。`animation` 另提供宿主时钟驱动的 `ScalarTransition` 与 `ButtonMotion`：悬浮轻放大/90° 旋转、平滑重定向和真实选择始末生成 `ButtonFrame`，附件按压与快击压扁已退出；选择期十字转至180°并保持，真实结束后归0，hover 不干扰选择姿态；`active` 指示宿主是否需要继续采样。时间以秒为单位，倒退或非有限时间沿上次值；减少动效与强制色彩通过采样参数显式传入。模块只计算数值，选择器与帧调度由宿主持有。

`scroll::SmoothScroll` 提供 f64 临界阻尼位置/目标/速度，离散滚轮累积目标，反向从当前显示位置退休旧惯性；精确 pixel/touch 直接跟随，一般范围变化、外部定位与取消退休目标，减少动效可立即落点。聊天历史在同一视口沿实测行调整内容原点时用 `rebase` 同步平移位置和目标，保留剩余行程与速度。`advance` 由宿主帧时钟调用，库无平台事件或自行调度；GPUI 侧栏会话/设置、溢出编辑器和 F12/Ramp 由所属宿主持有，精确输入、减少动效、forced-colors 及编辑器 IME 门由宿主处理。

`sidebar::SidebarMotion` 为 Bot、会话、设置三种模式提供四方向序列姿态：先降亮、逐项反向蓄力、飞出，再从对向飞入；在途方向捕获，最新目标排队，stagger 总时长有界，减少动效直接落定。仅返回 offset/opacity/emission/scale/interactive；项目与会话身份、选择状态、布局及本体注册由宿主持有。

`replay_atlas::ReplayAtlas` 提供物理像素 Lower／Topbar 两带的纯布局、行偏移及局部字节预算，供 GPUI 后端和 Raytrace 共用；运算检查尺寸溢出，按最大带宽计入空白列，维持 16 B/px、16 MiB 上限。光学归属、Frost 与整帧图像准入由各宿主继续持有。

纯组合示例见 [`examples/scene.rs`](examples/scene.rs)，材质示例见 [`examples/materials.rs`](examples/materials.rs)。库只产生数据，系统字体、参数面板和 GPU 所有权均归光追宿主。

源码采用 [MIT](LICENSE)，独立分发须保留版权与许可声明。
