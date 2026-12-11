# 唯一 Screen 轻量屏幕玻璃

## 当前选择

用户确认回撤后的原 Screen 性能达标，作为唯一配方；本轮又明确批准沿该轻量配方补逐层合成，再核开销。GPUI 开发入口（含诊断、只读及交互窗口）、独立窗口与 probe 共用 Screen；`RenderOptions` 仅保 `render_scale`、`glass_reflections`、`ui_lights`，`screen_glass`、`reflection_quality`、`frost_sampling` 运行分叉及独立物理参考入口退出。

沿用原 GPUI 控件、编辑 Entity、草稿、IME、宿主帧时钟及关闭 owner。此变更只接图形路径，无业务请求、认证或资料迁移。

## 算法与复用

- `lens_screen.wgsl` 直接在 GPU 求 SDF 轮廓／着色法线和屏幕偏移，省去浏览器位移图图片及 SVG 滤镜中转。原圆角、切角、仿射缩放、接合及 scope 共用 `lens_geometry.wgsl`／`chat_geometry.wgsl`。
- 原 `chat_hit.wgsl` 共用临时玻璃的 tile 候选、反向绘制顺序与 clip。scope 仅定最终 owner，保留下层光学；不同层无包围盒重叠时保原单面快速路径，重叠按语义 rank 与真实 frontZ 分组，同 Z 逆绘制替代。每层边缘保 2×2 子样本面积近似，细于子样本间隔的轮廓可能变化。
- 折射以原 SDF／L4 法线乘有界虚拟厚度作单次 UV／RGB 偏移，色散沿原强度控制 RGB 采样。实体出口求根、TIR 和多次内部反射退出。
- 磨砂使用 wall 与 Composer／Topbar／Popup 独立源正权 mip 链，按低／中／高执行 4／8／16 个正权采样并选分数 LOD，默认中；硬件双线性／跨 mip 读取另计。零模糊走共享清晰采样；清晰中性平面保源颜色，亮度与涂层沿原参数，旧实体吸收和界面透射损失退出。
- `lens_background.wgsl` 共用同帧来源和裁剪 atlas。每个覆盖子样本按真实 owner 选择 Wall／Composer／Topbar／Popup；Raised 在 Composer 内沿 Composer，真实 popup 沿所属前景 ticket，裁剪外回到壁纸。保原 HDR／reflection alpha、混合覆盖和源退休；`guide.w` 用 base-5 独立计数／256 编码三源覆盖，各源独立去重。
- R 沿同帧壁纸及已准入 Composer／Topbar／Popup 源读取完整 RGB，source／clips 保持。环境平面响应降至此前的 1/4，真实倒角增强；粗糙度使用现有 mip 的单次环境采样。有限灯沿反射方向与真实灯面 Z 定位，掠射连续收限；亮芯 core 与柔肩 shoulder 相加，各按灯体面积／周长归一，肩部预算至多半个源，宽度为 `2.8 × slope × 真实 gap`，保笔画方向和端点。灯响应独立于环境基底并随真实接收方向变化，发光强度与反射强度各保持线性 0–4 控制及原偏好。沿原 mount、接收朝向、clip 与附件自身反射排除，3003 下沿直边继续省去壁纸窄线。无旧多段折返、GGX 有限面积积分或全窗前景来源。
- 直视灯沿原最终像素覆盖与有限轮廓，按真实 mount-plane 区间仅合成一次，后方灯随下层色透过上层；每层应用原涂层，最终显示 AA／锐化／输出编码一次，锐利前景与 F12 保原顺序。

## 配方、偏好及资源

`build.rs` 仅拼接 Screen 的共享几何／灯面／来源和轻量入口，生成 `lens_screen.wgsl`；旧物理变体退出。Screen 的计算绑定沿原 0–10／14／15／17／18，新增 binding 19 为 previous-guide，Post binding 11 和旧 lamp cache 保持退出。

Screen 逐层复用既有配方与 Frost，Post raw T、Kawase、物理灯缓存和旧物理 damage 计算保持退出；光学失效时无重叠沿单面 dispatch，重叠按层执行，命中沿原缓存。旧基本帧 40 B/px、wall／replay Frost、三源 atlas，与新增 composite RGBA16F 8 B/px、previous-guide RGBA32F 16 B/px、一层合成 Frost、Popup 两张 HDR16 退休快照（合计 16 B/crop-px）及至多 32 MiB 宿主 resolve cache，共守 checked 1 GiB 门。原三源 atlas 16 MiB cap、设备、队列与真实 GPU 收尾保持。

