# 玻璃透射成本与残留告警清理

> 日常 GPUI 已切换为[轻量屏幕玻璃](gpui-screen-space-glass.md)。本页算法、成本及收据限所属物理参考快照。

## 源码分析

本轮延续 F12 灯光／反射对照。结论来自当前工作树源码，GPU 分段耗时与 FPS 仍待实测。

- `shaders/lens_optics.wgsl` 的平面快路径合并透射节点，Frost 用预滤 mip 加正权重二维残差核重建。以 1×、视口宽高为 4 的倍数、默认模糊 0.40、远离边界的单层平面为例，单节点落 mip 1，常见每轴 4／5 组、合计 16／20／25 次纹理采样。更宽的重建核每轴至多 13 组，跨级过渡会同时读取两级；这属于源码工作量，显存事务和 GPU 耗时另测。
- 倒角在覆盖积分点逐波长求有限实体出射。正色散且非法向时走 G／R／B 三路，主层每路最多 6 次出口尝试，Raised→Base 等叠层还会另求下层出口；只有命中有限后壁并通过遮挡的节点读取背景。覆盖点、色散、内反射和磨砂重建会相乘，实际次数由轮廓、临界角、能量和遮挡决定，循环硬上限仅作边界。
- `renderer_transcript.rs` 只重放 Lower／Topbar 的局部正文，但所需的每条 Frost 层仍覆盖全视口；两层共用 seed／reduce 调度的 Z 维。静态已接纳背景及光学已有缓存；活动正文源继续逐帧重建所需源和光学。
- `Coarse` 只改外部反射 R／W。F12 关闭反射后仍执行透射 T、其有限内反射及 Frost；关闭灯光后仍有背景、正文与前景成本。

## 本轮精确省算

1. `media_sample.wgsl` 保 cover 映射和 clamp。实际纹理坐标两轴分数均精确为零时，以同一 texel 的 RGB × alpha 返回，四读收至一读；任一分数非零均走原四读与直 alpha 插值后预乘，无 epsilon 或坐标舍入。
2. `renderer.rs` 只在反射关闭、上一光学输出已接纳有效且所有 T／guide 输入未变时，允许纯灯表更新跳过 lens compute。灯表／uniform 仍上传，resolve 继续计算直视灯、前景遮挡与显示处理。活动正文重放、正文退场、背景／Frost／几何／材质／接触变化及失败失效沿原路径重算。
3. F12 切灯光／反射时，保同源已有效的壁纸 Frost。原背景／媒体／尺寸变化与提交失败仍使相应缓存失效，lens、正文绑定和灯缓存继续退休。

保原设备、队列、帧图像与预算，无新增 pass／线程／timer、跨帧玻璃历史或全帧读回；原分辨率、Frost 核、色散、覆盖率及有限出射保持。

## 残留告警

- `sidebar/tree/catalog.rs::Row`、`Tree::registered_session`、`ChatView::transcript_with_clearance`、`BackendModels::apply_pending` 只保测试编译。生产目录／正文／模型入口及既有测试继续使用各自实际路径。
- 删除零调用的 `HistoryLive::reject` 和退役 `BackendChat::retry_draft_start`。旧草稿回归改走实际的信任重读后显式发送，原稿、选择和在途 owner 保持。
- 未增加 `allow(dead_code)`。既有 F12 开关及其它未提交改动保留。

## 可选的下一步算法

以下为该轮提出的方向。后续用户已批准 2–4 次采样试验并要求接 F12，实际接线与取舍另见[快速磨砂试验](gpui-fast-frost-sampling.md)。

- 若 `transcript_frost` 占主导：优先研究同网格的局部 Frost 更新。要守逐级滤波支撑、奇数尺寸、半像素相位、边界和 RGBA16F 舍入；现有按带重放及去重继续核当帧 owner。
- 若平面重建占主导：可做显式快速 Frost 档，复用现有 mip，把宽模糊残差核近似为每级 4 个正权线性 tap、跨级最多 8 个。高反差细字、尾部形状和亚像素滚动响应会变化，先给用户选择和对照。
- 若倒角出射占主导：RGB 共用绿色主路、减少覆盖点或以 LUT 近似出口可进一步省算，但会改变色边、内反射、遮挡及亮峰；保参考路径，另行选择后再做。

