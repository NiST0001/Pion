# 统一透射后模糊

> 日常 GPUI 已切换为[轻量屏幕玻璃](gpui-screen-space-glass.md)。本页算法、成本及收据限所属物理参考快照。

## 选择与实际帧图

用户选择：先算折射和色散的清晰结果，统一模糊透射，反射最后叠加。F12 → 渲染 → 效果，全局「磨砂采样」追加索引 4「后模糊」。原 0 参考、1 两次、2 三次、3 四次保持；GPUI 缺键默认后模糊，已存选择优先，独立窗口／probe 默认参考。首次分配前解析已存配方，Defaults 仍回启动缺省。

1. 当帧背景和准入的 Lower／Topbar 正文重放、裁剪 atlas 先就绪，保原物理分辨率、来源及前后景绘制边界。
2. Post lens 独立配方保有限实体、出射、内部 Fresnel 分支、吸收、RGB 色散、覆盖积分和 R/W；T 的每个有效后壁节点改读清晰源，原节点 Frost 重建退出。
3. Post 生成源直接剥离已退出的节点 Frost 核与大数组，保留 W 共用的方差步进，避免交给每个驱动再优化这些无贡献函数。新 raw T 保存清晰透射和私有 source／sigma 元数据。原 HDR 仍先写 T+R/W 及原分类 alpha，reflection、guide 的所有旧 lane 保持。
4. 同帧 Kawase 金字塔：半尺寸 seed 起步，最多六级 5 点 down，最后按目标像素半径从选中层作 8 点 up 并混合。这里采用多级 down＋直接选层 up 变体，避免逐层 up 的中间链和第二张全尺寸输出图。将同像素原 R/W 点读叠回 HDR，只写 RGB。
5. 原 resolve、显示 AA／锐化、涂层、直视灯、GPUI 普通前景文字和 F12 仍后绘。一次 lens、一次 resolve；Kawase 只过滤 T，现有显示滤镜仍沿原路径处理合成结果。

## 隔离和近似

- raw 格式 RGBA16F，a 为 `band*512+q`；band 为 Wall／Lower／Topbar，q 为 1–511，`sigma=exp2(q*10/511)-1`，上限 1023 渲染像素。全部编码在半精度整数精确区间，0 表示清晰旁路。
- 元数据半径按真实有效路径的像素覆盖、透过率和对应 RGB 通道亮度权重累积方差，沿近单位 screen 放大率近似；色散落点间距已有清晰 T，保持独立。采样亮部不参与半径或光源构造。
- 每个正权双线性供体都核来源及玻璃 ID；后续 mip 保存紧凑精确标签，递归阻止跨玻璃、Wall／Lower／Topbar 串色。粗层失配退细层，无安全层保原清晰 HDR；零 sigma 保原值。
- 混合轮廓、倒角、接缝和无结构基底 Raised 保清晰积分，避免一张前 owner 标签跨越另一 Base 的裁边。首版边缘会留较清晰的窄带，复杂叠层也可能更清晰。
- 下采样核 `/8`、升采样核 `/12` 为正权归一化；多级按方差插值，避免按对数半径混合造成中间档偏宽。原物理几何及 R/W 采样不变；screen 散射核、路径平均半径及量化属于获批的可逆视觉近似。参考档继续可用。

## 资源、失效及确认

- 旧三种 recipe 的 ABI／设备门保持。三个 Post 变体额外绑定 11 写 raw T，仅 Post 要求四张 storage texture。
- 新常驻图像为 `8*W*H + 8*sum(实际mip像素)`，checked 计入原 1 GiB 门。Post 无 replay Frost；原壁纸 Frost 图仍计驻留，在 R/W off 时可跳其 seed/reduce。背景变化而未生成时保持无效，后续恢复读取前补建。
- startup、resize、同帧 replay、host 底图与 lamp cache 准入均计新图。跨配方预检另计旧 replay／灯／host 尚驻留的峰值；GPU 创建经 Validation／OOM／Internal scope 成功后提交。启动和 resize 继续沿原图形错误路径，无自动降分辨率或静默换档。
- F12 已知预算／能力拒绝只提示页脚并保原档。滑条预览记录原 snapshot；松手拒绝或取消恢复数值、来源和暂停状态。原为 Post 的拖动短期预留其图像额度，legacy 预览的正文、灯缓存和 host 底图共守该预留；提交／回滚结束即退休。
- Post 禁旧局部 damage 跳写，完整写当前 raw。全部后处理跟随 lens 脏帧，完成并接纳后缓存 HDR；纯显示更新、R/W off 的纯灯更新仍可只 resolve。正文到来、每次重放或退场照原失效，失败不发布光学、灯或去重接纳。
- Post 的独立管线及图像只在原设备／队列上操作，反射切换、灯 buffer 扩容、正文重绑及 resize 都绑定同帧 raw；跨 Post 换档退休不匹配的 alternate recipe。没有全帧 CPU 读回、历史重投影、后台线程或业务请求。

## 计时与验收

`PION_FRAME_PROFILE=gpu ./dev.sh` 新增 `post_frost` 区间，使用同一个有界查询槽的首 seed 起点和末 composite 终点。日志按视口、动静、实际 pass mask，再按采样档、反射和灯开关分组。R/W off 的 Post 可以同时省去 `frost_pyramid` 和 `transcript_frost`；真实收益需比较整个帧图，原先只看 lens 的耗时会漏掉后处理成本。

已核验：

- 复用原离线缓存，GPUI all-target `cargo check --offline --locked` 和开发 binary 构建通过，零告警；`git diff --check` 通过。
- 定向 Rust 回归通过，覆盖 Naga Post 三变体、原参考 ABI、F12 五档及稀疏 Store、预算／预留／灯规划、真实 Frost 失效性、Kawase 权重／量化／方差插值、性能分组及独立窗口 footer。30 项相关 Node 启动器／原生源码回归通过。
- 已执行一个真实硬件 Vulkan 后处理专项：`renderer::renderer_post_frost::gpu_tests::real_gpu_post_frost_isolates_donors_and_preserves_hdr` 通过，范围为自有 41×21 人工 raw T／guide／R/W／HDR，覆盖奇数尺寸、恒定场、跨 owner／source 隔离、零码、无安全供体、同像素亮芯及 alpha。
- 同一串行测试已正常结束：上述后处理专项、完整镜头对照 `renderer::tests::lens_preview::post_frost_keeps_lens_coverage_and_reflections` 和 `renderer::tests::panel_drag_rolls_back_rejection_and_releases_post_reserve` 三项均通过，总耗时 1231.42 秒，`/tmp/pion-post-frost-gpu.SkLvzS/exit` 实际记录 `0`。原 shell `3376668`／cargo `3376669`／test `3376680` 均已结束，日志保同目录 `run.log`。此收据限节点核剥离前的生成源；剥离后与[后续出口求根／RGB 复用](gpui-glass-transmission-cost-cleanup.md#折射出口求根与-rgb-准备)的当前源已通过离线检查，实际镜头像素另验。等待期间尝试读取堆栈被原 ptrace 权限拒绝，未提升权限、修改系统设置、终止进程或自动重启测试。

当前节点核剥离与出口求根版本的完整光学／正文去重 GPU 对照、正常业务窗口、真实会话、实窗观感及 FPS 继续待验；上述三项 GPU 收据保各自原快照及夹具范围。当前无帧率增幅结论；原未提交成果保留，未提交、推送、安装、资料迁移或请求提供商。