- 无 Screen 持久化偏好键或入口选路。
- F12 → 渲染 → 采样质量 →「模糊质量」为 1／2／3（低／中／高，4／8／16 tap），默认 2。`blur_quality` 为 global-only 稀疏偏好，Delete 清显式值恢复继承，Defaults 回 2；质量只改采样密度，zero blur 精确旁路，`RenderOptions` 三项保持。旧 `frost_sampling` 继续 opaque 留存，无运行作用，旧控件保持退出；已存 4 无 Post 图像分配。显式 0、未知值、坏读保源及原保存生命周期保持。
- 颜色、不透明度、磨砂、色散、反射强度／粗糙度及逐项继承沿原存储。GPUI 的动态灯光／玻璃反射缺键初值保持 0，环境严格接受 0／1，已存显式 0／1 优先；独立窗口和 probe 保原灯光／反射启动初值。全局 Defaults 清显式值并回启动初值，局部 Defaults 保全局开关；反射切换沿唯一 Screen 配方，保原设备、队列与帧图像，所属绑定随切换退休，重开灯采用新预绘快照。最后明确目标、真实 pending 和关窗实际任务屏障沿原 owner 接线。
- GPU profile 保原视口、动静、pass mask、反射与动态灯开关分组，无 Screen／物理或磨砂档位分组及 `post_frost` 阶段。光学、Frost 和前景总成本分别观察。

## 切角、环境反射与滚动背景

本节保切角／容量修正时的历史收据；其中无新增 pass／图像限该快照，当前逐层图见后节。

用户以「图像 3」要求接近旧方案的切角柔光，并指出正文滚动时气泡／代码块背景消失。

- 硬折边来自切角半平面法线在交界直接切换。仅在倒角内将交界着色法线连续混合，保原 SDF、L4 高度、45° 轮廓、覆盖与拾取。
- 缺面复现：旧 64 槽先分配 40 枚导航、20 张侧栏卡和 2 个控件后，两个仍可见气泡／代码块只各剩一个槽。滚动改变面积优先序，原可见代码块被丢弃。当前表扩到 256，容量内所有类别完整接纳，退出父面／Raised 半额分配；超限仍保原有限筛选，未宣称无上限。GPU 每 lane 至多粗筛四描述符，8 个 u32 掩码为 32 B；uniform 仍小于 16 KiB，像素只遍历命中候选。无新增 pass 或全帧图像。
- 反光修正定位和宽度，保有限亮芯与向内长肩；环境独立读取同帧 RGB，保原材质及开关。普通前景的任意颜色仅在原重放源已准入范围内参与，未新增全场采集。
- 本轮日志在 `/tmp/pion-glass-corners.Y3yRJDUB/`：切角纯几何、shader／SPIR-V、GPUI 准入回归及小尺寸 Vulkan 核验均通过。GPU 覆盖第 256 个描述符、最高字前景遮灯、移动／退场／反射回切、RGB 无灯环境和默认粗糙度内瓣；最初肩部过窄的失败保留在 `reflection-color.log`，修正后的集中收据为 `gpu-final.log`。离线开发构件通过，隔离诊断窗口已提交 1714×1382 首帧，动态灯与反射使用新临时偏好，原业务窗口及配置保持。实际滚动连续性、图像 3 参考观感与性能继续由窗口验收。

## 三源玻璃、局部裁剪与模糊质量

当前 Composer／Topbar／Popup 使用独立来源，band 位分别为 1／2／4，各守 barriers、crop、ink 与 owner。逐来源局部初始化 → paint → copy atlas，与逐层光学有序交替，末端显示 AA／锐化／编码一次；浮层开启保留 Composer 来源。旧 Composer／Popup 互斥及 Topbar 空间相离 gate 退出。

