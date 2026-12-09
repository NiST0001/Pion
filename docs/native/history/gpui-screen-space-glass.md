# 唯一 Screen 轻量屏幕玻璃

## 当前选择

用户确认回撤后的原 Screen 性能达标，作为唯一方案。GPUI 开发入口（含诊断、只读及交互窗口）、独立窗口与 probe 共用 Screen；`RenderOptions` 仅保 `render_scale`、`glass_reflections`、`ui_lights`，`screen_glass`、`reflection_quality`、`frost_sampling` 运行分叉及独立物理参考入口退出。

沿用原 GPUI 控件、编辑 Entity、草稿、IME、宿主帧时钟及关闭 owner。此变更只接图形路径，无业务请求、认证或资料迁移。

## 算法与复用

- `lens_screen.wgsl` 直接在 GPU 求 SDF 轮廓／法线和屏幕偏移，省去浏览器位移图图片及 SVG 滤镜中转。原圆角、切角、仿射缩放、接合及 scope 共用 `lens_geometry.wgsl`／`chat_geometry.wgsl`。
- 原 `chat_hit.wgsl` 共用临时玻璃的 tile 候选、反向绘制顺序、clip 与 Composer／Topbar 排除。每像素最多单次中心路径；边缘采用 2×2 子样本作面积近似，细于子样本间隔的轮廓可能变化。
- 折射以原 SDF／L4 法线乘有界虚拟厚度作单次 UV／RGB 偏移，色散沿原强度控制 RGB 采样。实体出口求根、TIR 和多次内部反射退出。
- 磨砂使用原 wall／Lower／Topbar 正权 mip 链，固定四个正权纹理采样调用并选分数 LOD；硬件双线性／跨 mip 读取另计。零模糊走共享清晰采样；清晰中性平面保源颜色，亮度与涂层沿原参数，旧实体吸收和界面透射损失退出。
- `lens_background.wgsl` 共用同帧来源和裁剪 atlas。每个覆盖子样本按真实前景 owner 选择 Wall／Lower／Topbar；Raised 在 Composer 内沿 Lower，真实 popup 沿所属前景 ticket，裁剪外回到壁纸。保原 guide／HDR／reflection alpha、Composer 混合覆盖和源退休；Topbar 与 foreground 的去重覆盖统一沿原 `0.5 * weight` 编码，由原消费者解码。
- R 使用背景屏幕近似与有限 UI 灯形状屏幕光瓣，粗糙度控制光瓣扩散。共用 `lens_mount.wgsl` 的真实灯面 Z、接收朝向和 clip 距离，附件保自身反射排除；保 3003 下沿直边省去倒影窄线。旧多段折返、GGX 有限面积积分及跨路径遮挡积分退出，统一沿上述屏幕近似。
- 直视灯仍沿原最终像素覆盖／前景遮挡路径，在玻璃滤镜后绘制；曝光、输出编码、AA、锐化、涂层、锐利文字和 F12 保原顺序。

## 配方、偏好及资源

`build.rs` 仅拼接 Screen 的共享几何／灯面／来源和轻量入口，生成 `lens_screen.wgsl`；旧物理变体退出。Screen 的计算绑定保持原 0–10／14／15／17／18，无 Post binding 11 或 lamp-cache binding 19。

Screen 使用既有 Frost 链，省去 Post raw T、Kawase 后处理及物理灯缓存，退休旧物理 damage 范围计算；光学失效时完整 dispatch，命中沿原缓存。单帧基本图像、wall Frost、所需的每条 replay Frost 及局部 atlas 继续守 checked 1 GiB／局部预算，原设备、队列与真实 GPU 收尾保持。

- 无 Screen 持久化偏好键或入口选路。
- 旧 `frost_sampling` JSON 原样兼容留存，无运行作用和 F12 控件；已存 4 无 Post 图像分配。显式 0、未知值、稀疏保存、坏读保源及原保存生命周期保持。
- 颜色、不透明度、磨砂、色散、反射强度／粗糙度及逐项继承沿原存储。GPUI 的动态灯光／玻璃反射缺键初值保持 0，环境严格接受 0／1，已存显式 0／1 优先；独立窗口和 probe 保原灯光／反射启动初值。全局 Defaults 清显式值并回启动初值，局部 Defaults 保全局开关；反射切换沿唯一 Screen 配方，保原设备、队列与帧图像，所属绑定随切换退休，重开灯采用新预绘快照。最后明确目标、真实 pending 和关窗实际任务屏障沿原 owner 接线。
- GPU profile 保原视口、动静、pass mask、反射与动态灯开关分组，无 Screen／物理或磨砂档位分组及 `post_frost` 阶段。光学、Frost 和前景总成本分别观察。