本页所属的精确省算轮次保原算法和设置；后续低采样试验见上方链接。可在 GPUI 工作树使用 `PION_FRAME_PROFILE=gpu ./dev.sh`，按同尺寸、同背景及相同 F12 参数对照 `frost_pyramid`、`transcript_frost`、`lens_optics`、`resolve` 的 P50／P95。常规业务窗口、真实 profile 写入及系统输入各守原许可。

## 核验范围

本轮已完成：

- 使用原隔离缓存运行 `cargo check --offline --locked --all-targets --manifest-path native/gpui/Cargo.toml`，最终零告警；`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过且零告警。
- 15 项定向 Rust 回归通过：实际组装 shader 的 Naga 解析／验证、仅透射模块裁剪、整数／分数／透明媒体 CPU 采样对照、lamp-only 失效矩阵、草稿／历史／模型／目录既有调用，以及侧栏排队目标契约。补充该真实状态回归后，直接引入 UI 模型的 `interaction_models` 测试构件也清除了原三项未覆盖 API 告警。
- 5 项相关 Node 原生入口／背景／页签源码回归通过；`git diff --check` 通过。两路独立只读复核覆盖采样语义与帧有效性。

新增 GPU 逐像素／强制重算对照夹具保持显式 ignored。本轮未执行 GPU、GUI 或性能采样；Rust CPU 镜像与 Naga 验证仅覆盖其各自范围，实际像素、驱动及帧率继续独立验收。未安装依赖、读写真实 profile 或终止用户进程，改动未提交。

## 折射出口求根与 RGB 准备

用户批准先实施这两项，半分辨率、绿色光路替代 RGB、覆盖点削减和出口 LUT 均保后续选择。

- `shaders/lens_exit.wgsl` 集中有限实体出口。Reference 档保原平面快路、14 次内部 witness 和 20 次二分；2／3／4 次及后模糊档尝试最多六轮有括号保护的 Newton／割线。候选仍由原 L4 场的实际符号更新内外端点，接受宽度为原 witness 区间的 `2^-20`。近切线、L4 极点、切角折点、浮点异常或精度未达标时走原求解器。沿用真实内端点和中点法线，无表面偏置。
- 每个保留 slab 在波长循环外准备局部 XY、基准 IOR、出射逆缩放和形状包围盒；同一 tap 的 Base primitive、形状、材质和出射准备只做一次。入口和裁剪继续共用原 `lens_contact_entry`／`chat_segment_hits`，避免复制片段判断。
- G／R／B 分别计算 Snell、实际出口、后壁与遮挡、有限内部反射和路径方差；辅助 slab 归约顺序、六出口上限、`0.002` 阈值及各自的色散 IOR clamp 保持。Base 仍只用当前获准叠层，局部准备随当前 tap 结束，无跨像素／跨帧缓存、额外资源或偏好键。
- F12 切回「磨砂采样 → 参考」同时恢复旧求根和旧 Frost，供完整参考路径对照；独立窗口／probe 的参考默认保持。其余档的 root 和法线在原数值精度目标内求解，临界分支及最终像素仍需 GPU 对照。

源码与离线核验：

- CPU f32 镜像覆盖直肩、圆角、切角、非均匀缩放、左切面、薄边、界面起点、斜向、临界角两侧、真实法线 Snell 入口及首个内部反射；核内外括号、距离、法线、回退和 Reference 旁路。原有材质／入口／裁剪 helper 的运算顺序按源码复核。
- 成功曲面样例由原 23 次场求值收至 6–11 次，另有 3–5 次斜率求值。回退样例包含尝试开销：近临界示例 24 → 28 次场求值，近切线 24 → 40，无 witness 的失配 16 → 32；这些为 CPU 镜像工作量，GPU ALU、分支和整帧收益另测。
- 六项数值／共享源回归、四项 Frost 回归和实际完整 shader 的 Naga 检查通过；另显式执行已有 `checked_vulkan_stage_layout`，原三类 recipe 及质量分支通过 Vulkan 1.2／1.3 的离线 SPIR-V 校验，三类 Post 通过 Naga。GPUI 离线 locked all-target check 和开发 binary 构建通过，零告警；静态 diff 通过。
- 前一轮串行 GPU 的三个专项已正常结束，收据见[后模糊记录](gpui-post-transmission-frost.md#计时与验收)，范围限其剥离前源码快照。本轮新求根／共享数据的实际 GPU 像素、实窗及 GPU 总耗时／FPS 继续待验；本轮未启动新 GPU／GUI，没有帧率增幅结论。沿用已有缓存，未安装、提交、推送或修改真实资料。

## GPUI 反射开关的窗口线程阻塞

首次直接开启 F12「玻璃反射」时，原 `GraphicsState::apply → Renderer::set_live_options → with_reflection_mode` 在窗口回调内同步创建完整反射 compute 管线。其冷编译可持续数分钟；同配方回切已有 alternate 时走暖路径。

- 新 `renderer_reflections.rs` 拆出原设备的单次准备任务，复用 resolve 和布局；后台收齐原线程的 Validation／Internal／OOM scope，编译 panic／设备错误仍沿原 owner。准备没有 GPU 提交、队列等待或新 Device／Queue。
- GPUI `glass_window/reflection_task.rs` 用既有后台执行器运行任务，保留旧反射关闭帧及原编辑／IME。全局勾选反映最后明确目标，期间可反向；真实完成后核原设备／错误 owner 和 Post／质量／反射配方，成功才采用和保存。切到局部目标也只采用原全局动作，普通灯光与外观变更保持。
- 原拖动 snapshot 尚未收口时延后采用，提交或回滚后继续；同 legacy 配方的 0–3 档仍可调。实际 cold 槽期间，跨 Post／全局 Defaults 的冲突动作提示本次未应用，零自动重放。
- 关窗立即退休采用意图，实际编译任务仍由原窗口持有；事件循环异步等原 observer 和 worker 返回，再走原 GPU finish。没有超时当完成、后台 detach、自动重编译或临时切换反射画质。
- `lens_main` 的两处 `chat_rear` 收为单一循环调用点，保持普通 chat → mounted、各自门槛／clip／候选及两次原序 f32 加法。六变体的 Naga IR 核调用点及顺序，原三类的 Vulkan SPIR-V 校验通过，未改 R/W 数学。
- 定向 shader／来源／生命周期回归及 GPUI 离线 all-target check／开发 binary 构建通过，零告警。修正两处既有源码断言：壁纸 Frost 已由 Post 准入 helper 决定，出口法线已迁到 `lens_exit.wgsl`。
- 当前实际验证目标为 Linux Wayland／Vulkan。独立 `window.rs` 的同步切换、Defaults／跨档自身的其它冷建路由保原实现；GL／EGL 的 context 编译锁会串行设备操作，其响应和整体实窗仍待单独核验。

实际 GPU 专项仅启动一次：`renderer::tests::lens_preview::cold_reflection_preparation_keeps_the_old_renderer_live`，自有 41×21 人工纹理，RTX 5090／NVIDIA 620.85.02／Vulkan。后台准备发起后，旧 off 帧提交返回约 1.228 ms、读回约 4.030 ms，回执为一次真实 submit，原反射偏好仍未 author；此时间仅覆盖该旧帧。该旧物理专项现已正常结束：完整采用／暖切换／反向／stale 拒绝通过，原 GPU completion 已确认；总耗时 946.12 秒，后台冷准备 938.398 秒。原 shell `3567520`、cargo `3567531`、test `3567552` 均已退出，日志 `/tmp/pion-reflection-prepare.BSmDLb/run.log`，同目录 `exit` 实际为 `0`。未终止、超时重试或另开重复 GPU 测试。冷编译耗时、实窗和整帧收益分别记账；没有 FPS 增幅结论。

### 折射后续优先级

1. fast 失败沿本条射线原始 witness／包围盒回退，共用初始化，减少已记录的重复场求值；原括号和旧精度目标继续核验。
2. 对固定 XY 或可证明锁定同一侧面的直边／切边，解析 L4 候选或用前一路根作新波长初值；新射线仍独立核原场和括号，边界／临界失败沿原路径。
3. LUT 先只提议候选，保独立验证；直接替代有限出射、屏幕空间 UV 偏移或半分辨率追迹属于质量实验，可能改变细边、色散、内部反射与遮挡。本节为该物理轮次的备选方向；后续用户已选择[轻量屏幕玻璃](gpui-screen-space-glass.md)替换日常 GPUI 路径，原物理算法保独立参考。