Composer 部分裁剪保完整 bounds 轮廓和实际 clip，空 clip 才退出；重放 crop 仅取 visible clip。临时玻璃统一采用 effective global（含 Oneiron 缺省），显式 0 保持。分数像素 marker 按实际 receiver 范围核覆盖，省去外扩 atlas 整像素覆盖与全窗口 crop 排斥。静止时的全局涂层变化同时更新 Base 透射项，清除仅重绘 display 留下的旧光学缓存。wall／replay Frost 采用显式 specialization，退出 dummy 尺寸猜测；各来源独立 Frost 最多三层，wall 链独立。三张局部 atlas 仍合计 16 B/px，守 16 MiB 与 checked 1 GiB 总图像门，Frost 按实际层数计费。

`LensInput` 保 80 B：base、三个 crop 和 Composer world clip 各占 16 B；base.y／z 携层 selector，binding 19 为 previous-guide。`guide.w` 保 base-5 独立计数／256，GPUI 去重参数保 32 B 并携来源 band。源取样及重复锐利墨迹移除各核实际 crop、ink 和 owner。此前图像 3 参考的连续切角法线、彩色环境反射、有限灯亮芯与向内 glow 成果保持。

本轮日志目录 `/tmp/pion-glass-panels.NqXXn5cS/`。当前 shader／布局／质量定向 29 项、SPIR-V specialization、14 项小尺寸硬件 Vulkan 光学、7 项旧来源迁移核验、6 项 GPUI 重放边界单测及同 encoder 三源实际 replay／去重 GPU 核验通过，离线开发构件通过。GPUI 内容玻璃／偏好定向收据另为 `gpui-final-first.log`。覆盖三源重叠／退场、部分 clip、全窗口 crop、Frost atlas 恰等视口、有效缺省材质、质量与精确零模糊。`coating-cache-before.log` 保留静止涂层缓存失败，`coating-cache-after.log` 为修复后与强制重算逐字节一致的收据。旧来源核验保实际 Screen 2×2 AA 与线性涂层语义，旧体积双透射预期退出；专需软件 Vulkan 的首项未纳入该硬件批次。隔离诊断窗口 PID 906602 已核 cwd、exe/hash 与 1714×1382 同 surface 首帧，临时偏好保持原字节，归属见 `preview-final-confirmed.json`。真实业务窗口、原会话与配置保持；实际菜单／滚动观感及新性能继续由窗口验收。后文单 Lower、两层 Frost、48 B ABI 等数值均属各自已签收历史快照。

## 此前反光层次与亮度修正

有限灯亮芯与柔肩相加，灯响应独立于环境基底；平面环境减弱、真实倒角增强，避免整面反光过于平均。直视灯、曝光、透射、三源、模糊质量、pass、图像预算和几何保持。

日志 `/tmp/pion-reflection-contrast.zpBZ` 记录私有 480×240 样本（反射 0.4、粗糙度 0.1、灯增益 1；Oneiron 继承缺省仍沿原值）：core 的 Composer／会话卡 HDR 指标由基线 `0.00815／0.00677` 升至 `0.06274／0.05255`；发光与反射强度均为 4 时为 `2.5098／2.1016`。默认显示 gain 为 `37／34`，基线为 `7／7`。这些数值仅覆盖该样本，业务窗口与全局性能另验。

当前 22 项 shader、SPIR-V specialization、15 项小尺寸硬件 Vulkan 光学及 2 项前景来源核验通过，离线 GPUI 开发构件通过。内部样本图在 `visual/`，隔离诊断窗口 PID 941910 已核 cwd、exe/hash 和 1714×1382 同 surface 首帧，临时偏好字节保持，归属见 `preview-confirmed.json`。原业务窗口及配置保持。HDR 透射回归按每个已存储操作数的半个 binary16 ULP 严算容差，再加 `2e-6`；强反光下以 `T + R` 减去 `R` 会受真实存储量化影响，固定 `0.001` 容差已退出。数值指标与首帧收据各守范围，真实观感与性能待验。

## 逐层补齐与限定开销

用户截图指出被盖住的玻璃直接消失。旧近似只取最前面，history scope 又剔除 Composer 下方玻璃，涂层仅沿 Base；三源同时存在仍缺下层已着色结果。用户明确批准沿轻量 Screen 补逐层并随后核开销，额外阶段与图像沿本轮批准，旧重物理路径保持退出。