## 本轮唯一方案源码清理

本轮移除旧实体出射、TIR、Full／Coarse、GGX／W 积分、快速磨砂分档、Post raw／Kawase、lamp cache 及对应入口、配方与资源分叉。原 SDF／L4 法线、虚拟厚度 UV／RGB 偏移、四采样 mip Frost、背景近似和有限灯形屏幕光瓣保持原值；用户拒绝的 mirror／compactbell 修整保持撤回。

wall 与 Lower／Topbar Frost、guide、去重、resolve、直视灯、锐利前景、输入／IME、1 GiB 图像门、局部预算和真实资源 owner 保持。旧算法与快照收据集中于[透射成本](gpui-glass-transmission-cost-cleanup.md)、[快速磨砂](gpui-fast-frost-sampling.md)、[后模糊](gpui-post-transmission-frost.md)及[接线记录](../gpui-glass-composer.md)，未知 GPU 完成 owner 与许可风险仍归原范围。

用户的性能确认单独记账，后文历史收据仍只对应各自源码快照。本轮清理的限定收据如下：

- 当前已验收的 `lens_screen.wgsl` 逐字节保持，SHA-256 为 `e8a69da46e9df4d36a34303053127b097e97a416e8756120d62ba69943b1cebc`；仅保此源图，移除旧物理、Post、灯缓存与对应悬空测试。共享 `lens_area.wgsl` 从867行收至381行，保有限直视灯像素覆盖及渐变，旧GGX积分退出。
- 原描述符掩码仅需两个workgroup原子（8 B），设备准入从旧物理暂存要求收至实际8 B，另保三storage buffer、四uniform及原尺寸／预算门；有类型布局和7／8边界回归。帧图像继续按40 B/px加壁纸Frost，重放按Lower／Topbar层数和局部atlas计入1 GiB。
- 旧 `frost_sampling`、`reflection_quality`、`screen_glass` 仅作opaque JSON留存，含显式0、旧4及任意扩展值；旧transport确认保存清理语义保持。25项临时Store测试、8项入口参数测试、2项反射owner测试及31项隔离Node启动器／源码回归通过，真实资料与配置未触。
- Raytrace默认纯回归、Naga ABI／source／去重／预算检查及唯一源图清单回归通过；已退休算法专属断言随实现退出，现行source、有限灯、几何及owner测试保留。GPUI与Raytrace离线all-targets检查和开发构建通过，零告警。
- 5项小尺寸硬件Vulkan专项通过：原3项Screen媒体／Frost／RGB／反射暖回切／Lower与Topbar源退休，另含前景菜单遮灯和临时玻璃跨旧分带边界。全部沿原fixture finish收尾；Vulkan1.2／1.3的Screen反射开关、resolve及Frost SPIR-V校验通过。
- 日志 `/tmp/pion-sole-screen-{unit,inventory,preferences,arguments,reflection-owner,node,gpu,spirv,raytrace-check,check,build}.log`。开发binary SHA-256为 `021c2454b17b6e8f5e872a47fe88fff9ce42802737addea8f5cf59977e804089`；字符串核对未见旧体出射、GGX、Post配方或灯缓存入口。历史文档和离线构建缓存保原范围。
- 本轮未重开窗口、操作业务进程、认证／调用真实业务提供商、写原资料或提交推送。运行中的窗口保持原实例，重启采用新构建。当前窗口／真实业务／平台矩阵与新性能测量继续独立记账，无新增FPS增幅结论。

## 历史核验范围

以下为唯一方案清理前、Screen 与物理路径并存快照的限定收据；其入口、档位与验证结果保持原记录：