`renderer_layered.rs` 在可见实测 BBox 出现不同层重叠时启用：BodyBase／BodyRaised → Composer／Topbar → localRaised／附件 3001 → Popup，各语义 rank 再按真实 frontZ 分组；同语义且同 Z 逆绘制替代，避免重复增厚。scope 只定最终显示 owner，各下层保留光学。每层沿原 Screen／Frost／涂层，下层着色结果成为上层输入。直视灯按真实 mount-plane 区间仅合成一次，后方灯可透过上层；最终显示 AA／锐化／编码一次。当前保守 BBox、全视口阶段和四个几何面积样本保质量，无跨层重叠保原单面快速路径。

Lower／Topbar 源初始化为已合成 Body，Popup 源初始化为已合成下层。GPUI `paint_transcript_source_for_composited` 按真实 Scene marker 分段，退休已合成 Lower／Topbar 墨迹，保 Composer 前景与 Popup 自字。guide 沿同帧累计覆盖，保持 80 B `LensInput`、32 B 去重参数和 base-5 ABI；base.y／z 为层 selector，binding 19 为 previous-guide。默认 GPU 后端保原业务依赖，真实 Raytrace 实接测试由显式 optional feature `raytrace-test-support` 启用。所有新增图像计费见上节，Popup 实际快照为两张 HDR16，共 16 B/crop-px。

### 已取得的限定收据

主收据 `/tmp/pion-layered-audit-20261205/RECEIPT.md` 与原始日志保持；本次文档同步只核读收据、源码与静态 diff，未另跑测试或窗口。

- `final-gpu.log`：19 项无窗硬件 lens-preview 回归通过，覆盖同帧零反射基线、层叠反射 headroom／精确恢复、source／owner 退休、透明／半透明／不透明上层后的直视灯及原近似有限灯足迹；重复同源核精确图像与 crop 分配身份。
- `final-composer.log`：7 项硬件来源回归通过，覆盖 scoped 下层、各层 Base 亮度／涂层、透明 Popup 透过 Topbar、source-over 重放、完整 Lower 去重与已折入合成色的反射。旧单独 R 比较随 capture 后反射折入 RGB 调整为同帧零强度对照及真实合成贡献。软件专用项未执行，初次宽筛选在构造 GPU 前因缺 SwiftShader 隔离前提退出，保原日志。
- 定向 source／layered、screen shader／scope 回归和生产纯库离线检查通过，Raytrace 静态 diff 检查通过；范围见 `targeted-unit.log`、`targeted-shaders.log`、`production-check.log`。
- `/tmp/pion-layered-joined-final.log`：真实 Raytrace + GPUI replay source + guide 同设备无窗联用测试 `headless_raytrace_composited_popup_uses_actual_gpui_replay_and_guide` 通过；编译保原 headless dead-code 告警。此收据限图形联用。

### 小样本实际开销

Vulkan RTX 5090／620.85.02，原分辨率静态中性壁纸；Base + scoped Raised + Composer + Popup，blur 0.5、opacity 0.35，反射和有限灯开启，保显示 AA／锐化，简单合成本地墨迹。每组 2 次预热、6 次观察，计时帧无显示读回。旧臂经 test-only `SingleApproximation` 使用同几何、材质、灯和 source，回到历史最前面近似；两臂视觉语义有差异，旧有界单面 benchmark 仅作成本对照。

| 尺寸／source dirty | 旧近似 graph GPU | 逐层 graph GPU | 旧 graph + 最终 resolve GPU | 逐层 graph + 最终 resolve GPU | 旧 renderer CPU + GPU wait | 逐层 renderer CPU + GPU wait |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1280×720 | 0.2301 ms | 1.3276 ms | 0.2964 ms | 1.3367 ms | 1.6495 ms | 5.2542 ms |
| 1714×1382 | 0.4480 ms | 2.9422 ms | 0.5844 ms | 2.9620 ms | 2.7213 ms | 8.6378 ms |

GPU graph 计完整 replay／copy／Frost／光学图，最终 resolve 单独计时；wall 含 renderer 编码、提交及原 GPU 真实完成等待。以上各项仅属 renderer 范围，GPUI 整帧、显示 FPS 和持续性能另测。静态 cache 样本缺当帧已准入 replay，零 graph 复用结果仅属该前提。

同语义优化复用同尺寸 replay crop／Frost 分配、直视灯区间后省去未变 guide 的全帧复制，保每层贡献、四面积样本与完整 Frost。1714×1382 graph GPU 从 3.0266 降至 2.9422 ms，CPU + GPU wait 从 9.3159 降至 8.6378 ms；另批同尺寸约 3.114 ms，保小样本波动范围。逐层 dirty 开销仍明显高于旧最前面近似，主要成本为逐层全视口 dispatch／Frost 与每像素四面积求值，屏外区域也在阶段内。

父集成收据已收口：`/tmp/pion-layered-parent-final.log` 的 shader／预算共 23 项、SPIR-V（含 resolve 0／1／2 specialization）与定向 GPU 通过；`/tmp/pion-layered-joined-final.log` 的同设备真实 GPUI 回放／guide 联用再次通过；`/tmp/pion-layered-build-final.log` 的默认特性离线开发构件通过。额外核验上层 Frost 确实扩散已着色下层的有限边界、附件与局部 Raised 按 frontZ 排序、Popup 按实际 owner 的 rank／深度捕获；两块不同深度 Popup 及 rank4 所属源的 no-op 重放保持下层材质和反光，关闭恢复。单面快速路径返回无合成 guide，省去未计费的退休快照；宿主缓存另核与层叠图像共门。

最终同配置复测在 `/tmp/pion-layered-preview.x36bIw65/cost-current.log`：1714×1382 source-dirty 的旧／逐层 graph GPU 为 0.4458／2.8990 ms，renderer CPU + GPU wait 为 2.8443／8.8720 ms；720p graph 为 0.2293／1.4165 ms。保原 2 预热／6 样本限定，未扩作整帧 FPS 承诺。隔离诊断新窗口 PID 1188822 已核 cwd、exe/hash、1714×1382 同 surface 首帧及临时偏好原字节，归属见 `/tmp/pion-layered-preview.x36bIw65/preview-final-confirmed.json`。新窗正常后，经 compositor window ID 与原 PID/cwd/exe/hash 定点核验，向旧诊断 1157559 提交 Wayland 正常关窗，窗口及所属启动器实际退出；原业务窗口保持。真实 GUI 观感／整帧性能、业务窗口和平台矩阵保待验；原业务资料、配置及历史窗口收据保持。

## 此前有限灯反光与跳转条验证

本次 97×65 Vulkan 回读覆盖细横线与斜向角灯的端点、粗糙度展宽与峰值、零功率及零反射强度。原 Screen 光学回归、SPIR-V 校验及 GPUI 离线构建通过。跳转条的分组、像素滚动、反向、裁剪命中和测量后定位经定向回归验证。

隔离诊断窗口以临时偏好开启动态灯光和玻璃反射，已提交 1714×1382 首帧。日志在 `/tmp/pion-rail-lamps.Ca4XbDo9/`；真实会话手感与新旧帧耗时另验，原业务窗口保持运行。

## 唯一方案清理时的快照

本轮移除旧实体出射、TIR、Full／Coarse、GGX／W 积分、快速磨砂分档、Post raw／Kawase、lamp cache 及对应入口、配方与资源分叉。原 SDF／L4 法线、虚拟厚度 UV／RGB 偏移、四采样 mip Frost、背景近似和有限灯形屏幕光瓣保持原值；用户拒绝的 mirror／compactbell 修整保持撤回。

wall 与 Lower／Topbar Frost、guide、去重、resolve、直视灯、锐利前景、输入／IME、1 GiB 图像门、局部预算和真实资源 owner 保持。旧算法与快照收据集中于[透射成本](gpui-glass-transmission-cost-cleanup.md)、[快速磨砂](gpui-fast-frost-sampling.md)、[后模糊](gpui-post-transmission-frost.md)及[接线记录](../gpui-glass-composer.md)，未知 GPU 完成 owner 与许可风险仍归原范围。

用户的性能确认单独记账，后文历史收据仍只对应各自源码快照。本轮清理的限定收据如下：

- 清理时验收的 `lens_screen.wgsl` 逐字节保持，SHA-256 为 `e8a69da46e9df4d36a34303053127b097e97a416e8756120d62ba69943b1cebc`；仅保此源图，移除旧物理、Post、灯缓存与对应悬空测试。共享 `lens_area.wgsl` 从867行收至381行，保有限直视灯像素覆盖及渐变，旧GGX积分退出。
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