- 定向 CPU／Naga 回归覆盖独立源图、原 ABI、四次固定采样、零模糊、source／guide、稀疏偏好、Screen key、默认启动及 F12 条件行。原 26 项 shader 回归保留原收据；原物理源通过共享函数搬移后的 Naga 检查。
- 原离线 Vulkan 布局夹具新增 Screen 的反射开／关，连同保留物理配方通过 Vulkan 1.2／1.3 SPIR-V 校验。
- 三项小尺寸硬件 Vulkan 专项通过：97×65 媒体、零模糊平面与磨砂恢复；后台反射准备／采用／暖回切和 RGB 色散；Lower／Topbar 实际同帧重放、owner／去重覆盖与源退休。各实例均沿原 finish 收尾。透明媒体检查限已定义的平面精确读取和 Frost；混合 alpha 的分数清晰采样保原 straight RGBA 插值后预乘语义。
- GPUI `cargo check --offline --locked --all-targets`、开发 binary 构建及定向默认参数测试通过，零告警；静态 diff 通过。

### 已拒绝的边缘与零粗糙度修整

用户明确拒绝本次边缘／零粗糙度修整，实现回撤至上述原屏幕近似。修整的 GPU 等核验仅归拒绝快照，日志 `/tmp/pion-screen-polish-{cpu,shaders,spirv,gpu,check,build}.log` 保留；回撤后重新通过原26项shader回归、原3项小硬件Vulkan专项及GPUI离线开发构建，零告警；日志 `/tmp/pion-screen-rollback-{shaders,gpu,build}.log`。原shader契约测试与改前会话快照逐字节相同，折射／反射函数从改前原始源码回执精确恢复。

### 隔离诊断预览

使用本工作树的 `node scripts/dev-native.mjs --diagnostics --binary … --ui-preferences /tmp/pion-screen-preview.XLe9Gj/ui-preferences.json` 启动新窗口。临时偏好路径独立，动态灯和反射均显式开启；只连接诊断 sidecar。预览内 F12 修改保存到该临时文件，原偏好未迁移或覆盖。未操作业务窗口或真实 profile。

- 原 launcher PID `1588130`，窗口 PID `1588138`；cwd、exe 和 SHA-256 已核对。binary SHA-256：`579487cadb5021763186442c85f2202e6b85f6857374618c51e8e3c1464b766c`。
- 日志 `/tmp/pion-screen-preview.XLe9Gj/run.log` 确认 Vulkan 独显、`screen-space SDF glass`、灯和反射开启，并确认共享 GPUI／玻璃首帧提交。该旧窗此后已退出，本轮未发送关闭信号。
- 1714×1382 宿主 CPU 有界采样取得 120 个完整交帧间隔：present-return 间隔 P50／P95 为 5.667／11.521 ms，draw→present-return 为 1.989／3.116 ms。边界止于队列 present 返回，缺合成器显示反馈；此记录只对应该诊断场景，零旧方案同条件基线，当前没有显示 FPS 或帧率增幅结论。

被拒绝修整的隔离预览窗口 `1834588` 也已退出；其临时偏好及日志留在 `/tmp/pion-screen-edge-preview.XH5XVy/`，只归拒绝快照。回撤已重新构建开发binary，SHA-256与上一版完全一致：`579487cadb5021763186442c85f2202e6b85f6857374618c51e8e3c1464b766c`；两次诊断预览均已退出，本轮未重开额外窗口，运行中的业务窗口保持原样，重启后采用回撤版。所有用户偏好及此前未提交成果保留。

实窗观感、真实会话流式正文及跨菜单／分栏交互仍待用户验收；上述源码／小 GPU／首帧收据分别守其范围。未提交、推送、安装依赖、迁移资料或调用提供商。

## 旧物理快照

前轮反射后台准备专项已正常结束：`cold_reflection_preparation_keeps_the_old_renderer_live` 共 946.12 秒，其中反射冷准备 938.398 秒；完整采用、暖回切、反向和 stale 拒绝均通过，原 GPU completion 已确认，同目录 `exit` 为 0。原 owner `3567520`／`3567531`／`3567552` 已退出，日志 `/tmp/pion-reflection-prepare.BSmDLb/run.log` 保留。该收据限旧物理源码快照，当前日常 Screen 使用独立小配方。
