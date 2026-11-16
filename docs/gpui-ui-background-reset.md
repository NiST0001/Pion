# GPUI 界面背景重建

## 当前源码范围

用户已签收上轮 soft glass 330 形状，并选择完全替换旧背景绘制方案。统一入口经 `scripts/dev-native.mjs` 和 `pion-native-dev` wrapper 接同一 `native/raytrace` 混合渲染窗口及 F12 同 surface 面板；独立 bin 复用同一 renderer。旧 GPUI 背景 renderer、Slider、面板/gizmo 与全局快捷键调参退出；GPUI 业务纯库、主题和 clipboard 适配及 Node 诊断路径保留。当前唯一原生绘制入口、同窗 F12 与毛玻璃已完成源码、获准离线构件/定向回归及统一宿主新窗；F12 打开和参数变化已有实际状态观察。新 F12、毛玻璃视觉及 GPU 性能待验，G7 许可与最终构件保门。

背景现按用户纠正接入受真实发光几何照亮的三维雾、共享导向面与独立曲线透明度。下面本轮收据覆盖限定离线构件及所属截图；其后原“当前”描述及历史收据归各自原快照，保留原 hash 和失败记录。

### 雾可见度修正：覆盖与受光位置

用户截图指出几乎看不到雾。前轮GPU平流/零源/性能和冻结像素收据继续有效，视觉可见度沿用户反馈重开任务63/76。三子并行检查合成深度/照明、供雾尺度/平流和测试字段导出，父用实际GPU场及所属surface对照定位；静态检查未发现near/far反转或漏合成。原细团Gaussian横向半径约0.0091–0.0299 world，仅约0.4–1.5格，供雾分散；原Z中心0.04/半径0.055让部分光学厚度位于照明较弱的前部。宽屏超出固定XY场域的边缘仍无雾，此边界继续待验。

采用最小密度配方修正：Tidal细团noise_scale由14–26改40–55设计单位，Gaussian半径范围26–63.25设计单位，保28锚点/2lobes/总59团/密度上限及源中心偏移；左渐入改25%–40%。Scene雾Z中心改0.02、Z半径0.030，贴近原曲线/粒子光源。真实发光几何、RGB功率、illum kernel、曝光、F0/玻璃路径、网格与GPU pass/纹理预算保持；未加隐藏灯、自发光、独立反射增益或HDR亮度倍乘。单改宽度的中间field另存，未把覆盖扩大自动当作视觉完成。

证据 `/tmp/pion-fog-visible.ImOaB6/`：现有GPU ignored回归新增可选测试专用 `PION_FOG_FLOW_TEST_ARTIFACT_DIR`，未设无输出、绝对新目录/create_new导出原base/moved RGBA16F和元数据；生产未加诊断开关。旧/仅宽化/最终贴近光源各自的实际GPU300step通过；172光追普通回归及显式GPU1项、共享UI39项、双offline/locked构件通过。最终headless advect mean0.001023 ms、compose0.001040 ms，原照明/玻璃/present分账。

`gpu-baseline/gpu-wide/gpu-near` 保真实GPU384,000B输出；修改前后144,000 RGB half lanes逐位相同。按原24-midpoint/σ80/albedo.9/EV1 tone重投影的4000点全域诊断：初种散射亮度均值0.003230→0.006040，最大通道超过8/255的投影点686→911，5秒后670→866；这只描述字段投影覆盖，未作为完整画面知觉或FPS。原始RGB/A、opacity图及独立散射图分开保存，无伪色亮度增益混入最终画面。

所属surface三组静态reference同1714×1382、seq0、GL隐藏/暂停，均为首帧新PPM：`ref-before`旧雾、`ref-nofog`临时禁雾构件、`ref-after`修正雾。后两图及旧图均保原文件，PNG已转换；`reference-differences.json`分别记录前后1,244,123像素变化/mean通道差4.586，与无雾对照前后各有1,149,342/1,250,818像素变化。无雾构件仅临时新source副本将σ设0，无生产开关、依赖/锁变化或改真实源。最初普通GL-on截图混入用户拖玻璃（seq559/424），保留在before/nofog/after但明确标为定量A/B不合格；其PNG已读取作局部外观观察，不套用严格差分。静态reference与用户截图的实际宽高比不同，流动外观及最终视觉继续用户验收。

新普通 `live` window1133/PID1277143/manager1277142，SHA-256 `1bfe4adfb3bc379f999c48a43335794fd180eaf1a3da21f90ed05e80835870a3`，GL40/边宽0.015/降噪关闭、Agent disabled、reduceMotion0；核实际cwd/exe/hash，日志真实moving44/141、advect/compose各45次，保留供用户观察。旧1100及本轮普通/reference临时实例均逐一核身份正常close并持exit/Node/stdio收据（具体见各close JSON），新实例最终退出继续任务38。完整流动长时视觉、宽屏覆盖、高DPI/所有预算/资源峰值/平台待验；Ref_2视觉任务39/56保留。源码未提交，临时实验及失败/不合格对照保源，无联网、新依赖、系统输入注入或剪贴板操作。

### GPU 流动雾：解析旋度与密度平流

用户批准采用高性能模拟并要求尽量并行。本轮四个子任务分别实现GPU模块、纯时钟、时间戳扩展和当前契约，随后两路并行编写真实GPU回归与只读接线审查；主线接帧图并集中验证。`native/raytrace/`仍为唯一绘制入口；GL40/目标2560、边宽0.015、降噪关闭及原分辨率保持。

- 新 `fog_flow.rs`/`fog_flow.wgsl` 以80×50×12三维场处理密度：解析vector-potential curl叠加大尺度卷流和细扰动，XY主流/轻Z，半拉格朗日回溯线性采样；59个Gaussian快照继续作供雾源，以供雾0.12/s和损耗0.025/s指数更新，密度非负并限于F16有限范围。域外为零、半体素边界渐淡；省略压力迭代、障碍碰撞及严格质量守恒，有限格点平流有数值扩散，流动外观继续用户验收。
- CPU原f64照明RGB及源格/近场核保持，动态密度不触发CPU照明全场重算。GPU私有两张密度ping-pong及固定合成输出各RGBA16F，合计额外1,152,000 B、64 B私有uniform；原384,000 B供雾/照明source纹理保留，driver/旧集/在途另计。合成只取source RGB和动态A，雾无自发光；直视prefix与玻璃secondary绑定同一固定输出，A变化使prefix失效并沿原历史规则采用。
- 新 `FlowClock` 只计划已有宿主scene_seconds的正差；首次/Defaults/真实density变化重种，单步dt≤0.1s，长差超出部分丢弃，无补帧或新线程/timer/WAIT。暂停、失焦、速度0、减少动效沿原时钟冻结。只照明变化时compose并保密度，resize保flow资源，场景重建新建场。GPU编码顺序advect→compose→prefix→raster/seed/GL；validation/既有poll成功后采用CPU时钟和ping-pong索引，队列串行保持依赖；该逻辑采用不声明GPU物理完成，未知完成继续沿原owner/退出屏障持资源。
- GPU计时在原14stage末追加FogAdvect/FogCompose，旧索引保留，16stage使用u16全掩码；三槽各32queries、每stage256 B stride、每buf4096 B，显式双buffer合24,576 B，query/driver另计。默认off、submitted pending/accept、截图请求/forced/失败排除、缺pass unmeasured及无额外poll/帧保持。

证据 `/tmp/pion-fog-flow.whH74X/`：`tests-second.log/.exit` 172项lib通过、1项显式GPU测试ignored，bin0；该GPU回归随后以 `--ignored --nocapture --test-threads=1` 单独执行，`gpu-regression-first.log/.exit` 实际通过；两份 `build-{native,raytrace}.log/.exit` offline/locked构件通过。9份WGSL与8种栈容量Naga继续通过。首轮171通过/1失败仅为WGSL保留名target，改为flow_output后通过，`tests-first`失败日志保留。独立只读接线审查未发现确定的新问题；本轮无全仓types/tests、联网、新依赖或业务启动。

实际headless Vulkan RTX5090回归：80×50×12/真实Scene光照场，初种384,000 RGBA16F字节与CPU source逐位相同；300步×1/60s后密度变化且非负/有限/有界，全部RGB half位保持source；仅照明改零后RGB全0且密度位保持，reset恢复供雾A，冻结clock无新步进。300组时间戳advect mean0.001053/max0.002080 ms，compose mean0.001061/max0.006592 ms，合计mean0.002114 ms；仅新增两段compute区间，初始化、提交/回读/驱动、原CPU照明和玻璃路径成本各自分账，无整体FPS承诺。

所属surface冻结对照：`baseline`旧构件与`frozen`新构件同1714×1382/GL40/denoise-off/t0，均seq64/进度512，7,106,324 B全PPM相同，即2,368,748 RGB像素差0；SHA-256 `020c9b51fc86730f2f5689b451359338242bcaee6bc35210a64940e194345f8c`，PNG已读取。该证据仅保护初始冻结外观，流动中图像变化与最终艺术外观另验。

本机 `live` 明确设置减少动效0开启流动预览，原暂停/失焦门保持：window1100/PID1205952/manager1205951、SHA-256 `15a8d8e84e1a8f12aa35083885de4f9abe3c4f7033fde50bf3c756414330a419` 已核cwd/exe/hash，Agent disabled。短观察GPU分组moving34/99及98/129、advect/compose分别36/98次，mean分别约0.001及0.002–0.004 ms，denoise均unmeasured；CPU实际moving97/128组的场景/pose/fog/upload均值17.378 ms、total调用36.923 ms，混入焦点/交互分组，不作纯动画吞吐或实际展示FPS。原CPU照明和网格准备仍占成本，未用新GPU小开销冒称它们已消失。随后失焦t7.86/512步完成，6秒进程CPU ticks703→703，无后台主动补帧。

旧1086/PID1141388、baseline1098/PID1204680、frozen1099/PID1204759均在后继正常映射并核身份后精确normal close，全部exit0、原Node消失、stdio收口，见 `close-summary.json` 及三份逐实例JSON。最终1100保留供用户观察流动；完整键鼠/暂停/高DPI/低N和512预算、流动长时视觉、资源总峰值、device-lost、平台及最终实例退出继续任务38，Ref_2外观继续39/56。源码未提交；历史快照与原source/构件/失败均保留，无系统输入注入或剪贴板操作。

### 默认关闭降噪与雾形态说明

按用户要求，降噪默认关闭，启动及F12“恢复默认”共用 `PanelValues`；边宽0.015、GL40/目标2560及Bloom保持。雾实现本轮未改：预设59个柔边三维Gaussian密度团沿曲线叠加，Scene取37秒快照固定密度，当前真实曲线/粒子发光更新照明；散焦粒子和Bloom也会形成圆形光斑。

证据 `/tmp/pion-denoise-default-off.AqACMu/`：164项lib/bin0及双offline/locked构件通过，现有显式默认/renderer断言覆盖降噪关闭。新window1086/PID1141388/manager1141387，核cwd/exe/hash且实际标题denoise off、40/2560、rim0.015，Agent disabled/t0冻结；SHA-256 `8fff51c8401e91df8e1e5baf5dfbfe1f15d1306b730803b17d29734a9164b259`。新窗正常后精确关闭旧1085，exit0、所采Node1127620消失且stdio收口，见 `live/close-live.json`。本轮未截图或修改雾外观；完整视觉/性能和新实例最终退出仍归任务38。无输入注入、联网、新依赖或提交，旧降噪开启收据守原快照。

### 默认参数：反射边宽 0.015、玻璃采样 40

用户指定默认反射边宽改为0.015、玻璃每帧路径40。`glass_shape`/Scene共用边宽，F12 `PanelValues`复用Scene常量及`TraceQuality`默认，启动与“恢复默认”同步。范围仍为边宽0.004–0.070、采样1–512，固定厚度/前表面/XY/圆角及F0保持；AA步进8、静态进度512保持，默认玻璃总目标随公式变为2560。64 lane工作组保持，按实际N归一。下述64/4096性能、截图和0.040边宽收据仅覆盖其历史快照。

证据 `/tmp/pion-glass-defaults.EAPy4G/`：164项lib及bin0回归、两份offline/locked构件通过；新增/调整现有默认值、Scene/F12一致、2560目标及边宽来回修改断言，变更前后的实际修改值保持区分。新window1085/PID1127619/manager1127618，核cwd/exe/hash，标题实际为40 spp/frame、target2560、rim0.015，Agent disabled、t0/减少动效冻结。wrapper SHA-256 `c74d52ddd8982492508df7f5cad8c72c7cbf8f179e96b6a7449a49b043aa169a`。旧1080核时已exit0、PID消失且manager stdio收口，本轮未向已退出实例发close；退出事实见 `live/close-live-adopted.json`。未新增截图、输入注入、联网、依赖或提交；完整视觉/性能与新实例最终退出继续任务38，旧性能结果未外推到本默认组合。

### 混合后续性能：网格复用与玻璃路径并行

用户要求继续优化。本轮保分辨率、真实场景/光源、雾格/核/f64 精度、玻璃每帧64路径及静态4096目标；采用工作区复用、按域失效、64 lane 路径并行和真实深度14栈。证据 `/tmp/pion-hybrid-perf.iw08Il/`，此前混合及16栈收据继续守各自快照。

- `MeshWorkspace` 复用参与列表、排序位键、法线、固定双 slot 端点 Join 表及输出；私有数值 hash 与 paired miter 复用真实端点和方向。完整参与 index/depth 位键守稳定排序；保 owner、signed zero、分支/退化连接、半径、opacity 和端帽语义。背景姿态标志独立于正功率雾标志，黑背景移动仍更新；玻璃姿态/F0/粗糙度/边宽及纯显示跳过背景 mesh，仅雾变化使 prefix 失效，一般尺寸/颜色/Scene Ramp/Defaults 仍更新。
- 玻璃 ROI 每像素一个64 lane工作组，lane步进覆盖N=1–512，空lane写0，两个shared数组统一屏障/树归约，lane0写guide、历史及共同N结果；seed仍8×8。真实trace_path/BVH/Fog/BSDF保持，独立path seed及f32加和顺序变化，玻璃噪声图随之变化。validated真实最大深度直接取栈容量，当前14；增长时沿原layout/error scope重编译，CPU深度64门和48 B节点ABI保持。
- CPU静态采样完成只flush已记录成功帧；无新poll、timer、线程、强迫帧或GPU同步等待。诊断、提交pending/accept及资源关闭屏障保持。

| 定向成本 | 本轮前 | 最终采用 |
| --- | ---: | ---: |
| CPU mesh prepare 中位数，同进程opt2/7个预热后变化姿态 | 11.179 ms | 4.902 ms（减少56.1%） |
| GPU trace mean，1714×1382/1×、GL64、冻结、首64提交 | 25.101 ms | 16.210 ms（减少35.4%） |

`mesh-final/results.log`：8个相同姿态均152,640顶点、9,158,400 B，全Vertex字节相同；CPU局部probe无GPU/present，不外推动画FPS。`gpu-comparison.json` 保原分组：64 lane/16栈17.537 ms；32 lane/16栈19.922 ms故退出；14栈中间 `final-profile` 15.505 ms含随后撤回的CPU-only deposit实验，最终以 `live-adopted` 同一构件16.210 ms为准。各组均64样本、背景射线预算0、GL64；桌面负载/时钟/焦点未隔离，timestamp区间可含抢占。最终首64提交CPU总调用mean21.122 ms，其中present调用17.483 ms、encode1.923 ms、场景准备/上传0.292 ms；GPU、CPU调用及实际展示分别记账。后续用户交互的sequence>64分组不并入对照；所测GUI均movingFrames=0，完整动画性能继续任务38。

资源 `mesh-final/capacity.log`：所测CPU workspace五个Vec容量合17,170,432 B，其中顶点Vec容量262,144×60=15,728,640 B；端点map len21,672、报告entry capacity28,672、key/value每项48 B，实际空桶/控制字节/allocator另计。GPU有效顶点9,158,400 B及grow余量另计。工作组shared数组共约2 KiB；帧图、prefix和query预算保持。两项雾实验均退出：kernel缓存热更新11.456→9.610 ms，但冷建14.988→33.773 ms，点容量65,030,720 B（另有容器/allocator）；源格索引/权重复用10.884→10.752 ms处于波动范围，冷建14.697→15.344 ms。两者8姿态全48,000 texel浮点位及384,000 half字节、零源/恢复一致；源码/原始日志分别留 `kernel-cache-source`、`volume-probe`、`deposit-index-source`、`deposit-probe`。最终volume已恢复本轮前版本，保此前密度/源格缓存，雾RGB更新约11 ms仍是后续成本。

最终 `tests-adopted.log/.exit` 164项lib、bin0通过，含8份shader及1/2/4/8/14/16/32/64容量Naga；`build-{native,raytrace}-adopted.log/.exit` 两份offline/locked构件通过。中间165/166回归覆盖各自实验源，保原日志。两路独立只读审查未发现确定的路径/屏障/栈/mesh失效问题；静态diff、源码hash及tracked/untracked空白检查分层记录。无全仓types/tests、联网或新依赖。

所属surface截图 `capture/surface.ppm/.png` 为1714×1382、seq64/进度512，PNG已读取。对前轮共享scratch串行路径：排除玻璃/Bloom halo `[730,427,1317,901]` 后2,090,510像素差0；玻璃内部 `[860,560,1180,760]` 的64,000像素平均通道绝对差0.07779/255、RMSE0.31351/255、PSNR58.206 dB。全图35,951像素有变化、最大通道差31、平均0.00858/255；变化包括新路径随机排列/归约，保像素原值，未作为全部预算/噪声/能量矩阵或Ref_2外观签收。PPM SHA-256 `26ff499bb748fa9f2cf5d47a62ee6840c667cf53ec4f6327e076785f182d5862`。

窗口链 `baseline → cooperative → lanes32 → final-profile → capture → live-adopted`，旧 `shared-live` 及五个中间实例均在后继新窗映射、核PID/cwd/exe/hash后正常close，六份逐实例exit0/原Node消失/stdio收口见 `close-chain-summary.json` 和各close JSON。最终window1080/PID1045313/manager1045312、exe `live-adopted/native-preview`，SHA-256 `878318ddc697ba47e367ab172daa0197c02fa1f771eaa531a4b5c39e338261ae`；Agent disabled、减少动效冻结，保留供用户交互。最终实例退出、完整键鼠/AA/Ramp/高DPI/512预算/资源峰值/动画和平台继续任务38，参考外观继续39/56。无新素材/字体、系统输入/剪贴板、业务/认证/模型或自动提交。

### 混合渲染：背景光栅化与玻璃局部光追

用户明确批准仅保留玻璃光追。本轮沿任务63调整 `native/raytrace/` 唯一入口：背景曲线/粒子由同一 Scene 直接生成光栅网格；玻璃次级射线继续查询原 BVH 几何与雾，Node/纯模型/F12/退出屏障保持。

- 新 `background.rs`、`background.wgsl` 复用真实位置、尺寸、材质和 opacity，曲线共享 miter 截面及半圆端帽，按深度 premultiplied alpha 合成；几何扩展1物理像素、按真实半径/fwidth保细线和细球覆盖，零透明度退出连接。顶点buffer复用写入，容量不足才grow。球体直视为发光半球近似，玻璃看到的球体保原射线求交。
- 新 `fog_prefix.wgsl` 将现有受光密度场沿正交-Z积成80×50×13 RGBA16F前缀；12区间各2次midpoint，按Beer/albedo得到实际深度L/T后合成。密度和RGB功率源继续独立、雾无自发光，低分辨率前缀/曲线连接/球体覆盖属于背景近似，源到雾阴影、多散射及Ref_2外观继续待验。
- 玻璃ROI由真实primitive XY bounds加2px halo求得；原176 B uniform保持，新增16 B私有binding14传实际索引与origin，binding13读光栅HDR。全屏seed仅拷背景、清guide/ref；ROI才发相机路径，首次直接求真实玻璃SDF，secondary保原Fresnel/GGX/Snell/TIR/Beer/RR与共享N。Scene校验所有背景bounds.max.z严格低于glassback，参数端点/动态姿态回归通过，当前最大粒子Z约.02695，玻璃后表面.145。
- 中心射线miss的边缘像素仍接纳子像素命中；全部N包含miss共同归一，miss复用当前背景像素，避免ROI内二次空间滤波。中心guide用于原降噪/覆层，覆层边界完整矩阵继续任务38。AA关闭保原玻璃相机MC抖动，背景硬覆盖及显示AA切换；此项沿原约定，无擅改玻璃采样模型。
- 全屏背景8路径已退出。旧控件现标“玻璃累积步进”1–16/default8，进度512对应默认64次提交/玻璃4096路径，GL每帧64保持；标题与计时分别标raster、step和background ray budget0。GL关闭/屏外停止累积；几何与雾前缀缓存，每次seed前复用scratch重绘背景，无新采样/背景变化的纯UI帧仅post；动态背景更新保GL EMA，AA开关/Defaults同步使背景缓存失效，纯显示参数保原HDR。
- 新GPU诊断为14 stage/28queries每槽，每stage256 B stride、单buf3584 B，三槽双buf共21,504 B；保默认关闭、实际pending/accept、迟到缺样与未知持资源，无新WAIT/timer/线程。背景HDR借用首级denoise的RGBA16F scratch，执行顺序为raster→seed/ROI读取→composite→denoise覆盖，额外全屏纹理退出，精度保持。416,000 B前缀、60 B/顶点及query另计；帧图恢复120 B/full+24 B/half，4K/1×图像估算1,045,094,400 B可过原1 GiB门，未自动降低分辨率或精度；CPU/driver/旧集/在途/swapchain另计。

限定验证 `/tmp/pion-hybrid-background.XrcwTO/`：最终 `tests-shared-final.log/.exit` 159项lib回归（含8份shader及7容量Naga）、两份 `build-*-shared-final.log/.exit` offline/locked构件通过。初156有1项独占HDR阶段的旧4K内存夹具失败；158快照明确计新增HDR并拒4K，随后共享scratch省掉该纹理，159恢复4K原门且补pass顺序回归，所有中间日志及 `independent-hdr-source/` 保留。修复审查发现的中心miss边缘覆盖，并补动态背景刷新保EMA、AA缓存失效回归。独立审查、静态diff及tracked/untracked空白检查分层，完整键鼠/AA/Ramp/运动/高DPI/资源峰值/平台和最终实例退出继续任务38。

| 本机定向无动画、1714×1382/1×、GL64/4096 | 原全屏路径 | 混合最终 |
| --- | --- | --- |
| 首次静态累积GPU trace加权mean | 120.108 ms | 24.504 ms（64提交，max26.182） |
| 直视背景射线路径预算 | 8/像素 | 0 |
| 光栅背景GPU mean | 无此pass | 0.029 ms（64次seed各一次） |
| 雾前缀GPU时间 | 无此pass | 0.001 ms（仅1次） |
| seed GPU mean | 无此pass | 0.022 ms |

trace区间约减少79.6%；其余GPU pass、实际显示FPS、桌面并发负载/调度抢占及CPU调用分别记账，未据此宣称60FPS。中间独占HDR157快照 `profiled` 25.134 ms、158快照 `live-final` 24.627 ms另存；最终 `shared-live` 无capture请求，故统计排除截图等待。显式 `shared-noglass` fixture为1600×1000，观察到两次实际成功重绘、seq0/GL预算0，trace均unmeasured；首帧光栅.023 ms/前缀.001 ms，第二次仅post，证明所测无GL路径未派发trace，尺寸与GL-on对照分开。

所属surface最终截图 `shared-capture/surface.ppm/.png` 为1714×1382、sequence64/累积进度512，与独占HDR的 `edge-capture` 全PPM字节一致（shared-image-comparison.json），对应PNG均已读取。对上轮全屏路径同条件输出，玻璃内部 `[860,560,1180,760]` 的64,000像素差0；全图因背景覆盖/前缀近似有1,038,441像素变化，平均通道绝对差1.758/255、最大248，保原始差分，不推广为全图等价或Ref_2视觉签收。PPM SHA-256 `0feae3a1e526fa362f47c4c05f542ac2d955977962a316bb7ccb4485ab4c5e66`。

窗口链：旧986核时已exit0、所采Node/stdio已收，本轮未对其发close；本轮1063/PID4115935（157快照）、1064/PID4125304（158缓存修复）、1065/PID4148144（最终截图）、1066/PID4148342（无GL）均在后继新窗映射并核PID/cwd/exe/hash后正常close，exit0/所采Node消失/stdio收口逐实例保存。独占HDR末窗1067/PID4148541/hash `4019b545a66d844a1ce18a6f912f4343234b92f0657522f672fc2b8d6cb89a20` 随后亦正常close，原6秒ticks+1收据保快照；共享scratch的1068/PID4182231（截图）、1069/PID4182405（无GL）依同一身份门正常close，均exit0/Node消失/stdio收口。最终1070/PID4182560/manager4182559/Node4182561，exe `shared-live/native-preview`、SHA-256 `29d71b6c760d05d380cd2e047613214048ad474444442b503d7982ecac84a1d7` 已核，Agent disabled，t0/frozen、512步完成；6秒CPU ticks增量0。源码hash、环境、窗口、退出收据、全部GPU分组与图片差分归同证据根。无新依赖/锁、素材/字体捆绑、系统输入/剪贴板、联网、业务/认证/模型或自动提交。

### GPU 分段诊断与 BVH 栈特化

本轮继续同目标定位剩余卡顿。`gpu_timings.rs` 在显式 diagnostics 且 adapter 支持时请求 `TIMESTAMP_QUERY`；11 个 pass 使用 descriptor timestamp，3 个固定槽各22 queries、2816 B resolve/readback，总16,896 B显式 buffer，query/driver资源另计。提交即登记 map pending，validation及既有poll成功后才accept发布；失败保持真实pending，断通道槽退休并持资源。默认无feature/资源，无新增WAIT、timer、线程或强迫帧；截图请求pending及forced-colors排除，静态完成只flush已收数据，末尾迟到/槽满可缺样，缺pass标unmeasured。

普通 glass-on、1714×1382/1×、动画冻结、AA8/玻璃64、base512/玻璃4096目标下，GPU trace 显著占主导：

| 本机定向分组 | 原64栈 | 按实际深度特化16栈 |
| --- | --- | --- |
| GPU trace mean | 179.780–195.823 ms | 119.469–122.130 ms |
| 其余已启用GPU pass合计 | 约0.15 ms | 约0.15 ms |
| CPU present调用mean | 184.904–199.879 ms | 123.062–125.822 ms |

表中取首次静态累积，64栈已报告63样本的加权均值186.345 ms，16栈64样本为120.108 ms，约减少35.5%；sequence>64的交互后重采样另存，排除于此对照。具体分组与后续观察保原日志；未启用背景blur的三个pass未测。GPU时间为pass时间戳区间，可能包含调度抢占；桌面另有负载及焦点/交互变化，比例仅本机定向对照，GPU活动时间、驱动/合成器等待、真实展示FPS继续分别验收。CPU present等待与trace接近，后续优化集中trace内部，约120 ms的剩余成本仍保任务63。

- 首试parent-pointer无栈通过144回归/两构件，首次静态累积实测trace分组均值969.696–1030.038 ms，明显退步，已撤回相关源码；`stackless-source/`、`stackless/`保失败实验源码、patch、二进制、GPU/CPU日志与正常退出事实。最终48 B节点ABI及min.w/max.w=0恢复。
- 采用原near优先/right tie/strict closest遍历，仅共享常量控制数组与overflow guard；`trace_specialization.rs`从唯一声明生成具体WGSL。Scene先验证深度至多64，再按真实最大深度向上二次幂取容量，当前depth14/cap16；拓扑增长超容量才在原validation scope沿原layout重编译trace。primitive、BVH拓扑、RNG、Fog、真实BSDF及全部采样预算保持；寄存器/私有内存具体占用尚未测量。
- 最终 `tests-specialized.log/.exit` 的144项光追lib回归通过，含六shader及1/2/4/8/16/32/64容量Naga验证；`build-{native,raytrace}-specialized.log/.exit` 两构件offline/locked通过。独立资源生命周期和栈容量/场景采用审查未发现实质问题，静态diff及tracked/untracked空白检查另存；无全仓/types/业务验证。
- 原64与16栈分别按普通glass-on配置取得所属surface的1714×1382 PPM，均sequence64/base512；2,368,748输出RGB像素差0，最大/平均通道差0，PPM同SHA-256 `a46b78fb1950b0addda321d1b05aad3297d53c955be1f832cc66e4c21f85bb46`。PNG已读取，保原外观；该结果限当前SDR输出快照，Ref_2视觉收敛继续待验。最终512/512阶段6秒CPU ticks增量0，空闲后停止主动重绘。
- `profiled` window955/PID3947419、`stackless` window972/PID3966619、`baseline-image` window979/PID3990586、`specialized` window984/PID3999194分别在后继新窗映射及核PID/cwd/exe/hash后正常close，均exit0、所采Node消失及真实stdio收口。最终 `specialized-image` window986/PID4005158/manager4005157/Node4005159保留，exe/cwd/hash与截图已核，t0/frozen、Agent disabled。此前913核时已退出：PID/manager/Node均无、exit0、stdio收口；本轮未向913发关窗。

证据 `/tmp/pion-gpu-pass-probe.drV283/` 保各阶段构件/测试、原始GPU/CPU日志、窗口/观察/身份、逐实例close及截图/差分。64栈诊断wrapper SHA-256 `33e1adb2499dfa60a7b5e9f9c6e64ab5c0ffa2a0d147f0c5023ffa89f02286f5`；退步无栈 `aaacf33768d4dab654c758679fe69e90baea8423dcc38acaaf29b40f2b18aa91`；最终16栈 `15395d5d1b0318b5fabd7abaf31c68e375326d934938c4e3c73084eece54c729`。无新依赖/锁、素材/字体、系统输入/剪贴板、联网、业务/认证/模型或自动提交。最终实例退出、剩余trace优化、完整交互/性能/平台门继续保留。

### 关闭动画对照与 CPU 呈现调用分账

用户要求继续定位并先关闭动画。本轮仅对所属实例设置 `PION_NATIVE_REDUCED_MOTION=1`，保普通默认配置、1714×1382/1×、玻璃开启、AA8、玻璃每像素每帧64及静态512/4096目标；动效实现和用户配置保留。动画时间固定0，仍完成静态采样；交互/拖动继续可重绘和重置历史，达到目标后的空闲与渲染速度分别记账。

新增 `cpu_timings.rs`，由既有显式 diagnostics 启用，默认关闭；只记录普通成功帧的 CPU acquire、场景准备/上传、编码、submit/present 调用、scope pop/poll 与总计，至少每5秒由实际 render 聚合 mean/max。截图、forced-colors、失败帧排除；不增 GPU query、timer、线程或同步等待。该测量直接覆盖调用耗时，未声称 GPU 执行或真实显示帧时间。

证据 `/tmp/pion-animation-off.antvB4/`：139 项相关回归（含六 shader Naga）及两份 offline/locked 构件通过。初始903/PID3873169沿上一轮已复制exe `e3362912cdcf13c224ea9c8ec0e67bf0033006a3aadb78a758476032e0e0cd53` 关闭动画；随后诊断版 window913/PID3884744/manager3884743/Node3884745，exe `profiled/native-preview`，SHA-256 `6b10e4177b624c0c88e04b3aa03a303400e001b2c61cedf99a25e7cd2a0cfca0`，核所属 cwd/exe/hash/window、Agent disabled，并正常关闭903，真实exit0、Node/进程/stdio收口。此前889核时已自行exit0，本轮未向889发关窗。

- 关闭动画后的采样阶段日志均 `movingFrames=0`，viewport与预算相同；场景准备约0.2–1.0ms、编码约1.1–1.4ms，CPU `present_call` 均值约187–200ms、总计约190–203ms。聚合含用户选择、拖动和焦点变化，保原日志分组。
- 对精确所属窗口913单次聚焦后，外部45秒观察中15个采样点保持前台，后续用户切焦点；新增分组的 `present_call` 均值约129–201ms。前后台差异和混合组保留，未当严格连续前台或 GPU FPS 收据。
- 达到512/512后，标题时间仍0，连续6秒进程CPU ticks无增长、单核占比0%，无主动动画重绘。此项证明所测空闲阶段，与静态采样中仍慢的结果分别保留。
- 可用 Nvidia 监控识别RTX5090；整卡瞬时100%负载与本进程单次pmon约15% SM活动为不同口径，桌面另有负载，未据此归因所有GPU开销或推断GPU/present时间。

关闭动画后的采样阶段仍有显著等待，当前CPU瓶颈定位到 present 调用内。实际GPU工作、Vulkan/驱动呈现等待和合成器前后台调度还需 GPU 时间或更窄对照；未修改shader、采样预算或呈现模式。window913保留为无动画对照，最终退出、剩余整体卡顿和完整平台矩阵继续待验。日志、窗口/CPU观察、原env、所属GPU监控行及退出收据归 `profiled/`，本轮未自动提交。

### 运动与雾场 CPU 缓存优化

用户批准优化低帧率。本轮保独立曲线相位/周期、真实粒子关联、玻璃路径、80×50×12 雾格、源格/近场核、浮点精度、AA8 和玻璃64默认路径预算；未通过降低质量换取 CPU 数据。

- `Scene::set_pose` 按真实 motion owner 复用三角运动计算、按对象缓存最终位移，并快速复用相邻同曲线段；仍从 rest 派生，逐 primitive 原公式回归保护粒子继承、显式偏移、裁剪和非有限值语义。
- `GpuFog` 持有 CPU volume、density 快照及有界 scratch。静态密度保持，源变化只更新 RGB；密度重算分解为三轴 f64 Gaussian，源格改稠密格与 active 列表、保持原字典序叠加，光核移除冗余 sqrt 与重复坐标计算。
- 正功率源的真实运动、源尺寸/颜色/亮度/opacity、相关 Ramp/Defaults 触发雾更新；玻璃 F0/粗糙度/边宽/姿态及纯显示调整保现有雾。初始化及场景缓冲重建仍冷建，resize 沿用场景缓冲；未来增加密度编辑时须共同标记 source dirty。
- CPU field 768,000 B；源格 85,701 个 f64 RGB cells 为 2,056,824 B，occupied、active、density 快照与 motion maps 另计；GPU 雾纹理仍 384,000 B。同步源更新和 GPU 完成未知时的所属资源保持继续沿原 owner，未增异步线程或 timer。

限定收据 `/tmp/pion-raytrace-motion-optimized.c8Pkex/`：`tests-final.log/.exit` 的 138 项光追回归通过，含六 shader Naga；`build-{native,raytrace}-final.log/.exit` 两份 offline/locked 构件通过。旧 CPU 基线在 `/tmp/pion-raytrace-motion-cost.rtt73a/`，均为 opt-level=2、预热加5次单项测量，无 GPU/present 时间。

| CPU 阶段中位数 | 原实现 | 本轮 |
| --- | ---: | ---: |
| 姿态与 BVH refit | 2.108 ms | 1.082 ms |
| 每次雾场更新 | 78.083 ms 全量 | 11.111 ms 缓存密度后 RGB 更新 |
| 冷建全场 | 77.840 ms 同进程旧源 | 14.198 ms |
| 仅密度 | 43.250 ms | 3.686 ms |
| 仅光场 | 34.906 ms | 10.585 ms |

旧 `a2b9b299` 的 volume 源码在同一 CPU probe 中独立编译对照：本次完整场景体素最大绝对差为 0，384,000 个 half 上传字节差为 0。此结论覆盖所测场景，不扩展为全部浮点边界的普遍逐 bit 保证；小型独立 reference 核另有误差回归。

`still/surface.png` 是真实 1584×993、seq64/base512、玻璃隐藏、暂停的所属 surface 截图；与前轮 `lit-fog-surface/surface.png` 全图逐像素一致，max/mean 通道差均为 0。静态源码/白名单及图像证据分账，Ref_2 自身外观差距继续保原未验。

本轮二进制 SHA-256 `e3362912cdcf13c224ea9c8ec0e67bf0033006a3aadb78a758476032e0e0cd53`。截图实例 PID3832528/manager3832527；原源对照 live window888/PID3837271/Node3837272 使用保留的 `4f6f5c8f0b12d03dad089b03cab72c84bf1ab8e344db61b1cf7b63db10c24fc7`。新 live window889/PID3837615/manager3837614/Node3837616 核实际 cwd/exe/hash/window，Agent disabled，默认1714×1382/1×、玻璃开启，保留供用户使用。新窗正常后正常 close 两个所属旧实例，均真实 exit0、Node/PID 消失及 manager process/stdout 收口；见 `live/previous-instances-close.json`。此前836核时已exit0，无新关窗动作。

实际 live 日志仍有较低 CPU callback 节奏；记录混入焦点变化、用户选择/拖动与冻结/静态采样，未作为 GPU/present FPS 对比或顺畅签收。GPU trace/体积积分/玻璃路径、呈现等待及总体交互卡顿继续独立定位；CPU 单项约7倍改善与窗口整体流畅度分别记账。当前889最终正常退出、平台/高 DPI、512压力及完整峰值仍待验。本轮性能优化未自动追加提交，已提交的基线为 `a2b9b299`。

### Ref_2：受光雾、叠光与导向面

用户纠正上一轮方法后，停止自发光 Fog/Glow 平面与逐条曲线热点调整。当前雾为独立三维密度，真实粒子球和曲线薄带的当前几何、材质 RGB 辐射及透明度形成光源功率；功率按几何位置三线性分配至确定源格，线性 RGB 叠加，体素保存入射光与密度。零光源时密度仍在，散射光保持零。相交发光曲线的贡献相加后统一积分及曝光，沿主路径与直接光阴影段计算 Beer 衰减。

每束以左右 Bezier 边界形成共享 ruled surface，逐线提取 isoline 再加细纹/漂移；粒子保真实 track Arc。曲线 opacity 与能量独立、跨线及沿线变化，多层薄带前后合成，零 opacity 透过、1 遮挡；真实 BVH、拾取及反射同源。曲线束深度仅约 0.00167，独立 sheet epsilon 避免续行跳过相邻线；粒子继承实际所属曲线的整体位移/拖动，沿轨动画仍采用原 37 秒采样基线。玻璃材质及 Fresnel/GGX/Snell/TIR/Beer 路径保持原范围，本轮对照 fixture 仅隐藏玻璃。

本轮体积为 80×50×12 RGBA16F、额外 384,000 B，源格 0.025、近场支持 0.105、软化 0.006；每段至多 24 次三线性采样，采用无源到雾阴影的局部单次散射近似。薄带面积与角分布、有限格点/边界/步数、透明层上限及主 guide 近似各保限制，完整全局 GI、多次散射、源光阴影及运动/GPU/present/资源峰值继续待验。当前辐射基线：曲线 64，Dust/Sparkle/Defocused 分别 16/140/8，再乘真实采样不透明度或曲线独立覆盖；本体、雾光源与粒子 NEE 共用材质，未加入额外隐藏灯或固定 HDR 反光带。雾密度中心前移至 z=0.04、z 半径 0.055、消光倍率 80；这些是当前开发场景基线，未增加 F12 项。

#### 限定验证与截图

证据根 `/tmp/pion-background-ref2.DUGn8w/`：

- `lit-fog/tests-sheet-depth.log/.exit`：134 项光追回归通过，含六 shader Naga 验证；`lit-fog/ui-tests.log/.exit`：39 项共享纯库回归通过。`build-{native,raytrace}-sheet-depth.log/.exit` 两份 offline/locked 构件通过，wrapper 保原 dormant 业务 dead-code warnings。未运行全仓 types/tests、联网、新依赖、512 玻璃压力、系统输入或剪贴板。
- 初次截图实现遇到 wgpu 30 `get_mapped_range()` 返回 Result 的类型错误，显式处理并保原失败日志；`round1-tests-fixed.log` 后通过。初次体积截图后修正 directly sampled light 缺雾消光、粒子与所属曲线整体位移、透明层深度过大及 sheet 续行精度。
- 自有 surface 在实际提交与 GPU 收口后复制一次至明确的新 PPM，转 PNG；各图均为 1584×993、Bgra8UnormSrgb、真实 seq64/base512、玻璃隐藏、暂停。未读取其他窗口或屏幕、未触剪贴板。`compare.py` 按参考区域及遮罩比较，保长宽比；首次体积比较因输出前缀须直接位于证据根而拒绝，改前缀后成功，未重新截图。
- `round1/surface.png` 为完整 168 曲线/3600 粒子首轮，window803/PID3603728/hash `b8b95235715e57bfb2ca266307762610ba4045b75543cb59d8ab91f807fea5ec`；`round2/surface.png` 为被用户纠正的自发光平面快照，window818/PID3631055/hash `c6afc5ffc9a99b913610ad06eb1c84265e0031cf5c6572eadb980de5e6fafe54`。原第三轮布局源码在用户纠正时尚未构建/截图，未记作独立通过。
- `lit-fog/surface.png` 为首个受光体积快照，PID3716500/hash `50562c7d075bb5219e733946a544191536806f42cf6d8d4ffb5404435be24e7e`；`lit-fog-final/surface.png` 为较高辐射/消光快照，window834/PID3734807/hash `debb0cd6f47bf0eb4b2bdc51256b417cae0fa4d75fa9ab18f329a1da87ef1c6f`。这些仅保各自方法及视觉检查收据。
- 当前 `lit-fog-surface/surface.png` / `lit-fog-surface-comparison-side-by-side.png`：window836、PID3744844、manager3744837、诊断 Node3744845，exe `/tmp/pion-background-ref2.DUGn8w/lit-fog-surface/native-preview`，SHA-256 `4f6f5c8f0b12d03dad089b03cab72c84bf1ab8e344db61b1cf7b63db10c24fc7`；核实际 cwd/exe/hash/window，Agent disabled。日志初始含玻璃 25,105 primitives，对照实际隐藏后 25,104；59 个 Fog 仅为密度源，额外 Glow 平面已移除。
- 新窗成功后核所属旧实例：round1 曾向精确 window803 发正常 close，进程/Node/stdio 正常收口；其余 round2、lit-fog、lit-fog-final 核时已自行 exit0，PID 与 manager/stdio 已收口，本次未向这些已退出实例发关窗。收据见 `previous-instance-close.json` 与 `lit-fog-surface/previous-instances-close.json`。当前836保留，最终退出继续独立验收。

截图已实际读取比较。当前曲线仍偏硬，部分交汇偏白，宽松柔雾层次、主卷浪与暖光凝聚同参考仍有明显差距；实现基础和数学回归通过分别记账，Ref_2 视觉收敛任务保持未完成。精确高 DPI 尺寸不匹配、完整面板交互、动态性能和平台矩阵继续待验。

### 历史背景重建范围

用户选择连同旧组件实现一并移除，从背景开始重建。`native/gpui/src/main.rs` 窗口只挂载 `background::Background`，调色板底色 `0x101d25`，以程序化流线、粒子和辉光构成光潮。旧业务侧栏、文本、按钮、边框和输入 UI 保持移除；新增显式 F12 开发调参浮层，仅预览当前背景。热更新方案暂缓。

旧侧栏、聊天、输入框、工作台、picker、dialog、Markdown、终端绘制及其界面事件 controller 已物理删除。`native/ui/` 保留纯颜色与 RGB 材质数学、通用场景及可选 GPUI 背景绘制；旧按钮、面板、主题投影、装饰和 token 已删除。应用 `theme.rs` 保留主题 ID 与颜色纯数据，后续按背景优先逐项重新设计和接线。

认证、任务、子会话、系统 guard、VT、导航、命令、业务 transport 和 display 纯模型从视图拆出并保留于 lib；Node 后端、协议、SDK/profile 服务、纯探针和已有数据保留。Electron 对照界面及 Node 后端属于本轮范围外。

## 独立 GPU 光追静态样片

用户最终选择先以独立 wgpu 窗口验证发光曲线和玻璃，现有 GPUI/F12 及后端保持原样。固定 GPUI 的公开窗口 API 缺少自定义 GPU 通道，同窗口合成需框架扩展；本轮采用独立生命周期，后端补丁和实验硬件 ray query 保留后续明确选择。

源码新增于 `native/raytrace/`：从五束各取三条原曲线，固定 37 秒、保原节点细节，转为 capsule；加发光球/显式球灯与圆角玻璃。CPU 构建确定性 BVH，GPU shader 处理求交、反射/漫反射/透射/折射、单介质吸收、自发光和球灯直接采样；RGBA32F 历史渐进平均、半分辨率 Gaussian Bloom 与 SDR tone mapping 全程留在 GPU。粗糙反射、球灯遮挡及单介质为明确简化，完整 MIS/焦散/降噪/体积雾与动态重投影另行设计。

独立 Wayland 原型复用既有版本依赖，渲染器、surface 和事件调度归自身；配置完成才初始化 GPU、frame callback 驱动到样本目标，窗口内键盘控制曝光/玻璃/Bloom/暂停，关闭等待本设备已提交工作，完成未知时持有原实例/原生句柄并记录 PID、无自动重试或释放。GPUI 默认入口、业务休眠、Node 退出屏障、原场景和编辑器均保持原范围。新 shader 为独立实现；本轮零新增图片、字体或教程源码。

### 光追样片限定验证

用户明确批准复用缓存离线锁定/构建、少量定向回归及独立窗口预览；全程离线，无依赖安装、SDK/Node、截图或剪贴板操作。

- 新 `Cargo.lock` 离线生成；`cargo build --offline --locked` 通过，`cargo test --offline --locked --lib` 8 项通过，含 ABI/BVH/历史参数预算、微小球灯数值、有界交换链恢复和三个 shader 的 Naga 解析/验证。首次构建缺 `RequestAdapterOptions.apply_limit_buckets`，补版本默认字段后通过，原失败日志保留。
- 首次实例 PID 2134263 在 Vulkan DiscreteGpu 上初始化，因 acquisition `Outdated` 报告失败，退出码 1、PID 消失且 manager 观察 process/stdout 收口。该记录限失败路径。修正版在新提交前对明确 Outdated/Lost 仅允许一次重新配置，并有定向回归；其他状态继续明确报告，完成未知持原实例。
- 修正版 PID 2139145 / niri window 109 已映射，app ID `dev.pion.raytrace-lab`，核所属 PID/cwd/exe/hash 后仅显式聚焦该窗口。标题记录 `256/256 spp submitted`、trace `1714×1382`、比例 1、glass/Bloom on；日志为 Vulkan DiscreteGpu、1944 primitives、普通 GPU shader BVH，硬件 ray query 关闭。提交计数与画质收敛、GPU/present 时间分别记账。
- 原 GPUI PID 1807443 / window 88 保持，旧 Electron 对照窗口亦未操作。新成功预览实例保留供用户目视；未截图，画质/玻璃/噪声、按键/缩放/偏好、高 DPI、真实 GPU/present/长时与成功实例的正常关闭待用户及后续验收。

证据 `/tmp/pion-raytrace.4IybKT/` 保离线 lock、初次/修正版 build/test 的日志与 exit、首次 GUI/manager/instance 及退出；`surface-fixed/` 保修正版副本、GUI/instance、初始/聚焦窗口 metadata 与 source hashes。首次二进制 SHA-256 `3eaab661dea84e5151cec00e2c22e204cb2e27f33b8cc6b548ec65162c47ea78`；修正版 `84ddc566526ece1bc2b71d6512d62f61ca01d1abc5743c959b02174ce81c47cd`。现有历史 GPUI 帧率与构建收据仍归所属快照。

原型保持开发用途，单窗口合成、平台/偏好及最终构件许可/发行继续保门。使用与具体近似见[原型说明](../native/raytrace/README.md)。

### 光追动画与拖动源码

用户追加要求动起来并能拖动元素，本轮复用同一光追任务继续源码实施，既有静态构件和窗口 109 收据保持原 hash。

- 曲线、粒子、球灯按稳定对象 ID 从固定 37 秒姿态作慢速刚体漂移；玻璃自身静止。用户额外 XY 位移与动画从基线一次组合，原 BVH 拓扑 refit、灯按实际 primitive 索引更新，普通帧复用 GPU buffer/纹理。
- 自有 Wayland pointer 按真实 surface/seat/代理拾取，逻辑坐标映射到原正交投影；实际轮廓命中优先，细线邻域容差退而取近者，透明玻璃作为前景可选对象。左拖整条曲线/球/玻璃，松开确认；右键/Esc 取消先退休事务再恢复原位移，空闲 Esc 关闭。位移限实例内，resize、缩放、失焦、隐藏及 seat 失效回滚。
- 活动时钟复用纯 MotionClock；前台播放，Space 暂停后仍可细化采样。拖动冻结到最后提交的姿态，待提交的时间偏差沿恢复时扣除，保原暂停状态；原 GPUI/F12 及后端保持原样。
- 姿态变化清旧历史，动态预览最多四路径/像素/提交；静止每帧一条继续到目标。HDR 平均按路径数加权，ping-pong 与路径数独立，明确保原历史/新几何身份。motion 仅写 CPU 意图并等 frame callback，已有 callback 的额外紧急更新有界。
- 已编写 pose/refit/IDs/拾取遮挡、拖动提交/取消、投影、预算/历史和 callback 合并回归，并修正容差抢选、抓取首帧相位和紧急提交频率。用户随后明确批准现有缓存离线构建、lib/bin 定向回归和新版窗口；先新窗成功再按所属身份替换旧光追预览，原 GPUI 保持原样。

#### 动画与拖动限定收据

- `cargo build --offline --locked` 通过，`cargo test --offline --locked --lib --bin pion-raytrace-lab` 的 lib 15 项及 bin 1 项通过，覆盖新动作模型/姿态/拾取/refit/加权历史及帧合并，并保三 shader Naga 验证。全仓 types/tests、安装、真实业务、截图、剪贴板和 OS 输入注入均未执行。
- 新 PID 2214820 / niri window 110 已映射，manager PID 2214818，trace `1714×1382`、比例 1、Vulkan DiscreteGpu、1944 primitives。首份窗口 metadata 已出现 `live 4 spp/frame`、`t 1.86`、`drag: Glass [anim: frozen]`；后续两次观察 `selected: Glass`、时间固定 `t 7.67`、静态提交 153→155 且失焦。该证据覆盖新设备绘制/真实 pointer 拖动状态、冻结与继续采样；松开确认或取消的具体操作、视觉效果、完整手感与动态 GPU/present 帧时仍由用户反馈与后续实测确认。
- 本轮启动前相关原生窗口列表为空。原静态预览 PID 2139145 已消失，其 `gui.exit=0` 且 manager 记录实际 process/stdout 收口，静态正常退出收据归该原 snapshot；本轮无旧窗口关闭动作、无原 GPUI 操作。新窗口保留供用户操作，正常退出沿该实例继续验收。

证据 `/tmp/pion-raytrace-motion.ygIv2y/` 保 build/test 日志及 exit、`native-preview`、GUI/manager/instance、前后窗口 metadata、`previous-instance-close.json` 与 source hashes。二进制 SHA-256 `2b04dbd39580f698e0a9e142122525c49037e82dfff408650ff42b4b34bb5f97`。新交互、原静态及旧 GPUI 收据各守所属快照，整套偏好/高 DPI/遮挡/错误及长时性能继续保门。

### 光追光晕与细线覆盖优化源码

用户肯定动画/拖拽并提供当前截图，要求继续优化。本轮集中处理亮点外围的规则点阵、辉光泛白及细线动态采样颗粒，场景构图、原 HDR 辐射/材质、动画、拖动与 GPUI 保持。

- 旧 Bloom 每轴九次采样的位置按 sigma 拉开，默认半分辨率 sigma 7 对应约 5.25 texel 的间距，窄亮源经双轴处理产生规则复制。新核逐 texel 对称遍历到 `ceil(3*sigma)`，归一化且保原 clamped 边界；相邻 Gaussian 比值递推，每像素仅初始化两个 exp。默认每轴半径 21/43 次 textureLoad；上限 sigma 128/769 次，运行成本另验。f32 递推舍入及有限支持为明确数值边界。
- Bloom 提取后的正驱动采用 `excess/(1+excess/12)` 肩部，RGB 同比缩放，限制极亮点向外围扩散的驱动；属于辉光分支的艺术性控制，原光追辐射、光源与物理材质保持。
- 动态四路径覆盖四个不同亚像素象限，象限内继续随机抖动；预算一到三保持全像素均匀随机。每条路径仍使用两个 primary 随机数，射线预算、分辨率、BSDF/NEE 和历史均值权重保持。
- 写 Gaussian 连续/对称/归一化/直接 exp 数值比较、二维 impulse 无内洞、高亮肩部及分层覆盖回归，保 Naga 验证；用户随后明确批准同一现有缓存的离线构建、lib/bin 定向回归和新版窗口，成功后按所属身份关闭旧光追预览。旧动画 16 项/窗口 110 及静态 8 项仍分别保原 hash，本轮限定收据如下。

#### 光晕优化限定收据

- `cargo build --offline --locked` 与本 crate lib/bin 定向回归通过：lib 20 项、bin 1 项，含新核与直接 exp 比较、连续 impulse、肩部/色比、2×2 分层及三 shader Naga 验证。CPU 参考数值与 GPU 实际像素分别验收；全仓 types/tests、安装、业务、截图、OS 输入注入与剪贴板均保持原范围。
- 新 PID 2297936 / niri window 141 / manager 2297934 已映射，trace `1714×1382`、比例 1、glass/Bloom on，Vulkan DiscreteGpu/1944 primitives；标题记录场景时间 1.00 与 `256/256 spp submitted` 后冻结。GUI 日志仅正常初始化及一次有界交换链重配，实际视觉、动态噪声、GPU/present/长时及平台仍待验。
- 新窗口正常后核对其 PID/cwd/exe/hash，再核旧 PID 2214820 / window 110 的同组身份，仅发送一次所属 normal close；旧进程消失、exit 0、manager 记录 process/stdout 收口。其收据归动画版原 snapshot；新 141 保留供用户目视，原 GPUI/业务与其他窗口未操作。

证据 `/tmp/pion-raytrace-polish.8QDOGA/` 保 build/test 日志及 exit、独立副本/GUI/instance、前后窗口 metadata、source hashes 和 `previous-instance-close.json`。新二进制 SHA-256 `20c193a5d6c181b88a885b3a8401f015f9cd6e734ad89ea4be8a0e65aa5e92a1`。本轮无截图或自动鼠标操作，最终柔光/高光与细线改进由用户目视反馈，帧率和 GPU 成本继续独立实测。

### 玻璃高亮反射增强源码

> 当前纠正：用户明确拒绝本节旧构件中的程序化反光带，要求真实反射其他场景元素。以下实现/构件收据保原快照；当前源码已移除 `glass_studio`、玻璃专属 miss 加色及关联标志，保留增强 F0/控制、同场景 BVH 反射/折射与实际命中材质发光。新守卫约束真实路径并拒绝专属方向补光，尚未执行新构建/测试/窗口。默认平坦玻璃正面朝相机、元素集中其后，曲面边缘可有真实反射；用户随后明确选择保持原有布局，并批准校正版离线构建、定向回归和新版预览、成功后核身份正常关闭旧预览；现有对象/深度/遮挡保持，本轮获准构件/回归及 window 163 已交付，范围见下。旧 window 153 的反光方案已被用户拒绝，旧进程随后正常退出收据保原 snapshot。

用户认可光晕优化效果，要求玻璃反射高亮、已有反射时提高反射率。当前已有 Schlick/Fresnel 与 IOR 1.5（法向约 4%），多数实际亮源位于玻璃后方，正面反射环境偏暗。

- 在原 64 字节材质 `optical.w` 增法向反射率覆盖：0 沿 IOR 物理推导，正值显式覆盖；玻璃默认 16%，本地 `[`/`]` 每次 ±2 个百分点并限 4%–40%。IOR 1.5、折射方向、全内反射优先与吸收保持；提高反射自然降低同一 Fresnel 分配下的透过份额，此为艺术性增强玻璃模型。
- 原有真实几何反射继续；最近玻璃镜面/折射相互作用后、向相机侧 miss 的路径额外查询两条冷白/暖金 HDR 方向光带。反光带按真实出射方向取值，集中曲面/斜边法线，主背景与无玻璃交互路径的环境保持。属于玻璃关联的程序化反射环境，完整环境 GI/涂层薄膜与微表面留后续。
- 参数仅实例内存；调节先改 CPU 玻璃材质，合并到 render 上传后退休历史。G 开关保留当前 R0，已有动画/拖动、Bloom 肩部、主射线分层与路径预算保持；无新材质 ABI、几何/图像/字体/依赖或额外射线。
- 两个独占实现与两个只读静态审查完成，写默认/边界/非法值/仅所属材质、Fresnel 概率/临界角与 HDR 环境范围回归，用户随后明确批准本轮离线构建、lib/bin 回归与新版预览、成功后按所属身份替换旧光追窗口。此前 21 项与窗口 141 继续保其原 hash，当前限定收据如下。

#### 玻璃反射限定收据

- `cargo build --offline --locked` 及 lib/bin 定向回归通过：lib 24 项、bin 1 项，覆盖 F0 默认/边界/有限值/所属材质、Fresnel 概率及临界角、HDR 环境范围、旧动态/光晕及三 shader Naga。GPU 真像素与具体反射效果继续由窗口目视验收。
- 新 PID 2459831 / niri window 153 / manager 2459829 已映射，trace `1714×1382`、比例 1、Vulkan DiscreteGpu/1944 primitives；初始标题为 `live 4 spp/frame`、`glass on R0 16%`、t 2.52/anim running。正常初始化仅出现一次有界交换链重配，未见新增 GPU validation 日志。参数按键的真实调节/恢复、玻璃高光/通透/噪声和完整 GPU/present/长时仍待反馈。
- 新窗口正常后核新旧 PID/cwd/exe/hash，仅 normal close 旧 PID 2297936 / window 141；旧 PID 消失、exit 0、manager 观察 process/stdout 收口。原 GPUI/业务与其他窗口保持原范围，新 153 保留供用户操作，当前实例正常退出独立跟踪。

证据 `/tmp/pion-raytrace-reflection.QrzAJU/` 保 build/test 日志及 exit、独立副本/GUI/instance、前后窗口 metadata/source hashes 与 `previous-instance-close.json`。新二进制 SHA-256 `6ab46877b36f327ab65097942678d9eae571354ba4ec09699a97e4d0b9292fb1`。本轮全离线、无安装/业务/截图/OS 输入注入/剪贴板；构件和有限进程证据与最终画质性能分账。

#### 保布局真实元素反射校正版收据

- 用户选择保持既有布局，当前源码仅退出玻璃专属环境加色并更新回归；`scene.rs`、`renderer.rs`、`window.rs` 与前版逐文件 SHA-256 相同，原对象、深度、材质调节/拖动及历史管理保持。反射射线继续查询同一真实场景 BVH，命中后取实际元素材质/发光；统一暗背景保留。
- 获准离线 `build --locked`、lib 24/bin 1 定向回归通过，包含替换后的真实路径守卫、Fresnel/临界角及三 shader Naga；未以源码守卫替代实际像素/视觉验收。
- 新 PID 2552838 / window 163 / manager 2552836 已映射，trace `1714×1382`/1×、Vulkan DiscreteGpu/1944 primitives、glass R0 16%。标题 t 0.67、失焦冻结、256/256 spp 已提交；正常初始化及一次有界交换链重配。源码布局保持与镜面可见覆盖、手感/噪声/性能各自验收。
- 启动前旧预览窗口列表已空；核旧 PID 2459831 消失、其 exit 0/manager process/stdout 收口，旧 153 已此前正常退出。本轮未发送关窗动作，原 GPUI/业务及其他窗口未操作；新 163 保留，正常退出后续独立核验。

证据 `/tmp/pion-raytrace-real-reflection.3cCCyO/` 保构建/回归、GUI/instance/source hashes、前后窗口、布局哈希等价及旧实例收口。新二进制 SHA-256 `7aece22198326713d6234801e221d08cb65660b3fcc415572b958921d258e1b3`。本轮无联网安装、截图/输入注入/剪贴板、几何重排或新增反光源。

### 粒子自发光与照明同源

用户要求粒子自身发光，额外独立亮球退出。当前源码删除原三球灯实体/材质与 Light 标签；保留原抽样粒子的稳定 ID、位置/Z、半径、颜色及 `3×sample.opacity` 物体发光。实际发光粒子本体直接登记到 BVH 重排后的发射体采样表，`GpuLight` 仅复制同一 primitive 的位置/半径和材质 emission；直视、玻璃/镜面反射、Bloom 与照明沿同一发光数据，运动/拖动从原对象 refit 并同步采样记录。

直接照明继续按球面真实立体角/遮挡命中做采样，无独立点源或重复几何。修正近距离 `distance² <= radius² + EPS` 的排除空档，直接采样与上一步漫反射命中的去重共用外部/有效半径判断；当前路径原点即所属直接采样的偏移起点，内部或过小球继续保路径命中发光，主光线及镜面/折射发光保留。现有纯外部散射布局保持；介质内漫反射直接采样的吸收沿单介质/穿玻璃余项跟踪。

两个独占实现与两个只读审查完成；补粒子来源/全部球体身份、采样表一一映射/真实材质、原对象位移同步和近距离去重/回退回归。用户随后明确批准本轮离线构建、定向回归及新预览、成功后核身份正常关闭旧光追，实际限定收据见下；原真实反射校正版 163/25 项继续保原 hash。移除原强亮球后实际照明/反射可能变暗，粒子原有发光量保留，亮度与噪声待目视，无全局亮度补偿。

#### 自发光粒子限定收据

- 现有缓存全离线锁定构建及定向回归通过：lib 27/bin 1，覆盖同源粒子基线/实际发射体映射与位移、真实球面采样及近距离去重/回退，保原三 shader Naga、F0/反射/光晕/交互回归。按当前默认场景采样，零发光的显式 fixture、实际指针/G 后完整 GPU 采用继续沿矩阵验收。
- 新 PID 2639847 / window 177 / manager 2639844 已映射，Vulkan DiscreteGpu / **1941 primitives**、trace `1714×1382`/1×。初始标题 live 4 spp/frame、R0 16%、t 2.63/anim running；日志仅正常初始化及一次有界交换链重配。原三灯实体退出与抽样粒子本体同源已有源码/回归证据，实际视觉/照明强度与噪声继续目视/性能验收。
- 新窗正常后核新旧 PID/cwd/exe/hash，仅 normal close 旧 PID 2552838 / window 163；旧 PID 消失、exit 0、manager 记录实际 process/stdout 收口。新 177 保留供用户观察，正常退出待后续独立核验；GPUI/业务/其他窗口未操作。

证据 `/tmp/pion-raytrace-particle-emission.tLDSz2/` 保 build/test/GUI 日志和 exit、instance/source hashes、前后窗口及 `previous-instance-close.json`。新二进制 SHA-256 `cdfc6a71b1e0c7802c6488ba80553126b8289cb996fb9f1b9d3c8c0a176a0247`。本轮无联网安装、截图、输入注入、剪贴板或全局曝光补偿。

### 真实反光增强与展宽源码

用户指出当前反光细弱，要求更强、更粗。保原场景几何/布局和粒子自身 emission/采样同源，提高玻璃默认 F0 从 0.16 到 0.36，范围仍 0.04–0.40；启用反射侧 GGX VNDF，玻璃 `base.w` 默认 0.12、范围 0–0.35，按 `alpha=roughness²` 采样真实反射方向，仍查询同一 BVH 与实际元素材质。无新光源、反射专用几何、方向环境或全局曝光/Bloom 增益。

- 可见法线采用拉伸视向/圆盘构造，非相关 Smith `G2/G1(V)=G1(L)` 有界于 0–1；宏观 Fresnel 保原反射/透射概率，反射权重收能，半球下方样本终止且不回退尖峰。零粗糙度在额外随机数之前保原镜面；透射、IOR/吸收及 TIR 的光滑完整反射保持，这是反射粗糙化/清晰透射组合，完整粗糙介质仍独立。
- `[`/`]` 调 R0；物理 `,`/`.` 每次 ±0.02 调反射粗糙度，标题显示两项。复用所属 `materials_dirty`/COPY_DST，在 render 上传后清旧历史，G 关/开保缓存；几何/拖动/时钟/路径预算与纹理保持，材质 ABI 不变。
- 两个独占实现及两个只读静态审查完成，补玻璃默认/边界/非法值/仅所属材质、镜面极限/角域展开/权重/半球与真实路径回归，保既有三 shader Naga。用户随后明确持续授权同目标光追视觉迭代直接离线构建、相关回归和更新所属窗口；本轮构件/回归及新窗收据见下，后续同范围执行沿此授权。原粒子同源 177/28 项保原 hash。
- 展宽会重新分配反射能量，峰值与总亮度分账；实际光带粗细/强弱、清晰度与动态噪声待目视。近掠射/极小正粗糙度、独立 PDF 统计、参数/G 的完整真实 GPU 采用及性能/平台沿矩阵继续。

#### 更强/更宽反光限定收据

- 现有缓存离线 locked 构建及定向回归通过：lib 29/bin 1，含玻璃默认/有限边界/仅所属材质、VNDF 镜面极限/角域/单位方向/有界权重/半球，保三 shader Naga 和粒子同源/真实反射/近距离去重等。CPU 镜像与源码守卫限其验证范围，独立 PDF 分布与真实像素继续分层。
- 新 PID 2671506 / window 194 / manager 2671498 已映射，Vulkan DiscreteGpu/1941 primitives、trace `1714×1382`/1×，标题 `R0 36% rough 12%`、t 1.93、`drag: Glass [anim: frozen]`、5/256 spp；仅证明所属实例真实呈现对应参数/交互状态，具体拖放和参数矩阵未据此全签。GUI 日志为正常初始化及一次有界交换链重配。
- 新窗正常后核新旧 PID/cwd/exe/hash，仅 normal close 旧 PID 2639847 / window 177；旧 PID 消失、exit 0，manager 观察实际 process/stdout 收口。新 194 保留，正常退出与反光强弱/宽度/噪声待后续验收，原 GPUI/业务/其他窗口未操作。

证据 `/tmp/pion-raytrace-rough-reflection.RYzJB8/` 保构建/回归/GUI、instance/source hashes、前后窗口和旧实例正常关闭；二进制 SHA-256 `670740052adf5945b78956fc90553af44610d67f6784fd43238922a65daf041a`。本轮无新依赖/联网安装、截图/输入注入/剪贴板，持续许可限既述光追视觉迭代范围。

### 动态噪声与采样历史修复

用户连续反馈：松开玻璃后采样难收敛，按住冻结时可改善，图示玻璃内大量噪点。两次只读审计确认原连续 pose 每帧清样本到 0、只留 4 spp，种子又使用该计数重复；拖动冻结后才进入静态累积。保动画与原场景/粒子同源/F0/rough/真实 BVH，新增如下当前源码。

- 每个实际 trace 提交推进独立 u32 序列并散列像素种子，计数重开与 resolve-only 均不重用/推进错误序列；四路径原 2×2 覆盖保持。动态连续 pose 改为当前几何追踪＋有限颜色历史，有效权重上限 64、80 ms/0.75 像素预算衰减，间隔 >250 ms、运动 ≥0.75px 或非法值重开。最大位移在原 set_pose 无分配循环内按实际旧/新 XY 度量，材质/拖动/回滚/R/G/N/尺寸与动态⇄静态切换硬清。Window 的 needs_frame 包含模式转换，达到静态上限后失焦/恢复仍执行所属转换；静态模式保逐像素真实路径权重精确平均。
- 额外确定性像素中心主射线写 ID/深度/朝向相机法线 guide，按同主表面/深度/法线拒旧。相同玻璃 ID 不验证次级反射源或遮挡；动态历史是有偏短时近似，含噪声底、时延/残影，完整镜面重投影与独立镜面遮挡验收保后续。
- 玻璃主表面像素做两级 3×3 à-trous（步长 1/2），同 ID/深度/法线守边，非玻璃主像素直接拷贝；玻璃里的反射/透射及边缘亚像素成分可能软化。空间输出独立，仅供 Bloom/显示，原 HDR/alpha 有效权重保持，N 默认 on 可与 raw 对照。无外部降噪依赖、CPU 像素读回或虚拟光源，原动作/时钟/退出屏障保持。
- Uniform 由 64 扩 96 字节，CPU/WGSL/绑定同步；新增两张 guide、两张滤波 RGBA32F，单套离屏纹理估算为每全分辨率像素 96B＋每半分辨率像素 24B，限 1 GiB，旧集/在途引用/swapchain 等另计，非总 GPU 峰值证明。纹理与 bindgroup 常驻并随原 frame resources 生命周期持有。
- 两实现、两只读审查完成；审查指出并修正 WGSL 保留名及坏历史恢复后的逐像素计数，新增动态失效/模式切换/真实运动、序列与静态上限分离、时域/空间回归与四 shader Naga。当前源码/静态阶段及本轮持续许可内构件/回归/预览均已完成，限定收据见下；原 194/30 项继续保原 hash。

#### 动态降噪限定收据

- 现有缓存离线 locked build 与 lib 37/bin 1 定向回归通过，含历史策略动静切换/真实位移/非法与长间隔、独立序列与静态上限、逐像素坏历史恢复、空间守边/常量、扩展资源预算/Uniform ABI及四 shader Naga；保原 GGX/粒子同源/真实 BVH 等。源码/CPU 镜像并未覆盖真实动态镜面重投影或图像噪声统计。
- 新 PID 2726521 / window 219 / manager 2726519 已映射，Vulkan DiscreteGpu/1941 primitives、trace `1714×1382`/1×。初始标题 denoise spatial、R0 36%/rough 12%、t 1.49/drag Glass/frozen、4/256 spp，后续只读 metadata t 38.19、selected Glass/失焦冻结、89→90→91 spp；证明当前降噪构件/采样与原交互状态接通，动态 EMA/序列的实际标题序列未在本轮捕获，视觉变化/拖影/N 对照由用户继续反馈。GUI 日志为正常初始化及一次有界交换链重配，未见新增 validation 错误。
- 本轮替换核验时旧 194 已由此前实际流程退出，原 PID 2671506 消失、exit 0/manager process/stdout 收口；本轮未发送关窗动作。新 219 保留，正常退出后续独立核验；原 GPUI/业务及其他窗口保持原范围。

证据 `/tmp/pion-raytrace-denoise.KMdyIo/` 保存构建/回归、GUI/instance/source hashes、前后窗口/三次只读观测及旧实例收口。新二进制 SHA-256 `35ad08515da79386b3a8879b6579030994ce59ef9b89d48b54de2fb9590a923a`。全离线、无安装/截图/输入注入/剪贴板；动态近似/静态准确历史、呈现状态/实际噪声与 GPU/present 性能各自记账。

### 玻璃增采样与弱反射贡献清理

用户希望进一步降噪/增加采样，并直接舍弃低于阈值的采样。本轮保既有滤波半径/时间与位移门，优先增加真实路径数及分层反射选择，避免仅靠扩大模糊范围。

- 基准 batch 固定最多 4，静态 base 目标 256→512。中心确定性主射线 guide 命中玻璃后按倍率 ×1/2/4/8（默认 ×4）追踪，默认玻璃动态 4→16 spp/frame，静态中心玻璃目标 2048；原非玻璃区域仍按 base 预算。partial batch 的 4/6/8/12/16/24/32 子格完整覆盖像素，1–3 全域随机，像素 alpha 保存真实路径权重，宿主只调度/统计 base，标题明确中心玻璃预算/目标与 G inactive。N 关闭且倍率 >1 时仍取中心 guide 作确定预算。
- 首碰撞的非 TIR Fresnel 选择采用每 pixel/实际 trace 序列派生的随机 phase 加 i/budget 循环分层，后续玻璃交互保原随机选择；全内反射、GGX/Smith/IOR/吸收/NEE/粒子材质保持。相位边缘化仍均匀、减少首层反射数量波动，未凭此宣称无噪或完整 BSDF 重要性采样。
- 仅实际首射线先命中玻璃并经历其反射/TIR后的路径段累积独立反射 radiance；末尾线性 Rec.709 亮度 <cutoff 时记零，常规直视自发光/纯透射保原。默认 cutoff 0.02，范围 0–0.5、步 0.005；0/T off 旁路，其余 RGB 原比例保留，零贡献仍在整批分母/历史权重，无重采样/有条件归一/节省求交承诺。该功能主动压暗/删弱反光，暗部与微弱反光丢失需目视。
- J/K 调倍率，物理 `;`/`'` 调阈值，T 独立开关并保值；N 只控制原时域/空间降噪。相关变更清历史，G 保 quality 缓存，标题显示 cut on 0.000 或 off(saved)，参数仅窗口内存。动态历史 cap 64→128，80ms/.75px/250ms门保持；空间两 pass 与纹理预算保持。Uniform 96→112，quality lane 保存倍率与 active cutoff，CPU/四 shader/绑定同步，材质 ABI 保原。
- 两独占实现及首层分层追加实现完成，宿主与最终 shader 分别只读审查；已写格子/分母/阈值/反射子段/分支旋转/配置边界回归并保四 shader Naga。当前源码/静态及持续许可内构件/回归/窗口均已完成，限定收据如下；旧 219/38 项保原 hash，实际帧时/噪声/细节/暗部阈值效果继续验收。

#### 增采样/阈值限定收据

- 现有缓存全离线 locked build 和定向回归通过：lib 42/bin 1，含倍率/阈值/开关/finite边界、完整像素子格、首层随机相位分层、反射剔除与完整分母/常规贡献隔离、历史及 Uniform112/四shader Naga，保原粒子/真实反射等。CPU镜像与source guards各按其范围记账，真实路径图像误差和键盘完整矩阵继续验收。
- 新 PID 2778051 / window 262 / manager 2778049 已映射，Vulkan DiscreteGpu/1941 primitives、trace `1714×1382`/1×。初始元数据 `512 / 512 base spp, center-glass target 2048 spp (4x)`、denoise spatial、cut on 0.020、R0 36%/rough12%、t0.13/失焦 frozen；证明参数/基准采样提交与当前构件接通，GPU每像素有效计数未读回。日志为正常初始化和一次有界交换链重配。
- 替换核验时旧 219 已此前正常退出：原 PID 2726521 消失，exit 0/manager process stdout 收口；本轮未发送关窗动作。新 262 保留供用户调采样和阈值，正常退出/实际噪声及暗部取舍待后续独立核验；GPUI/业务与其他窗口未操作。

证据 `/tmp/pion-raytrace-sample-cutoff.iVJF0H/` 保构建/回归/GUI日志、instance/source hashes、前后窗口及旧实例收口。新二进制 SHA-256 `9c83ef8617a6b5950e61674c5e0949bbf3ee8dc1b8c4582afb92d66fbb074a31`。无新纹理/依赖、联网安装/截图/输入注入/剪贴板，质量增加的 GPU/present 成本与空间/时域副作用仍独立实测。

### 玻璃轮廓柔化与窄贴边曲面

用户指出玻璃拐角生硬、弯曲部分过宽且离边缘远。当前源码保原中心 `[.30,.02,.22]` 与外半尺寸 `[.16,.12,.075]`，独立 XY 外角半径从 .045 增至 .070，front/side 过渡宽度从原耦合 .045 收至 .012，中间平面扩大，轮廓更圆润、弯曲集中外缘。

- primitive kind2 保原 48 字节，`a.w` 现为 XY 轮廓圆角 Rc、`b.w` 为独立边缘宽度 Re；校验 `Rc≤min(hx,hy)`、`Re≤min(Rc,hz)`，允许轮廓角大于深度。圆角矩形 signed outerXY 加 Re 后与 `abs(z)-(hz-Re)` 组成 L4 正部剖面。该场为保守 1-Lipschitz 有符号距离界，零面是真实几何；L4 面侧端部曲率渐入，XY 圆弧轮廓自身的全局 G2 独立。
- 旧按 `abs(field)<1e-4` 接纳在 L4 侧轮廓切触时会提前到 z≈.0681，而真实局部首触为 z=.063；已退出该玻璃命中条件。主视线及其他严格竖直射线用解析 front 深度，其他射线保原外包区间，稳定隐式 `(major²-Re²)*(major²+Re²)+minor⁴` 判断内外；内部出口或外部内点先括根，未括定时最多24轮三分找非正点，再最多32次二分到浮点停滞。法线仍取真实距离界六点梯度，球/胶囊和全局 EPS 保原。一般斜向单点相切/极窄区间与 f32 保有限 miss 范围，未声称完整精确相切矩阵。
- CPU `scene::glass_shape::projected` 与解析 front 同式，稳定处理直边与 `1-t⁴` 端点；Scene.pick 沿真实轮廓/深度保实际优先，pose/rest 保独立 Rc/Re，BVH 外包仍原尺寸。其余材质、粒子同源、采样/cut/滤波及对象布局保持。测试参考 distance 限 cfg(test)，运行模块只持纯投影/参数。
- 两实现、两静态审查及精度修正/复核完成；补中面平整至窄边、轮廓角、validate独立半径、拾取/前景竞争/pose保形、内外射线、侧切触/近外miss/斜射与紧邻limit、法线端部和四shader Naga。CPU 局部根流程已与实际循环/阈值/法线差分对齐，源码守卫与纯模拟仍保其证据层。本轮构件/回归/新预览已沿持续许可完成，限定收据如下；旧 262/43项保原 hash。

#### 柔角窄边玻璃限定收据

- 离线 locked build 及 lib 47/bin 1 定向回归通过：独立轮廓/边缘宽度、前表面/flat域、验证/拾取/实际优先/pose形状、内外/限距/侧切触/斜向根与法线，保四shader Naga和原quality/粒子/EMA等。构建日志无新增 warning；一般斜向单点相切及极窄区间保已述 f32/迭代范围。
- 新 PID 2844890 / window 330 / manager 2844887 已映射，Vulkan DiscreteGpu/1941 primitives、trace `1714×1382`/1×。初始标题 `live 4 base spp/frame, center-glass budget 16 spp/frame, seq 163`、denoise temporal+spatial、t2.36/anim running，R0 36%/rough12%、cut on.020；当前快照有真实动态路径配置/提交序列状态，未据此冒称 GPU/present 帧时或每像素历史有效权重。
- 后续只读窗口元数据为 t33.61、selected Glass/失焦 frozen、112→116 base spp、cut off(saved.020)、denoise spatial，保当前实例真实参数/静态采样状态事实，具体按键/完整交互矩阵不外推。GUI日志为正常初始化及一次有界交换链重配。
- 新窗核验时旧262启动前已为空，原PID2778051消失、exit0/manager真实 process/stdout 收口；本轮未发送关窗动作。新330保留，柔角/窄边/光学视觉、性能与正常退出后续独立验收；原GPUI/业务/其他窗口未操作。

证据 `/tmp/pion-raytrace-soft-glass.K1NjX0/` 保构建/回归/GUI日志、instance/source hashes、前后窗口及两次只读元数据、旧实例收口。新二进制 SHA-256 `d6660db8eece52542990c60bb60c60a574079368717a415c868d724d26569eae`。无新依赖/纹理、联网安装/截图/输入注入/剪贴板；形状方程/CPU镜像与实际视觉、资源峰值/呈现性能保持分层。

## 通用元素与场景重构

用户随后批准先建立基础元素与场景主类，主代理继续独立完成源码拆分。场景拆分初轮限源码、回归编写及静态复核；后续用户批准的启动修复构建/定向回归/本机窗口收据单列于下方。旧 GPU/帧节奏、截图与关闭收据继续限定原 hash。

- `BackgroundScene` 持有设计尺寸、底色、稳定材质表、效果分组及缓存，`frame(seconds)` 接收宿主时间。
- `Appearance` 共享 RGB、覆盖、发光、柔化和亮芯参数；覆盖与发光独立，关闭发光保留曲线/粒子本体与雾覆盖。图层 opacity 为逐图元乘数。
- `CurveLayer` / `CurveTrack` 缓存几何、宽度剖面、法线及弧长；`ParticleSystem` 支持共享轨道和独立速度运动、循环寿命、闪烁及离焦。轨道通过不可变 Arc 实对象共享，重排图层保持粒子绑定。
- `FogLayer` 提供二维柔光团，`FogCloud` 按显式 seed、数量及噪声尺度一次构造云团；真实三维密度场与体积 shader 另行设计。`GlowSource` 独立管理光晕、亮芯与星芒。
- `TidalPreset` 只构造通用场景。`scene_background` / `SceneRenderer` 只消费场景，材质数量沿场景表建立，初版采用 soft shadow → bloom → detail 合成阶段；当前基础柔光采用 soft shadow → detail，启用光能叠加后追加局部高亮，并复用 GPUI 路径合批；剔除余量按实际光带范围计算。
- 宿主持有常驻 `Arc<BackgroundScene>`，保原时钟、可见性、偏好、诊断与双关闭屏障。无新增依赖、shader、图片、UI 控件或业务启动。

文件职责、组合示例与参数范围见 [库说明](../native/ui/README.md)；`examples/scene.rs` 为独立于光潮的纯组合样例。新增覆盖/发光分离、轨道身份与自定义组合回归，原光潮确定性、有限几何、循环与视口回归已迁移，后续定向运行见下方收据。

## 逐曲线参数与贝塞尔导轨编辑

用户要求增加曲线饱和度，以及在 F12 对每条曲线独立调节并参考 Blender 使用贝塞尔操纵杆。本轮已获用户明确许可，集中完成现有缓存离线构建、背景定向回归及新版窗口启动。源码、进程事实和待用户确认的交互分层记账，既有性能及视觉收据继续守原快照。

- 全局曲线饱和度为第 27 项参数，默认 1、范围 0–2；在原 sRGB 线性亮度灰轴调整后编码，0 为灰度、1 精确原色。单线页签提供稳定窗口内 ID/画布拾取/列表及前后导航，八项局部倍率覆盖不透明度、饱和度、亮度、宽度、辉光范围、明暗对比/密度和首尾渐暗。全局×局部饱和度从原材质一次求值并去重，粒子/灯/雾颜色保持原共享来源；默认沿原材质和轨道 Arc。
- 库新增纯 `BezierSpline/BezierKnot/BezierPart/HandleMode`，支持自由、对齐、直线和自动柄；`CurveTrack` 保存可选导轨并暴露节点/保元数据的位置重建。光潮将原 SPINES 经相同仿射变换附到轨道，保原 128 段、细纹和漂移；几何编辑按原节点加“新导轨−参照导轨”差值，仅重建所属 track，粒子沿真实 Arc 跟随。该模型为主形导轨变形，完整 Blender 与纯曲线拓扑编辑留后续范围。
- F12 复用 27 个全局及一组 8 个局部 Slider Entity，切换参数页/曲线保局部状态。拖拽 Started/Ended 形成单条局部历史，键盘步进独立记账，Ctrl+Z/Ctrl+Shift+Z 与按钮撤销/重做；全局参数保持原调节方式。取消先清所属 Slider 槽，再回滚事务，迟到 Ended 沿原槽守；实际粒子映射只为已编辑轨道建立。
- “编辑几何”冻结宿主预览时钟、保 `parameters.paused`；锚点/手柄左拖，G 模态移动、X/Y 锁轴、Shift 精调、Ctrl 吸附、Enter/左键确认及右键/Esc 取消。G 等几何快捷键限背景精确焦点；活动模态先消费确认/取消点击。端点未使用柄省略；画布切线或跨线撤销后补有效锚点。隐藏、失活、变尺寸、Tab 焦点导航、收起及切换到全局页取消活动事务，完成编辑仍在本窗口保留，重启恢复默认。
- 原构图、规模、Shadow-only 性能适配、业务休眠与双退出屏障保留；无新增依赖、素材、shader、配置 IO 或业务。源码回归覆盖入口/归属/取消/材质/导轨与粒子，纯模型用例覆盖饱和度、柄约束/原子修改、节点元数据/Arc/历史及输入数学。静态审查指出的选线后 G 缺省锚点已补并加守卫；限定运行结果如下，完整键鼠/偏好/高 DPI/性能与最终视觉仍独立验收。

### 本轮限定验证

- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；同 manifest 的 UI lib 49 项、host `background` 定向 9 项及六份背景源码 Node 回归 19 项通过。库与模型覆盖饱和度/材质隔离、四种手柄、原子修改、导轨/节点元数据/粒子身份、局部历史及轴锁/吸附数学；最终 Tab 收口调整后重新构建并通过 host 9 项和源码 19 项。库源码保持该 49 项所属 snapshot，全量 tests/types、联网和安装均暂停。
- 默认基础预设的三尺寸/两个时刻继续通过原几何预算；导轨附加保原采样数量。尚无编辑模式与全参数组合的性能签收。中间候选默认入口在 3440×1440、scale 1、active 的短时 Root render 约 36.9–40.1 Hz，仅该候选回调数据；最终候选的 inactive/尺寸变化日志分别保源，GPU/present 时间另测。
- 最终 native PID 1807443 / niri window 88、launcher 1807434 保留，诊断 sidecar 握手、Agent disabled。本轮启动前旧原生窗口列表为空；中间新功能窗口 87 / PID 1786204 在最终新窗口正常后，核原 PID/cwd/exe/hash 经正常 close 收尾，launcher exit 0、原 native/sidecar PID 消失且 process exit/stdout close 正面记录完整。本轮仅关闭自有中间实例。
- 采用本机窗口交付并等待用户交互反馈；本轮未截图，沿上轮精确窗口捕获协议缺失的边界，未使用全屏几何或剪贴板替代。F12 实际开合、两页签/单线选择、局部参数、操纵杆/G/精调/吸附/取消与一拖一撤销的真交互仍待确认；复杂焦点、IME、高 DPI、偏好、长时及平台矩阵保待验。

证据 `/tmp/pion-curve-editor.T8dYNY/` 保 `build/ui-tests/host-tests/source-tests` 和 `final-build/final-host-tests/final-source-tests` 日志/exit、中间 GUI/实例/hash；最终 `/tmp/pion-curve-editor-final.1Pp7pu/` 保 `native-preview`、`gui.log/instance.json/window-current.json/hashes.txt` 及 `previous-instance-close.json`。中间二进制 SHA-256 `f13affaa15a9a20f035f00e7aa711a29ed2dec85cdf5cf123ee4280950c64109`；最终 `d8095f051fec3dc093ed569067d7c7e34728510a5e058dca3d00a2852434600c`。最终宿主 `background.rs` `06c38b23684d6419e3ee2ef015118d4a43b35d398f3bc7b346ad6ff65f2e06d3`，模型 `b1bc68548aca0b2d92ce5ed7556b0510c4b7b0706f9547874a3a67b15f88a3bf`，gizmo `b1831e86b01ba076a3b976a27d5dcd778afa2b8748118a675f4356717ee83a95`；其余见最终 hashes。源码未提交、未推送。

## 背景性能优化

用户要求解决卡顿，并明确批准本轮现有缓存离线构建、少量背景回归、前后窗口分段采样与所属截图。主代理集中运行；子任务分别调研固定 GPUI 公共接口/CPU 热点、实现宿主计时/纯计算优化、编写回归及独立静态审查。业务、联网、安装、全量 tests/types 与发布保持原门。

### 源码与适配边界

- `scene_background_traced` 的可选 `SceneTrace` 只发十个阶段标签；`SceneCosts` 及真实时钟、窗口状态和约 2 秒/240 样本聚合均归宿主。prepare 另分 material/environment/curve/merge/particle/field，三个提交阶段与 Root cadence 分账；隐藏、暂停、视口/缩放/active 切换与乱序样本各自重置。统计为 CPU wall time，GPUI 后续 renderer、driver/wait 与 GPU/present 保独立范围。
- 基线显示主要开销在逐个 Shadow 进入 `BoundsTree`。基础柔光和末尾高亮各用一个 `ordered_soft_pass`，仅提交 Shadow，同类稳定源序直接进固定 GPUI 实例批次；detail Path 保原逐项排序。固定 WGPU 的 same-order Path 中间纹理会重复合成重叠区域，本轮保留其原 order 路线。
- 此 Shadow 窄适配依赖固定 GPUI 0.3.10 的稳定 sort/instance 实现；`paint_layer` 的公开 non-overlap 契约仍在，通用重叠层能力与跨平台另验。旧空间排序以 source bounds 为依据，模糊尾部的实际重叠较广，改用明确源序后局部 Alpha 可有差异；像素等价及最终视觉继续验收。纯 `Scene` 回归只证明 CPU 分批、源序、Path 独立 order、末尾覆盖与 replay。
- compactor 每组 Vec 改为一个共享 next 索引链，加相邻 key 缓存、entry 和线性预留；原 f64 矩与回退顺序由逐字段 bits 回归守住。`SoftGlow` 为纯值 Clone/Copy。光能场用 f64 Gaussian 轴递推、源级颜色 clamp 与行 slice，保原方程/网格/有限支持/加和顺序；浮点舍入与逐点 exp 参考比较，定向 cell 容差 `1e-6*(1+abs(reference))`，高亮颜色/alpha 容差 `1e-5`。
- 保原 168 曲线、3600 粒子、128 段、RGB 材质/内建软影 shader、26 项 F12 与默认视觉参数。无新增依赖、自定义 shader、图片或字体；GPU 常驻轨道/顶点与专用粒子管线仍为后续方向。

### 本机定向结果

同为 3440×1440、scale 1、active 的默认入口短时样本：

| 记录 | 基线 | 优化后 |
| --- | --- | --- |
| CPU prepare 均值 | 约 23 ms | 约 14.6–15.0 ms |
| CPU Shadow 提交均值 | 约 99–106 ms | 约 1.6 ms |
| CPU detail 提交均值 | 约 1.2 ms | 约 1.0 ms |
| Root render cadence | 约 7.1–7.5 Hz | 约 36–39 Hz |

这些是所属窗口回调和 CPU 提交样本，保真实 GPU/present、冻结同一时刻的像素 A/B 与长时矩阵待验。窗口/active 曾变化，inactive、变尺寸与截图过程样本分别保源，表中仅取指定 active 视口；中间仅批次/索引链快照约 30–34 Hz，单独保 hash。原约 6/17 Hz 等历史结果继续守各自快照。

- 最终 `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；同 manifest 的 UI lib 43 项、host background 4 项及 gpu_diagnostics 2 项通过；五份背景/控件/叠加/明暗/性能源码 Node 回归 15 项通过。覆盖弱源精确顺序与饱和回退、Gaussian 递推误差、GPUI Scene 分批/replay 和宿主诊断状态。原几何预算继续通过；未执行全量 tests/types。
- 中间构建曾因索引链假设 `SoftGlow: Copy` 失败，补纯值 Clone/Copy 后通过；源码守卫曾在提前出现的 cfg(test) helper 截断生产源码，五项失败，helper 移入测试模块并调整对应入口守卫后 15 项通过。原失败日志保留，非新增后端/GUI 故障。
- 最终 native PID 708320 / window 84、launcher 708312 保留，Agent disabled、诊断 sidecar 握手正常。基线 window 78 / PID 648308 与中间 window 82 / PID 678050 分别在后继新窗正常后核原 PID/cwd/exe/hash，经正常 close 收尾；两次 launcher exit 0、全部所属 PID 消失、sidecar process exit 与 stdout close 均有正面记录。启动前旧曲线窗口已不存在，本轮仅关闭自有两个采样实例。
- **本轮有效新截图为空，最终目视保持待验。** 初次几何裁切虽满足前后尺寸/焦点检查，目视发现工作区偏移带入非所属边缘，已删除，记录仅作失败。随后以离线缓存编译一次性只读 foreign-toplevel metadata helper，将唯一原生 app 关联真实 PID/cwd/hash 与 identifier；精确 `grim -T` 因 compositor 缺 screen-capture 协议失败。`niri screenshot-window` 会写剪贴板，故该路线暂停；无剪贴板写入、安装或协议回退。后续所属截图应核真实投影/焦点过程或使用有支持的精确窗口协议。

证据 `/tmp/pion-background-performance.y5GQh5/`：`baseline-*`、`batched-*`、`optimized-*` 二进制/hash/构建/GUI/实例/进程采样与两份 close JSON；`optimized-ui-tests.log`、`final-host-tests.log`、`final-diagnostic-tests.log`、`corrected-source-tests.log` 与 exit；失败构建/源码守卫、几何废弃和精确窗口捕获失败记录单独保留。临时 metadata helper 仅读所属选择标识，使用既有锁定 rlib，独立源码/构件留于证据目录，应用依赖与产物范围保持。

基线二进制 SHA-256 `0fc435cd6d0a7b726a1f3ca529657ef7ae96c98b4801263ce07c11e701816e51`；中间 `a74a3b4deba6c20261be109b920eae2a73a167d87c674348c0c3f57f5f51efa9`；最终 `1458bd3c1718a166bdd71de9ee850b725fbb078500ae0019d07a396d6618a6af`。最终 `scene_renderer.rs` `691aea807535251e77c5aba4315b4354c22171c468c1592e816f244c4b47d4af`、compactor `b528e51864bd1268196b8571f864eb193ead6b9c569c3d31cafb8a9150de8abb`、light accumulation `35aa3df205e62507b56a3c18d4e2711b2f5576122e9e788d616df879719064c5`；其余见 `optimized-hashes.txt`。最终视觉、完整 26 项键鼠/偏好、高 DPI、边缘/长时运动与 GPU/present/跨平台继续独立。

## 曲线沿线明暗

用户指出曲线需保首尾渐暗并增加中部明暗变化，并允许先用一个测试子代理确认，再并行处理。探针在 11.6 秒完成 read/write/edit/read，父代理核对专属标记完整字节并清理；随后同批四个子任务于约 140 秒内均完成，分别独占曲线模型、预设、F12 模型及回归/库文档。子任务仅源码读写，验证由主代理统一负责。当前探针与本批正常收口事实独立于旧排队问题，旧根因保待查。

- `CurveLuminance` 为可复用纯数据：缓存归一弧长上的首尾 smoothstep、中部两个不等空间尺度的平滑亮段与独立慢周期。通用 `Curve::new` 默认 None，光潮显式启用；`Curve.samples` 中原节点能量、已有亮段与新增包络各消费一次。
- 光潮每束共享 2.2–3.2 的空间频率、180–270 秒主周期及主相位，线间仅 ±0.2 rad 稳定偏移；节点旧端点包络退出，由统一弧长包络接管。局部照明保留、细纹理抬底，避免各线随机相位平均成均匀整束光线。
- F12 增“明暗对比/明暗密度/首尾渐暗”，共 26 项，默认 `0.9 / 1× / 0.12`，渐暗范围按每端归一弧长、步长 0.01。固定 baseline 派生，保 None、motion 与原 Arc，不累乘当前副本。
- 主代理复核底线中点曝光、柔光弧长积分和既有光能场共用采样 energy；保原 128 段及几何规模，无额外重采样、依赖、shader 或业务。有限节点/积分投影与动态视觉仍按新快照验收。
- 用户另行批准现有缓存离线构建、少量背景/参数回归及新版窗口/所属截图。`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；同 manifest 的 `cargo test -p pion-ui --lib` 39 项、`cargo test --bin pion-native-dev background` 4 项、四份背景/参数/叠加/明暗源码 Node 回归 12 项通过（Rust 均带 `--offline --locked`）。覆盖端点/中部高低、非均匀弧长、周期边界/非有限值、束级相干、参数限幅/步进/恢复与身份、能量链路；既有 unused/dead-code warning 保留，全量 tests/types 未运行。
- 默认基础预设三尺寸/两个时刻估算 path 约 15.60–19.39 MB、shadow 约 1.22–2.08 MB，继续满足各自 32/16 MiB 回归；宿主默认调参快照在 3440×1440、37 秒为 path 约 19.34 MB、shadow 约 3.94 MB，含 86 个局部高亮、峰值 primitive alpha 约 0.763。两组小核参数 shadow 约 69.60/28.16 MB，分别低于 120 MiB 单绑定定向门。亮暗变化与交汇高亮在同一能量链内收口，完整参数/设备预算仍另验。
- 新 native PID 569549 / niri window 73、wrapper 569539 已映射并保留；诊断 sidecar 握手、Agent disabled。启动前原生窗口列表已空，本轮未向其他窗口发送关闭。已读取所属全屏内缩截图，图中可见曲线首尾及中部亮暗变化；最终用户视觉签收、长时运动、全键鼠/偏好和平台矩阵继续独立。截图仅在 PID/cwd/exe/新 wrapper 子树、焦点、单输出 scale 1 和前后窗口尺寸一致时，以 grim 截取 3440×1440 窗内内缩 24 px 的 3392×1392 区域，无剪贴板写入、其他窗口截图或生图。
- 本轮 3440×1440、scale 1、active 的短时 Root render 约 7.2–7.7 Hz，p95 约 137–147 ms，仅该默认场景/窗口的回调节奏；未取实际 present/GPU 时间，不作完整性能结论。历史高亮及 F12、旧约 6/17 Hz 收据继续守原 hash。

证据 `/tmp/pion-curve-luminance.MAktmO/`：`build.log/ui-tests.log/host-tests.log/source-tests.log/gui.log`、各 exit、`previous-windows.json/window-initial.json/capture.json/curve-luminance-full.png/hashes.txt`。最终二进制 SHA-256 `87abc31ee94664a0640d80429cf5eed9bc30dd018501758ab7282f2175dfb0ea`；源码 `effects/curve.rs` `3dede45d9e11c09f65e7886183ac7d199cef5edea28b7f1efef64ebdade3a2b2`、`effects/tidal.rs` `bbd8eff5e0deb73d4f11ace45acd21b482910efae85b453b635b711ccef20e0a`、`scene_renderer.rs` `4582343fa4e49a4a7d6968082c0a9c033c72662146465c3db71cd84c71d7dce4`、`background_parameters.rs` `cb5c2f5722337fb47521cb61b9c4173ac356ee518b1bd85692842294522e30b5`。

## 交汇亮度叠加

用户提供光潮交汇高亮参考，要求增加亮度叠加。沿当前主代理直做方式接续，子代理等待问题保独立暂停。

- 通用 `LightAccumulation`/`RadianceField` 为纯 CPU 模型，设计空间格点锚定，最多 16,384 点、单轴 256；线性 RGB 相加后经平滑阈值与向白肩部生成局部高亮。复用 sRGB 转换、原曲线弱源矩合并、横向权重及材质颜色缓存。
- 输入来自实际可见发光 spans/点芯，雾维持覆盖；对应 emission/coverage 为零后省去该贡献，强度零省去场及高亮准备。高亮以单尺度 Gaussian 基底软影在 detail 后投影，最终沿原 Alpha 合成，无 GPU 加法 blend、自定义 shader、离屏纹理、依赖或图片。圆盘二阶矩、有限格点/支持与基底重建为近似。
- F12 增加叠加强度/高亮阈值/高亮扩散，合计 23 项，经首帧截图收紧后的默认 `3× / 0.3 / 6`；保基线派生与内存状态、暂停/关闭和双退出屏障。
- 用户批准现有缓存离线构建、少量光能/背景回归、新版窗口及所属截图。最终 `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；同 manifest 的 `cargo test -p pion-ui --lib` 35 项、`cargo test --bin pion-native-dev background` 3 项、三份背景/参数/叠加源码 Node 回归 9 项通过（Rust 均带 `--offline --locked`）。覆盖重叠增亮、冷暖混色、有限格点、禁用/隐藏/零发光、雾独立及 GPU 记录预算；既有 unused/dead-code warning 保留，全量 tests/types 未运行。
- 首版 `6 / 0.1 / 8` 所属截图出现连片白带，已据此收紧默认值；中间 `1 / 0.35 / 6` 的默认帧高亮过轻，截图因焦点条件失效跳过且未抢焦点。最终 `3 / 0.3 / 6` 在 3440×1440、37 秒的纯准备回归生成 255 个高亮基底，峰值 primitive alpha 约 0.476，合计 shadow 约 3.97 MB、path 约 19.34 MB；两组小核定向参数分别约 67.72/28.83 MB shadow，均低于各自 120 MiB 单绑定预算。原基础预设的 32/16 MiB 回归继续独立，完整参数/设备矩阵另验。
- 最终 native PID 482275 / niri window 71、wrapper 482265 已映射并保留，Agent disabled、诊断 sidecar 握手正常。第一轮窗口 68 / PID 463324 与中间窗口 70 / PID 473674 均在后续新窗口映射后，核各自 cwd/原二进制 SHA（重编译后的 deleted inode 仍读原 FD）经正常 close 收尾；两次 launcher exit 0、native process 消失、sidecar process/stdout 实际收口均有正面记录。无强制结束或其他窗口关闭。
- 已读取首版及最终所属截图；最终细流线与局部青白/暖白高亮保持可见，用户视觉目标签收和长时格点运动/边缘矩阵保待验。仅在真实 PID/窗口、焦点、3440×1440 及前后身份/尺寸一致时，以 grim 截取内缩 24 px 的 3392×1392 区域；无剪贴板写入或其他窗口截图。首次 grim 因 `-o`/`-g` 互斥退出且未产生 PNG，修正为单 `-g` 后成功；中间焦点变化的截图明确跳过。
- 最终日志在 3440×1440、scale 1、active 的短时 Root render 样本约 6.3–6.8 Hz，p95 约 159–172 ms；仅限该快照和短窗口，实际 present/GPU 时间及性能优化继续跟踪。下列历史约 6 Hz/17 Hz、截图与关闭收据继续守原参数及 hash。

证据目录 `/tmp/pion-light-accumulation.oKQMir/`：首版 `build.log/ui-tests.log/host-tests.log/source-tests.log/gui.log/highlights-full.png/capture.json/first-hashes.txt`；中间 `tuned-*`；最终 `final-build.log/final-ui-tests.log/final-host-tests.log/final-source-tests.log/final-gui.log/final-window.json/final-capture.json/final-highlights-full.png/final-hashes.txt`。`first-instance-close.json` 与 `final-capture.json.previousClose` 保两次正常收口。

最终二进制 SHA-256 `fdd8735f49e5349156080fd670c9207b200398b55cf75ef01f03f3cc8323f590`；源码 `effects/light_accumulation.rs` `d0aa8067e33514d08eae1a652fdecce6a29a2d57013ae99bb53e21efaeb7abf0`、`scene_renderer.rs` `629cd562df241d34fba0b0d4b66fcf20278d70c7f4774d666becf753eca6d19a`、`background_parameters.rs` `c6e97b1a28c160184d34d8529bdc70437fdc6f2f1894f8959be3eac6f48ac1f0`；其他精确 hash 见 `final-hashes.txt`。首版二进制 `caf269d4b8d8b044fe21d25afbb729d71d612d8297f12550e8a27c5df5f1a4af` 保视觉纠偏快照。

## F12 开发调参面板

用户指出当前辉光范围偏大、亮度偏低，并要求 F12 参数面板。该轮子代理批次由用户手动停止：六项返回 aborted、只读 GPUI 调研一项完成；README 留有部分改动，面板新模块尚未落盘。用户选择由主代理直接完成面板，子代理调用等待的具体阻塞点留后续独立诊断，未复现或更改权限。

- `background_parameters.rs` 统一参数表/范围与默认，复用纯 `ValueRange`；额外辉光范围初值 `0.55×`、峰值强度 `0.85`，更紧凑增亮；通用预设及构图保原 baseline，修改仅从该基线派生并保轨道 Arc。
- `background_controls.rs` 保常驻 Slider Entity、订阅与焦点；F12 显隐、Esc 收起，分组实时调整辉光/曲线/粒子/星芒/光源/雾/速度，另有四图层开关、暂停与重置。仅内存，关闭面板保值，重启恢复默认，业务仍休眠。
- 库新增共享 GPUI Slider，点击/拖动、方向键/Home/End，宿主支持 Tab/Shift+Tab 及按钮 Enter/Space；程序同步不 emit，所属窗口隐藏/失活及收起清 drag。模型与组件共用有限值/步长规则。
- `SceneLook` 提供全局辉光范围及星芒长/宽/增益，实际绘制与 culling 共用；额外光晕与本体覆盖保持独立。宿主 `PreviewClock` 按前一速率结算区间，暂停/零速/隐藏/偏好静态保相位。
- 用户另行批准现有缓存离线构建、少量背景/参数回归及新版窗口；`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；同 manifest 的 `cargo test -p pion-ui --lib` 31 项、`cargo test --bin pion-native-dev background` 3 项，以及两项背景源码回归文件的 Node 测试 7 项通过（Rust 均带 `--offline --locked`）。新增覆盖参数/轨道/密度恢复、调速/冻结、共享范围、极端核预算与源码隔离；既有 unused/dead-code warning 保留，全量 tests/types 未运行。
- 三组紧凑/增亮及小核参数在 3440×1440、37 秒的纯准备回归估算 shadow 约 5.17/67.72/28.83 MB、path 约 19.35–19.38 MB，各自低于 120 MiB 定向门；该门按固定 GPUI 记录布局、单绑定分别估算，非任意参数组合、硬件或性能全矩阵。
- 新 native PID 392441 / niri window 56 已映射，启动 wrapper 392431，诊断 sidecar 握手、Agent disabled；原窗口 26 在启动前已不存在，本轮未向其他窗口发送关闭。用户实际反馈“面板开合和参数调节正常”；Tab/Shift+Tab、拖出轨道/窗口、最小窗、高对比/减少动效等完整交互矩阵仍独立待验。当前窗口保留供调节，未取新截图。
- 本轮短时 active Root render 日志约 4.8–7.2 Hz，逻辑宽度 1714–2744、高 1382、scale 1；用户在调整窗口/参数，未冻结同一配置，故只记观测范围。动画性能仍有明显余项；历史约 17 Hz、截图与关闭收据继续守原快照，实际 present/GPU 时间另验。未新增依赖、字体、图片、shader、业务或配置 IO。

本轮证据：`/tmp/pion-f12-controls.YEVDzf/` 的 `build.log`、`ui-tests.log`、`host-tests.log`、`source-tests.log`、`gui.log`、`window-initial.json` 及对应 exit。二进制 SHA-256 `22c5549d571c68671c3dc4880a981de60fd48c8c2b816b96192bf25685ea0dda`；源码 `background.rs` `89572cfd3b86cd34dfc363dc074ffcc9a53250941e42719d0893c8d8da5826cf`、`background_parameters.rs` `77e17f32f3cb0cecf564f3d67a32274e4432fda2af07de3ab2c911957013932c`、`background_controls.rs` `f7000bd0964db55d4bde80de9149e20e5ed584e094c416ed5972058c1b87b814`、`controls/slider.rs` `21089dbbcb57c2a65cc82379e13b168a5730feef942225cc089be6c8be3bc965`、`scene_renderer.rs` `5a6fb1ea356b73083db42d6908f5455bd44d541a3f8eea4fba388115a57d4e58`。

## 统一辉光旧方案（壳层快照）

用户已用截图指出同心圈与目标柔光有差距；该壳层方案退出当前绘制，现状见下方连续柔光纠偏收据。

用户要求先提交全部工作树，再开发辉光；累计迁移/背景/场景快照已提交为 `352f95c3`，提交后工作树干净，无推送。第三方许可原文的 CRLF/空白原字节保留，剔除 `native/licenses/` 后的提交空白检查通过；普通源码无该例外。后续辉光源码作为新一轮改动，初轮仅静态复核；本次获准启动修复的定向收据单列于下方。

此前曲线为几层等 alpha 宽带，局部灯位/星芒粒子使用圆形软阴影和实心菱形，普通细尘只有本体，造成质感差异。该快照改为共享 `GlowProfile`：RGB 与 emission 仍按 `derive_glow` 推导，额外半径/峰值单独配置；点晕沿径向、曲线沿本体法线采用同一紧支撑高斯近似。`GlowRenderer` 复用固定采样的 source-over 补偿壳层及较细 alpha 合批，移除曲线旧亮度阈值、宽纱开关和材质突切；`glow_spread` 仅调半径。普通雾/离焦本体保内建 shadow，全部 shadow 仍先于 path。

用户追加星芒需极柔和，已将其改为横向/末端双向衰减的交叉椭圆光瓣；预设加宽、降能，亮芯采用紧凑渐隐光团，移除硬菱形射线。星芒作为额外发光，emission/coverage 归零时同时收口，独立本体覆盖保持。

新增剖面单调/边缘/壳层重建、零发光、透明度、旧阈值连续性、椭圆合批及源码边界回归，初轮仅编写/静态复核，后续执行见启动修复收据。有限壳层和 alpha 仍为近似，实际柔和度、低亮度条带、几何/CPU 开销与帧节奏待新验证；初轮无新构建、测试、GUI 或截图收据，当前仍无新增依赖、shader、素材或业务接线。

## 光潮与宿主调度

用户此前反馈视觉差距和低帧后，已独立调整构图与绘制路径；当前 `native/ui/src/effects/tidal.rs` 的 `TidalPreset` 沿用该配方，采用卷浪、冠环、远弧、倒影和游丝五组连续 Bézier 光带，固定 seed 缓存 168 条流线的几何、法线、静态弧长和漂移方向，每条 128 段；3600 个粒子按弧长缓慢移动，区分细尘、失焦点和少量星芒。整条曲线先作仿射分布，再加小幅游丝，避开宽法向偏移在紧弯处产生尖点。局部灯位及不同亮段打散均匀成束感，冷青为主、暖金局部点亮。

流线周期约 54–124 秒，粒子约 170–360 秒，闪烁约 12–17 秒；循环端点渐隐。场景使用 1600×1000 设计空间，视口按高度等比缩放并右侧锚定；宽窗保留完整纵向构图，窄窗裁去左侧。

`glow.rs` 继续以线性 sRGB 相对亮度 Y 和归一化强度计算 alpha = √Y × strength，radius_scale = (0.55 + 1.45 × √Y) × √strength；黑色为零。绘制再沿该结果调节局部曝光、色彩及范围。当前点晕、曲线、星芒与雾/离焦均复用 GPUI 内建软阴影；仅曲线弱源作投影空间矩合并，粒子/星芒/雾保持原软光源。`mesh.rs` 直接提交三角形细带和二次曲线粒子，按色彩/alpha 合批，保留亚像素位置并统一 content mask 裁剪。全部 shadow 先于连续 path 批次，移除逐帧 Lyon 通用三角化及交错 shadow/path 的反复路径中间层切换。CPU 继续计算并上传顶点，GPU 执行栅格化、曲线覆盖和软阴影；无背景采样模糊、新增 shader、库内 GPU 读回、IO 或调度。

宿主 dev profile 选择性优化 `pion-ui`、`gpui-pre` 与 `gpui-pre-wgpu`，保留 dev debug assertions。`PION_NATIVE_BACKGROUND_DIAGNOSTICS=1` 输出当前 adapter/GpuSpecs，以及有界 Root render 间隔统计、逻辑尺寸、缩放和 active 状态；尺寸、焦点状态及已报告隐藏/静态切换时重置样本。该数据只描述 render 回调节奏，合成器实际呈现和 GPU timestamp 各自取证。

宿主以常驻 Arc 场景、真实 Instant、纯 Duration `MotionClock` 和窗口可见性订阅管理时间，仅可见、未减少动效且非 forced-colors 时请求帧。隐藏期间活动时间冻结；可见性回调及时记账，宿主 `set_reduce_motion` 刷新后以 render 观察为冻结边界。GUI 启动时显式设置 GPUI `App.reduce_motion`；开发变量 `PION_NATIVE_REDUCED_MOTION` 与 `PION_NATIVE_FORCED_COLORS` 仅接受 `0` 或 `1`，缺省关闭，空值及其他值拒绝，`dev-native.mjs` 额外透传这两项及背景诊断开关，三项使用相同严格布尔解析。`--probe-only` 沿原无界面入口，忽略三项界面开发开关。减少动效显示静态完整光潮，forced-colors 显示黑色实底。固定 GPUI 尚未查到平台自动提供减少动效偏好；Wayland 可见性依赖 xdg-shell v6 Suspended 报告，合成器未报告时仍为 Visible，实际遮挡与性能需平台验收。

## 启动和收尾

诊断 Node sidecar 继续握手并关闭；业务 owner 保持休眠。业务路径与 `--interactive` 参数继续验证，终端日志明确业务 UI 暂停。启动流程无 `owner.connect` 或 SDK、认证、PTY、业务文件、模型的隐式启动。诊断 shutdown 与 owner `finish_blocking` 双屏障保留，JPEG 私有 worker 早期分派保留。

## 素材与证据

旧几何、PNG、VT 的编译引用已退出，历史素材原文件保源；截图仅作视觉参考，光潮为原创程序化绘制；参考图未保存或捆绑为产品素材，未调用生图或外部图片处理服务。本轮复用 GPUI 内建软阴影，无新增图片、字体、依赖、背景模糊滤镜或 shader。原许可和发行门继续有效；依赖自身 shader 与最终构件仍须审查。Rust 机器 ledger 的旧 hash 保留为原快照证据；前轮本地 crate 拆分保留，本轮重绘沿用原依赖边。

P2–P7、旧集中验证及实际进程和 GUI 收据均仅覆盖各自旧快照。旧 UI 功能的实现及验收须在重建后逐项重新接回与验收，原认证、模型、费用、平台及发行门继续独立。前两版的静态复核保原范围；随后用户批准的离线构建、定向回归、纯背景窗口、GPU/帧节奏与截图收据保留如下。通用场景与辉光后的新增启动修复收据独立列下，旧收据继续限定原快照。

## 连续柔光纠偏收据

用户用实际圈层截图和原粒子参考明确目标：恢复最初粒子的连续柔光，星芒同步柔化；随后批准本版离线构建、少量背景回归、纯背景窗口及所属窗口截图。用户同时允许多子代理并要求尽可能并行，本次按互不重叠文件/只读审查分 6/4/2/3 个任务批次执行，由主代理整合和统一验证。原壳层/启动修复记录保各自旧 hash。

- `GlowProfile` 保留原 RGB/opacity/emission 数学，距离衰减改为 Gaussian；`GlowShell` 族及光晕环形 mesh 已移除。单圆软源恢复 `blur/source radius = 1.5`，Dust 仅小本体，Sparkle/Defocused 显式柔光；星芒采用方向性 Gaussian 软源积分，保小亮芯。
- 曲线按实际弧长归一能量，局部 energy 只消费一次；实际积分核与扩宽后的裁剪范围共用。积分间距为 1.5σ；仅曲线弱源进入 `glow_accumulator.rs` 的精确 RGBA/σ 档/投影逻辑像素网格合并，f64 计算质心及二阶矩，按固定圆盘卷积核修正位置方差、保持建模通量；强源/alpha 超限或低于绘制阈值的合并回退原源。粒子、星芒和雾独立，未通过删曲线/粒子恢复性能。
- 所有软阴影先于 detail path；库内无 IO/帧调度、GPU 读回、新依赖或自定义 shader。默认三种尺寸、两个时刻的回归记录约 15.6–19.4 MB path 数据、1.26–1.98 MB shadow 数据（11230–17675 个 shadow），分别低于 32 MiB/16 MiB 定向预算；固定 GPUI 记录为 104/112 bytes，适配器额度与任意自定义场景另核。
- 最终 `cargo test --offline --locked --manifest-path native/gpui/Cargo.toml -p pion-ui --lib -- --nocapture` 29 项通过；`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过；`node --test tests/native/native-background-source.test.mjs` 5 项通过。全部使用现有隔离缓存，无安装/联网/Agent/模型/PTY；全量 tests/types 未执行，既有 dead-code warning 保留。

| 当前纠偏过程的快照 | 实际范围 | 结果 |
| --- | --- | --- |
| 未合并连续软源，PID 160334 / window 20 | 3440×1440、scale 1、active 一个样本窗 | 约 2.4 Hz，p95 435.85 ms；所属截图 `soft-glow-full.png` 目视已无同心硬圈，开销偏高 |
| 曲线矩合并初版，PID 175012 / window 25 | 同尺寸三个 active 样本窗 | 17.3–18.1 Hz，p95 56.49–65.71 ms；`compacted-full.png` 已读取，柔光未出现原壳层圈形 |
| 圆盘矩/弱源阈值最终修正，PID 188875 / window 26 | 同尺寸一个完整 active 样本窗 | 17.1 Hz，p95 66.85 ms；后续焦点变化的样本独立保源；窗口已映射并保留给用户 |

上述为 Root render 节奏，GPU timestamp/实际 present、高 DPI、长期性能及全遮挡矩阵另验。矩合并和有限积分仍为近似，运动网格边界及上游按原 shadow.bounds 提前剔除的边缘风险保留；最终柔和度待用户签收，当前性能仍有优化空间。最终版两次截图因所属焦点条件不成立而跳过，未采集其他窗口、未继续抢焦点；现有图片仅代表各自早期纠偏快照。截图使用已核 PID/窗口、全屏尺寸和输出，边缘内缩 24 像素；使用 grim，不写 OS 剪贴板，未调用生图或外部素材服务。

正常关闭的阶段窗口 20/25 在各自日志均确认 `sidecar stopped; process exit and stdout close observed`，当前窗口 26 保留；原 window 14 在接管时已无对应窗口，其原日志亦有正常 sidecar 收口。无强制结束或全局清理推断。

证据目录 `/tmp/pion-soft-glow.HfDZ9y/`：`ui-tests.log` / `build.log` / `gui.log` / `soft-glow-full.png` 为初版；`compacted-ui-tests.log` / `compacted-build.log` / `compacted-gui.log` / `compacted-full.png` 为矩合并初版；`final-ui-tests.log` / `final-source-tests.log` / `final-build.log` / `final-gui.log` / `final-window.json` / `final-capture.json` 为最终修正。最终二进制 SHA-256：`346f55eceb6a5189ec4a87d09b84d743c6ab1446b6e17a02d65d45cace108c2b`。

最终源码 SHA-256：`effects/glow.rs` `c3e57aaaa506de5adcd9fbcbb30541ab24d7bee956c7ceed42a6a40ccf080c52`；`glow_renderer.rs` `2faf6c9251858e9fdfa7d4a1fbdcba9574c2867728de4738899616b223a229b6`；`glow_accumulator.rs` `ae1def3aba501511153185fcaa9d8d4753ba77d35eb66d2f0b86024d86c8ff3e`；`scene_renderer.rs` `eac524c6bc9016be5705ea9e4d78f638927f7e4b8265637b6382813817b7e17a`。这些仅为本次开发快照，无完整平台或发行结论。

## 启动修复收据（统一辉光后）

用户反馈开发版仅有 warning、无窗口，随后明确批准限定离线构建、少量背景回归及纯背景/GDB 子进程诊断，另行批准 SIGTERM 收尾两个卡住实例。全过程无 Agent、模型、PTY、联网、安装或截图。

- 原 PID 44539 主线程约占一核、无 compositor 窗口。既有进程 GDB 附加被 ptrace_scope=1 拒绝，未提权；新 GDB 子进程 PID 69646 记录到 Vulkan swapchain acquire 调用栈。该调试实例随后已退出，未登记为正常 App 关闭收据。
- 原 logger 仅放行 adapter 模块，隐藏了 renderer 错误。补齐精确 `gpui_wgpu::wgpu_renderer` / `gpui_pre_wgpu::wgpu_renderer` Warn/Error 白名单后，复现 PID 73834 明确报 `instance data needs 253566144 bytes, above the maximum of 134217728`，后续一帧为 253579248 bytes。GPUI 将连续 path 合为一批，超限后首帧未提交，窗口未映射；warning 与该故障分开。
- 修复将密集曲线/点晕/稀疏星芒分档为 6/3/12 层，共用原衰减，保星芒细采样。圆/椭圆保原二次曲线覆盖并从 8 个三角形减至 6 个；无降粒子数、删曲线或改构图轨道。`SceneRenderer::prepare` 为实际绘制及回归共用纯 CPU 准备路径，默认预设标准/宽/窄尺寸及两个时刻的连续 bloom+detail 数据均低于 120 MiB；固定 GPUI 记录为 104 bytes，适配器实际上限和任意自定义场景仍独立核验。
- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev`、同 manifest 的 `cargo test -p pion-ui --lib`（20 项）、`cargo test --bin pion-native-dev gpu_diagnostics::tests`（1 项），及 `node --test tests/native/native-background-source.test.mjs`（4 项）通过。Rust 命令均带 `--offline --locked`；现有 dead-code warning 保留，全量测试/types 未执行。最初为外部依赖包显式指定 features 的测试调用退出 101，沿原宿主组合调用后成功；Node 源码断言曾将回归内 `TidalPreset` 计入运行时代码，限定运行时区段后通过，原失败日志保留。
- 修复版 PID 90723 / window 14 已映射，1714×1382、scale 1、NVIDIA RTX 5090 Vulkan，保留供用户查看。短时 active Root render 约 19.5–20.2 Hz、区间 p95 约 54–60 ms；失焦采样分开。该节奏较旧合批快照仍有明显开销，视觉柔和度/稀采样条带与性能优化留后续验收，未取 present/GPU 时间。
- 减少动效完整场景 PID 96986 / window 16 正常 close，启动器 96972 退出 0，日志确认 `sidecar stopped; process exit and stdout close observed`。原 PID 44539 与复现 PID 73834 经用户另行许可，核 cwd/argv/exe/父子身份后以 pidfd 发送 SIGTERM；两个 native、所属 sidecar 44560/73835 及启动器均观察实际退出。重编译使旧 exe inode 标为 deleted，首次严格身份核验因此中止且未发信号，核实精确旧 exe 后才执行；这些强制收尾与正常关闭分账。

证据目录 `/tmp/pion-startup-r5o0j16k/`：`gdb-mi.log`、`renderer-failure-gui.log`、`fixed-build.log`、`ui-tests.log`、`host-tests.log`、`source-tests-before-runtime-filter.log`、`source-tests.log`、`fixed-gui.log`、`fixed-windows.json`、`static-gui.log`、`static-close.json`、`failed-instance-close.json`。修复版二进制 SHA-256：`8d64c44d6116a70b76052635dd2dc3bdb1dee837cb81c05c7831c587d4d8ad4c`。

关键源码 SHA-256：`glow.rs` `13e28b41c7182893ebcdcc2b86b2e2b2176257ec9cfdc08142a3dae51c0a543e`；`glow_renderer.rs` `5d84dcb8728c1e39111fb6358d8ae0bb136d3949e8d95189a8f069fe755927c6`；`mesh.rs` `9d5a5d4207efa15330133df0816604261e90e20353e4295aa5effcb8322216da`；`scene_renderer.rs` `7f664abddc9060e6cb9ac07d225e8e67a562e741e73b672ddde9e640e4e16919`；宿主 `gpu_diagnostics.rs` `ba51b8f7c5c7124f23f58b3cf95ef0db81f17602f0c2f95e73d86ff5e2e18828`。上述仅为本次开发快照，无发行或完整平台结论。

## 本机定向收据（2026-11-14）

以下记录覆盖通用场景拆分前的合批版本，原错误、尺寸与 hash 保留。

- 无安装、联网、Agent、模型或 PTY。使用现有 Cargo/Rust 缓存，`cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 成功；`cargo test --offline --locked --manifest-path native/gpui/Cargo.toml -p pion-ui --lib` 13 项、`--bin pion-native-dev background::tests` 1 项，以及 `node --test tests/native/native-background-source.test.mjs` 3 项通过。源码回归守背景唯一 Render、无业务接线、直接路径绘制和双关闭屏障。现有未使用代码 warning 保留；全量 types/测试未执行。
- 实际适配器：NVIDIA GeForce RTX 5090 / Vulkan，`is_software_emulated:false`，驱动 `620.70.06`。本机 Wayland/niri、缩放 1，输出当前 180 Hz。CPU 仍承担动态顶点更新；标准窗口短采样的进程 CPU 约 94%（单核口径），本轮未消除这部分开销。

| 场景 | Root render 节奏 | 帧间隔 p95 | 范围 |
| --- | --- | --- | --- |
| 原实现，1714×1382 | 约 4.7–4.8 Hz | 约 215–220 ms | 开发构建未优化、逐帧通用三角化；早期 `ps` CPU 约 99% |
| 合批版旧快照，1714×1382 | 54.3–59.9 Hz | 18.26–22.43 ms | 三个完整 active 样本窗 |
| 合批版旧快照，1584×993 | 55.7–60.7 Hz | 18.42–22.20 ms | 两个完整 active 样本窗 |
| 合批版旧快照，2716×1364 | 62.7 Hz | 20.04 ms | 一个完整 active 样本窗；其余采样期间发生焦点变化，未归入稳定结果 |

这些是短时开发窗口数据；未取 GPU timestamp 或 present trace。窗口被遮挡/失焦后部分记录约 1 Hz，保原样留存，前台表格分开记账；该观察只说明本机回调降频，完整 Suspended/暂停恢复矩阵仍待验。

- 实际检查了标准、宽窗及窄窗截图；请求窄宽 640 时窗口最小尺寸约束给出实际 720×900，按该实际尺寸记账。截图内缩窗口边缘 24 像素，仅作临时验证证据，无剪贴板写入或产品素材接入。减少动效、forced-colors 两次独立启动，各取两帧 PNG，所属模式两帧摘要一致；forced-colors 目视为黑色实底。外观仍待用户确认，高 DPI、其他设备/平台及长期性能继续独立。
- 各次所属窗口均以正常 close 收尾，启动器退出 0，日志确认 `sidecar stopped; process exit and stdout close observed`。最终尺寸窗口为 PID 2496339 / window 668，静态与黑底分别为 PID 2500211 / window 671、PID 2500411 / window 672。业务 owner 维持休眠。
- 中间渐变接线曾因 `Rgba` 未显式转 `LinearColorStop` 构建失败，补 `linear_color_stop` 后成功；失败日志保留。一次长时聚焦检查因焦点变化结束，该窗口正常关闭，已产生的三个 active 样本单列。GDB 附加被系统 ptrace 策略拒绝，未提权、未取得 CPU 调用栈，相关采样未用于性能表。

临时证据位于 `/tmp/pion-tidal-*`：`baseline-gui.log`、`mesh-v2-build.log`（中间失败）、`final-build.log`、`final-ui-tests.log`、`final-host-tests.log`、`final-gui.log`、`final-layout-gui.log`、`final-layout-samples.json`、`final-{standard,wide,narrow}.png`、`final-{reduced,forced}-{a,b}.png` 与各退出记录。`gdb.log` 保留附加失败。首版截图因窗口边缘混入已废弃，基线性能依原日志。

该次开发二进制 SHA-256：`9d0843d90cb6a44c3c3d5b7d3468b4677322eba899b5ec67beeed8a038d34cf8`。关键源码快照：

- `native/ui/src/background.rs`：`e12ceacec720dc0ffdfdaaf4dc812f044dd7deddc1d82ca90e24bc66321d6d4c`
- `native/ui/src/effects/tidal.rs`：`a36b46b2aa6f7219c648d6fa3e5f7287d211ac17bbd86d75aed987db11a1bf51`
- `native/ui/src/mesh.rs`：`4f7d4bc8e220166361e4d3d6b0b37460ccc1c384758a6ede4d977db69de7275d`

构建、短采样及当前截图仅覆盖上述快照；视觉签收、完整平台矩阵和发行许可继续分开跟踪。

## 单一光追与 F12 源码分界

上轮 soft glass 330 形状已获用户认可；新唯一入口/F12/毛玻璃接线已有下述限定构件、回归与窗口收据，原收据保持原 hash。F12 面板在 tone map 后同 surface 叠加，隔离 HDR 历史及 Bloom；关闭保确认值，重启恢复默认。对象拖动及右键/Esc 回滚保留，焦点、几何、seat 变化取消捕获；旧全局调参键退出，面板焦点仍支持键盘导航。

反射粗糙度 0–0.35 默认 0.12；透射粗糙度 0–1 默认 0，绕 Snell 方向采样有界锥，零值保原方向、RNG 与 TIR；错误半球清零并保分母。该归一方向瓣属艺术近似，完整 microfacet BTDF、体积、嵌套与 η² 修复另待设计。增噪和动态主表面 guide 限制继续验收。

`cosmic-text` 0.19 直接依赖及离线锁更新获准，仅运行时系统字体，无字体捆绑、上传或联网。显式偏好严格 0/1，减少动效冻结、强制色彩黑底高对比，诊断为所属 CPU cadence；GPU/present、实际字体和许可发行另验。

### 唯一光追 / F12 / 毛玻璃限定收据

- 旧 `native/gpui` 背景、参数/曲线编辑/gizmo、diagnostics 绘制模块及 `native/ui` GPUI renderer/Slider 已退役；保全部纯场景/颜色/材质/ValueRange、主题和业务/协议/Node。统一 `pion-native-dev` wrapper 与独立 bin 复用同一光追窗口。GPUI crate 仅保现有 clipboard 适配所需引用，当前窗口无 GPUI App 或第二套背景绘制。
- 经用户另行许可，复用缓存 `cosmic-text=0.19.0` 并离线更新两个锁文件；`--offline --locked` 的光追及统一 wrapper 构建通过。定向回归为光追 lib 60（bin 无独立测试）、纯库 31、wrapper 参数 3、Node launcher/源码 11、JPEG early-dispatch 源码 Vitest 3；五个 shader Naga 验证包含在光追回归内。全仓测试/types、业务/模型、截图/输入注入/剪贴板、联网和安装发布未执行。
- 中途构建发现 WGPU 30 vertex buffer layout 需 `Some`，已修；回归发现 WGSL 保留名 `smooth` 及拖拽取消原值被量化改变位模式，已分别改名与保原值。ColorOutline 前乘色风险通过统一单色覆盖率消除，clip/颜色辅助回归保留；极小 viewport 分配、forced-colors 空转与 flush 错误合并一并修正。失败日志保原文件，最终结果分账。
- F12 字形 atlas 为 2048² RGBA/16 MiB，布局缓存 512、字形 8192、单帧顶点 65536；字体和 atlas/pipeline 首次面板实际显示惰性创建，同设备同队列并沿原 GPU finish 屏障。控件文字统一单色覆盖，Unorm surface 沿编码空间 Alpha 混合的范围保持；当前实际 surface/字体覆盖及完整像素质量另验。
- 新 window 423/PID2965994/manager2965992 使用统一 wrapper，私有诊断 Node PID2965995；日志确认诊断握手、Agent disabled、Vulkan DiscreteGpu/1941 primitives，首次 trace 1714×1382/1×，一次有界 surface 重配。初始实际标题 live4 base/center-glass16、seq95、temporal+spatial、frost0，保持基线材质。
- 后续只读元数据已观察 `F12 panel open`、2401×1382、反射粗糙度0、cut.380、EV+.70、Glass拖动冻结，证明当前实例已接纳面板打开和局部参数状态；未注入按键/鼠标、读取像素或作完整交互/毛玻璃视觉签收。新实例保留，最终正常退出待验。
- 旧 window330 在更新后已由实际实例正常退出：PID2844890消失、exit0、manager确认process/stdout收口。本轮重新核验时原PID已不存在，未发送关窗动作；当前新exe/cwd/hash及诊断子进程身份另存收据。

证据 `/tmp/pion-raytrace-f12-frosted.ALQH13/` 保两个锁更新、成功/失败构建与定向回归、launch/manager/GUI、前后窗口、源码hash、当前exe/诊断子进程及旧实例收口。该快照 wrapper SHA-256 `757f3c6c1025b1fd40a93e299fe51deb36af4bc62e31559427c3b34749e81e98`。CPU数学/sourceguard/Naga、实际命令提交与用户视觉/性能各自分层；完整面板采用矩阵、毛玻璃/噪声/残影、GPU/present/总峰值/跨平台及当前退出继续由任务 #38 跟踪。

### 厚度 / 不透明度 / 锐化限定收据

- 用户要求默认加厚并在 F12 暴露厚度、锐化和不透明度。全厚度默认 0.15→0.20（约增 33%），范围 0.03–0.26、步长 0.005，固定前表面 Z=0.295、向后增加体积；XY/外轮廓/圆角/贴边宽度保持。当前与 rest 几何共更新，提炼原 BVH refit，Emitter 表/拓扑/真实拾取保持；Renderer 独立 `geometry_dirty` 保暂停且 `set_pose` 返回 false 时也上传，并重开历史。
- 不透明度 0–1 默认 0，以 `transmission=1-opacity` 混合原玻璃和不透光漫反射表面；多个表面沿真实 BVH 路径分别选择，原单介质及介质内直接光近似保留。0 保原清透材质，1 走原不透光路径；该材质混合值与整块屏幕 Alpha 分账。
- 锐化 0–2 默认 0.35，占用原 112B uniform 的 `quality.z`，材质仍 64B。tone map 后/sRGB 编码前五点邻域限幅高反差增强，半径一 trace texel，零值保原显示路径；面板在后绘制，HDR/guide/Bloom 原数据及统计历史保持。非零每像素额外四次含 Bloom 的显示色计算，高值可能增强噪声；无新纹理/依赖，完整 GPU/present 成本待测。
- 复用原 F12/ValueRange 增为 16 控件，三个新值沿原捕获取消/精确原值回滚、Tab/反向焦点/滚动和 Defaults/玻璃开关缓存。离线 locked 光追及统一 wrapper 构建通过，光追 lib 67/bin0 定向回归通过，含五 shader Naga、厚度边界/前表面/rest/pose/refit/灯表、opacity 材质隔离、三控件范围/取消、锐化零值/常量/邻域/顺序/历史隔离。既有全仓/types/业务/平台未运行，旧定向回归保原快照。
- 新 window464/PID3023058/manager3023056、诊断 Node3023059 使用统一 wrapper，Vulkan DiscreteGpu/1941 primitives。初始 1714×1382/1×、live base4/center-glass16、seq113、depth.200/opacity0%/sharp.35，正常诊断握手/Agent disabled及一次有界 surface 重配；新 exe/cwd/hash 已核。后续只读元数据观察到 F12 panel open、2401×1382、depth.030、seq2959/anim running，当前实例已接纳面板和厚度范围状态；三参数完整采用、像素与视觉结果另验。
- 旧423在关窗核验时原PID2965994已不存在，exit0/manager实际process/stdout收口、原诊断PID2965995消失；本轮未发送关窗动作。新464保留，当前实例正常退出继续独立记账。

证据 `/tmp/pion-raytrace-depth-sharpen.86l9Oy/` 保67回归、两个构建、GUI/manager/instance、前后窗口、当前身份/诊断子进程、源码hash与旧实例收口；该快照 wrapper SHA-256 `90d57bc16002045fd20830affd325903c93b051ca9202aa13fe9bdd195674f62`。本轮无截图、系统输入注入、剪贴板、联网/安装、业务/profile/认证/模型或发布动作；用户提供的裁图仅作需求参考。新视觉、噪声/细节/性能与完整平台矩阵继续任务 #38。

### 实际 512 预算 / RR / 反射边宽 / RGB 纠正收据

用户明确“512”为每像素每帧实际主路径数，并纠正“厚度”为最外沿细反射带。旧 464 全厚度/暗反射阈值/倍率语义保原历史，新源码退出这些参数：

- `TraceQuality` 和 F12 采用整数 1–512、默认 16 的玻璃主路径预算；非玻璃通常 base4，静态末批1–3，中心 guide 即使降噪关闭或玻璃预算低于 base 也执行。玻璃每次固定 N，静态目标 `ceil(base目标/4)×N`，sum/平均/alpha 保完整真实分母。任意整数按完整因数子格覆盖，素数为1×N；首反射旋转分层/独立提交序列保持。未主动运行最大512的GPU压力验证，预算表示主路径，guide/阴影额外求交另计。
- 弱反射末尾亮度舍弃及分类累计退出。RR 默认从第3次散射后、下一求交前，以 `p=clamp(max(throughput),.05,.95)` 选择继续，存活补权1/p，已累计贡献及完整分母保持；开关及1–12起点暴露F12，关闭不多耗RNG，最后bounce不加轮盘。补权期望限原有限bounce估计，原介质/BSDF/滤波/数值边界继续；孤立亮点抑制未追加，RR方差/尾部及最终图像另验。
- 原可调Z体积退出，固定全厚恢复.15/前表面.295；实际前/侧曲面 Re 默认.012→.020、范围.004–.040，XY/轮廓Rc.070保持。current/rest、投影拾取、SDF/法线同源，独立geometry_dirty保暂停上传；真实反射带仍受场景布局与光源影响，无描边/假灯/环境带。
- RGB tint 为0–255 sRGB，默认白色；原表面RGB乘linearTint，原吸收系数追加 `-ln(max(linearTint,1e-6))/.15`，从固定基线派生，白色保原、黑色有限、往返不累计，清透路径也染色。材质其他lane与所有光源保持。19项F12复用原事务/滚动/Tab及G/Defaults缓存；锐化/不透明度保持，Uniform112B/材质64B无变化。
- 离线 locked 两构件与光追lib68/bin0定向回归通过，含五shader Naga、RR概率/补权与分母、预算1–512/素数分层、小预算guide、原始128动态历史及512新批次、颜色原子/基线/往返/othermat隔离、边宽pose/rest/拓扑/灯表/CPU投影、面板范围/回滚/19项双向Tab。修正了回归中旧64动态cap字面量，转用实际128常量；纯形状镜像保明确独立夹具。一次Renderer edit因两处匹配整体未应用，改唯一上下文后成功；一次codemode语法错误无工具IO，后续正常，均无运行构件失败。
- 新 window503/PID3090387/manager3090385、诊断Node3090388；实际exe/cwd/hash已核。日志确认诊断握手/Agent disabled、Vulkan DiscreteGpu/1941、一次有界surface重配；初始1714×1382/1×、live base4/center-glass16/target2048、seq122、rim.020/tint#FFFFFF/RR on from3、anim running。默认预算实际提交状态与真实像素计数、512性能/均值及视觉分账。
- 旧464在关窗核验时原PID3023058已不存在，exit0/manager实际process/stdout收口、原诊断PID3023059消失；本轮未发送关窗动作。新503保留，当前完整参数采用/取消/默认、颜色/反射边目视与正常退出继续验收。

证据 `/tmp/pion-raytrace-rr-rim-color.h4j5ir/` 保构建/68回归、GUI/manager/instance、前后窗口、当前身份/诊断子进程、源码hash及旧实例收口；wrapper SHA-256 `5fe6a3b330ab60a9ae2f318d563900625b17be05ab9c5a05736032165b44a0b5`。无新依赖/捆绑素材、联网安装、截图/系统输入注入/剪贴板、业务/profile/认证/模型或发布；用户参考裁图仅作需求说明。RR与离群点目标已向用户区分，完整方差/暗部/残影、GPU/present/资源峰值和平台仍任务 #38。

### 艺术显示增强与限定反射回退

用户要求自发光覆层、独立反射亮度、屏幕背景模糊、RR 方差、扩展范围及图示默认；随后即时指出反射效果不对并要求改回。当前仅反射恢复原 Fresnel/GGX/clear Snell/TIR/Beer，其他显示功能和默认保留。

- 中间 v555/PID3187851/manager3187849、诊断Node3187852：73 定向（含六shader Naga）及两个离线构件通过并映射 Vulkan DiscreteGpu/1941、1714×1382；该首反射强制采样/亮度gain/裸背景叠加方案被用户拒绝，收据限该 hash。SHA-256 `593dca4095baae8f90e82de230c885a77aec68355ee1b3ca9af6585ca5ce15a4`，证据 `/tmp/pion-raytrace-art-glass.iUlqvZ/`。先前503/PID3090387和Node3090388已正常退出，核验时已无PID、exit0/manager实际stdout收口，中间轮未发关窗动作。
- 保留显示增强：RGB作为按不透明度混合的线性自发光覆层，参与HDR曝光/Bloom，场景发射体保持；Gaussian模糊透射显示分量，复用B0/B1半尺寸纹理后覆盖用于Bloom，奇数尺寸归一中心、近零sigma²混合。锐化上限10，0–2保原邻域范围，>2提供最高局部对比20%的受控余量；边宽上限.070。RR方差抑制0–1使概率 `mix(clamp(max(beta),.05,.95),1,v)`，高值更多保活/更少roulette附加方差，仍按1/p补权；BSDF/几何方差继续独立。
- 默认对齐用户图：暂停关/玻璃开、边宽.040、RGB255/不透明度0、反射F0.04、反射rough0/背景blur0、Bloom与降噪开、EV+1、sharp2、玻璃64、RR开/start1/新增variance0。F0范围恢复.04–.40，沿所属材质optical.w上传并清历史；RGB/alpha/blur/sharp/exposure保显示历史，静态N切换保历史，动态EMA切换清。旧吸收染色/opacity Lambert/随机透射粗糙度UI继续退出。
- 回退后同一真实camera路径按首玻璃后真实反射分类为transmitted/reflected，玻璃中心预算N（默认64、上限512），其他base4/末批1–3，两个F32历史沿共同N与完整分母累计；合成直接相加原概率贡献，无forced-first、Fresnel归一或gain，中心外jitter反射也相加保AA。双历史共同校验finite/权重一致，任何单侧故障或分母不齐一起退役，补回归；旧弱反射暗阈值保持移除。
- UBO144B、材质64B，Base/ref/guide均双RGBA32F，composite和两个显示filter为RGBA16F/alpha1、范围65504；三张半RGBA16F先作背景blur再复用于Bloom。帧图为trace→可选背景blur→composite→可选display denoise→Bloom→resolve/sharpen→F12，无同pass读写alias。单套预算full120B/half24B，4K为1,045,094,400字节低于1GiB；Atlas、旧集/在途、swapchain及完整GPU峰值另计。
- 最终 `--offline --locked` 两构件及光追lib77/bin0定向回归通过（含六Naga、F0材质隔离/概率、同样本分量加和、双历史联合恢复、RR variance/范围、图示default、emissive层/blur/odd尺寸、扩展sharp/edge及原生命周期）。中间一项显示format源码守卫过期失败已修，日志保原；无全仓/types/业务验证。一次测试精确edit遇两个匹配未应用，修唯一上下文后成功；任务切换曾被单in_progress约束拒绝，先暂停38后重开39，未丢旧任务。
- 新 window584/PID3241341/manager3241339、诊断Node3241342 已核exe/cwd/hash并映射；初始1714×1382/1×、live base4/center-glass64 target8192、seq51、F0.04/rough0/blur0/rim.040/white/alpha0、sharp2/RRstart1 var0/EV+1，实际诊断握手/Agent disabled、Vulkan DiscreteGpu/1941及一次有界surface重配。旧555核时原PID及Node3187852已无、exit0/manager实际process/stdout收口，本轮未发关窗动作。新584保留，完整颜色/模糊/RR/边与反射目视、512性能/资源/平台及正常退出继续任务38。

当前证据 `/tmp/pion-raytrace-reflection-restored.i3v7vx/` 保77回归、两个构件、GUI/manager/instance、前后窗口、当前身份/诊断子进程、source hashes及555收口；wrapper SHA-256 `1a056797fa3079113f51b5cf514a6dfb364c159cc27194626fec3c7182b36baa`。构件/数学/sourceguard、真实提交状态、用户视觉及GPU/present各自分账；中心guide显示硬mask、半精度、噪声/光晕/残影与最大预算继续待验。无新依赖/字体捆绑、截图/输入注入/剪贴板、联网安装、业务/认证模型或发布。

### 薄覆层、曲线暗线、场景参数与 AA 收据

用户反馈玻璃不透明度0.5接近白色、高值发光/Bloom，曲线出现黑负值观感，并要求曲线/粒子参数和AA；本轮沿原Fresnel恢复版继续，13个子任务分三批并行实施、独立审计及文档同步。

- 原白色HDR覆层0.5叠加EV+1，进入tone map即接近白色；现在HDR composite仅背景模糊与原真实反射。resolve在tone/sharpen/AA后以 `opacity²` 混合低亮显示tint（linearRGB×.08），0精确旁路，.5实际覆层权重.25；独立曝光/Bloom来源，真实场景辉光保留。tone后的rawRef以 `min(reflected,mapped)` 做显示保护；中心guide双线性软mask、反射保护与半分模糊均保艺术近似，极亮/边缘视觉另验，未改原F0/GGX/TIR/Snell/Beer概率。
- 默认曲线energy有意低至0，源码末尾已有非负检查；原opaque Lambert低能量段遮暗背景，用户旧584元数据另见sharp10。当前实际curve capsule只累计一次当前方向sky+emission并终止，无Lambert暗面，零能量与同向sky一致；几何仍在同BVH与反射查询，后方不透明体继续被曲线遮挡。饱和派生通道clamp0–1，锐化暗侧限制 `max(localMin,center*.8)`，>2仅亮侧保最高20%局部对比headroom；未以sourceguard冒称已取得实际像素负值证明。
- F12增加曲线亮度0–4/宽度.25–4/饱和0–2、粒子亮度0–6/大小.25–4/饱和0–2、运动速度0–3，各默认1。按不可变material/rest基线派生，current/rest半径、BVH、CPU拾取、实际发光粒子灯表同步；零亮度20→0→20，GPU灯表预留实际候选容量，uniform只取当前active灯数。玻璃G/Defaults重建保场景与F0归属；速度变更先结算旧速度区间，再用增量时间推进，0冻结，失焦/拖动继续原门。
- AA默认开启，背景primary分层路径1–16/default8；玻璃真实N默认64/最大512保持。静态512 base目标对应玻璃 `ceil(512/8)×64=4096`，末批按实际预算；AA关有效背景1，Monte Carlo基础抖动仍保留。显示AA为对比阈值/边方向的有限邻采样，strength0–1/.75、threshold.01–.25/.0625、radius.5–2/1；对称细线有弱fallback。采样/开关清历史，强度/阈值/半径保历史。32项控件沿原scroll/Tab/focus/cancel精确回滚。
- UBO144B不变，quality.w为AAstrength、post.yzw为threshold/radius/enabled，resolve新guide/rawRef读取随本次output ping-pong选择；无新增每帧图像，原120B/full+24B/half/1GiB单套门保。最重显示路径至多11次display_color（88次HDR/Bloom textureLoad），覆层另17次guide及1次rawRef；提前返回减少读取，非GPU时间或120FPS证明。
- 获准两份 `--offline --locked` 构件与光追lib88/bin0回归通过，含六shader Naga、Scene往返/玻璃隔离/灯表/pose、32控件范围/滚动/取消、AA预算/目标/开关/constant/diagonal/checker/thin/finite、coating半程与反射保护、锐化黑边及新速度结算。初回归有遗留bias变量编译失败，随后发现WGSL `protected`保留字与暗侧测试夹具未提供localMin低邻点；已分别修复，原两份失败日志保留。过时4路径helper移除，统一使用AA预算模型；一次test精确edit文本未命中未应用，改实际上下文后成功。
- 新window634/PID3320426/manager3320424、诊断Node3320427，exe/cwd/hash已核；初始1714×1382/1×、live base8/center-glass64 target4096、seq50、AA on8/strength.75/threshold.0625/radius1、curve/particle/speed各1、F0.04/rough0/blur0/rim.040/white/alpha0/sharp2/RRstart1 var0/EV+1。Vulkan DiscreteGpu/1941、诊断握手Agent disabled及一次有界surface重配通过，窗口保留供用户确认。旧584在初窗口表仍有F12/2638×1381/center-glass40/rim.015/sharp10/RRoff；收口核验时原PID3241341及Node3241342已消失、exit0/manager真实stdout关闭，本轮未发关窗动作。

证据 `/tmp/pion-raytrace-coating-aa.3AjFwJ/` 保存失败及88通过日志、两构件、GUI/manager/identity、前后窗口和旧584收口、源码hash及tracked/untracked whitespace检查；wrapper SHA-256 `f646fa692ff3922b96daedb4d89a0f33b11e330fcc80c2c93e33235746bd37de`。无新依赖、素材、截图、系统输入注入、剪贴板、联网安装、业务/认证/模型、提交或发布。当前实际opacity/AA/参数采用与视觉、速度/失焦/拖动组合、强曝光边界/噪声/模糊/黑边、512 GPU/present/总峰值/平台及634正常退出继续任务38；77/584旧收据保持原快照。

### 场景分布与辉光 Ramp 收据

用户要求随机参数改为设计软件式Ramp，并为辉光增加Ramp；本轮分三批并行实施纯模型、场景、控件、GPU及审查/文档，共13子任务，原倍率、玻璃/Fresnel/AA、Node诊断与退出门保留。

- `native/ui::ScalarRamp`为纯数学，2–8稳定ID节点，端点位置固定0/1但值可调，内部增删/移动可重排且最小间隔.001；有限值校验、Linear/Smooth/Constant有界插值，不产生overshoot。宿主持整Ramp快照做取消；Default改变节点集合时，鼠标/键盘与draw统一回退到有效节点，避免旧ID标记消失，补回归。
- 7目标：曲线粗细/亮度/饱和度、粒子大小/亮度/饱和度与辉光。尺寸是原始baseline半径归一化→Ramp输出→该组范围内新半径，最后乘全局倍率；默认linear直接保原radius位精度，flat使各组同大小，相等原半径组采用.25r–1.75r区间，输出显式clamp修1ulp越界。亮度/饱和4Ramp按真实对象ID固定hash分位，y→0–2倍率、默认flat.5，整曲线各段共来源，动画/遍历不重新抽样。所有结果从immutable baseline派生，同步current/rest/BVH/pick/灯表，G/default保所属参数与玻璃状态。
- F12现39入口项，顶部共用Ramp编辑区：灰度带/曲线/节点、位置/值滑条、增删、三插值；固定210px内容与受限viewport，内部滚轮和下方列表独立，小窗保可达/裁剪。上下选点，左右调位置、Shift左右调值，Home/End相应0/1，Insert/Delete增删、I或Enter/Space切插值；原Tab/焦点/尺寸/scale/seat/F12/Esc/右键取消先退休槽再回滚完整Ramp，迟到move/up失效。活动捕获时面板外重复down被Window与Panel消费，阻新背景拖动。
- Glow为可分离轴向距离权重，默认flat1保原Gaussian；257点/1028B独立storage LUT，单独Bloom layout0UB/1source/2dest/3profile，背景blur原三绑定保持。每轴Gaussian tap乘sqrt(profile(distance/3sigma))且保原Gaussian分母，flatg两轴总增益g、全0去Bloom；LUT对Constant的阶跃有最多1/256过渡。Glow只上传display profile、不清采样、不改真实发射体或玻璃覆层；Scene Ramp清历史。UBO144与原120B/full+24B/half纹理预算不变，仅新增约1KiB LUT。
- 纯库36、光追lib105/bin0定向回归及六shader Naga通过，两份offline locked构件通过。初直接native/ui --locked因该纯库无独立Cargo.lock拒绝，改从raytrace已有lock选择`-p pion-ui --lib`成功，无新增锁/依赖。中间103回归发现真实radius重映射上界1ulp超出，修clamp后通过；另修无效选中节点的draw/编辑协调，105为最终。两次精确edit未命中未应用，改实际上下文后成功；中间构件/GUI只归原snapshot，无全仓/types/业务验证。
- 中间window717/PID3397733/manager3397731，SHA `ad07b90aec68e2522ed395aad7514243dbfdb06ca0f48dcec56bc22cb2003b58`，已映射Vulkan/1941并在核验前正常exit0，manager实际stdout收口与diagnostic stopped已获日志，未采其具体Node PID。最终window725/PID3410969/manager3410965/Node3410970，exe/cwd/hash已核；初1714×1382/1×、live8base/center-glass64 target4096、seq78、AAon(.75/.0625/1)、默认curve/particle/speed1、F0.04/rough0/blur0/rim.040/white/alpha0/sharp2/RRstart1/var0/EV+1、anim running，Vulkan DiscreteGpu/1941与一次有界surface重配正常。旧634/PID3320426/Node3320427核时已无、exit0/manager真实stdout关闭；两旧实例本轮均未发关窗动作。725保留。

证据 `/tmp/pion-raytrace-ramps.dVOwHe/` 保失败/36/104中间/105最终回归、两构件与中间实例；`display-fix/` 保最终725/identity/前后窗口/两旧收口，最终wrapper SHA-256 `804247219f89b0f05143789ae8035407a5233dcde3ec5e9f43be7f09faf49566`。源码hash与tracked/untracked whitespace检查归同目录。本轮无新依赖/素材/字体捆绑、截图/输入注入/剪贴板、联网安装、业务/认证/模型、提交发布。Ramp节点增删/插值/小窗/F12全采用、曲线/粒子分布和辉光实际像素/视觉、捕获取消组合、资源峰值/GPU/present/512/平台与725正常退出继续任务38；既往收据保原快照。

### 锐化有效性与分类参数面板收据

用户要求修复锐化失效，并优化参数过多的面板。本轮保全部39参数/7Ramp/默认值，分批并行实施及审查，共13子任务。

- 锐化原local extrema clamp在0–2范围抵消亮峰/暗谷，后置AA在strength1再混回原图抵消sharp。当前复用tone后中心与4cardinal，先AA（至多2切向sample），再从AA中心输出有界锐化；高频取原始中心减原cardinal均值，补AA后中心恰等于邻域均值的反例（.6中心、N/S/W .2、E1.0，AA1后中心.4）。0精确旁路，0–10/default2保；RGB同尺度守色相，暗侧最多减20%中心亮度，亮侧受通道headroom与半局部亮度范围约束。噪声同属高频，饱和通道、AA后全黑/零高频、高opacity或缩放遮细节仍有数学/显示边界，无全场景视觉保证。
- F12右侧380宽改六分类（场景/曲线/粒子/玻璃/渲染/采样），默认渲染，13可折叠section覆盖全部39控件；每类独立scroll、collapse/Tab/身份焦点和统一items布局。滑条44/其它32/组28高，分类切换仅UI，隐藏控件退休焦点；编辑前保原真实值与整Ramp事务，切分类/收组先退捕获，重复外部down不启背景拖动。
- Ramp按需共用顶部editor，“完成”/切分类/收所属组关闭保确认值，首次键盘Activate仅打开。编辑区开合及真实尺寸改变后reflow/reveal焦点，编辑目标标题固定可见；支持范围外的宽<260或高<180仅放大提示并阻隐藏参数交互，恢复保状态。原8节点/三插值/小窗内部scroll与source-ID分布保持，Window真实configure接reflow。
- Panel GPU只合并相邻同物理scissor、顶点连续的批次，保vertex/alpha绘制次序、atlas与预算，不跨clip重排；CPU回归验证范围flatten顺序。显示顺序tone→AA→sharp→coat→sRGB→F12，至多7次display_color/56 HDR+Bloom读取，条件mask17/rawRef1另计；无新增pass/每帧图像/UBO，原144B/full120+half24/LUT1028B与退出未知持有门保，未把访问上界当FPS。
- 最终光追lib116/bin0（含六shader Naga）与两offline locked构件通过。原105阶段回归守原快照，未按批重复共享纯库/全仓/types/业务验证。新分类布局替换旧平列表测试，迁移保留numeric/default/precision/cancel回归，无屏蔽旧tests残留。初112有两个测试夹具失败：scroll预期遗漏键盘reveal后的值、54.000004与54.0精确相等；修真实夹具/浮点容差后112通过，再随审查补AA反例及焦点/极小窗回归至116。所有失败日志保原，无中途GUI失败。
- 新window754/PID3483507/manager3483505、诊断Node3483508，exe/cwd/hash已核。初1714×1382/1×、152/512 base、center-glass64 target4096、AAon/.75/.0625/1、curve/particle/speed1、F0.04/rough0/blur0/rim.040/white/alpha0/sharp2/RRstart1/var0/EV+1、t1.28/frozen（当时非焦点），Vulkan DiscreteGpu/1941与一次有界surface重配正常，窗口保留。旧725核时PID3410969及Node3410970已无，exit0/manager真实process/stdout关闭，本轮未发关窗动作。

证据 `/tmp/pion-raytrace-sharpen-panel.7cTbrk/` 保存112初失败/修复与116最终、两构件、GUI/manager/identity、前后窗口、旧725收口及源码hash/whitespace；wrapper SHA-256 `2a9dc61383e8cacb30c36fee65ad796936a590b38c5afe32a218914693e4c8a4`。无新依赖/锁/素材/字体、截图/系统输入注入/剪贴板、联网安装、业务/认证/模型、提交发布。真实锐化0/2/10与AA/N/scale/opacity组合、分类/分组/滚动/关闭/resize/Ramp全采用、噪声/halo/方差/512 GPU/present/总峰值/平台及754正常退出继续任务38。

### 辉光 Ramp 亮暗语义纠正

用户明确辉光 Ramp 应从亮到暗，旧轴向距离模式退役并限原快照。三子任务并行修 shader/回归、目标语义及文档，父整合实际编辑器绘制标签。

- 取Bloom原2×2提取颜色c的曝光前相对线性亮度 `L=dot(max(c,0),(.2126,.7152,.0722))`，`x=1/(1+L)`，左0高亮/右1暗。257点LUT gain只在extract原maxRGB阈值/shoulder后统一乘RGB一次，保色相、flat1原效果、flatg增益g、zero/阈下无额外光。HDR亮度压缩避免高亮全挤到同一端；曝光和几何方向不参与输入。
- Blur h/v恢复标准dense Gaussian recurrence及原归一化，无profile/sqrtgain/距离权重，空间半径保持；Constant的1/256近似现对应亮度输入域。每个提取像素新增2次storage LUT读取，移除模糊中心/所有tap的LUT及sqrt，纹理访问、144B UBO/1028B buffer/帧纹理预算与display-only/history/真实发射体/Fresnel/玻璃/锐化/分类均保持。
- F12实际编辑器改为引用Glow目标的统一“亮→暗／辉光强度”提示，输出滑条标“强度”；补真实DrawCommand文案回归，修旧widget内重复的“中心→外缘”标签，防只改domain未改画面。其它6Ramp与全局倍率、Scene映射、节点/取消语义不动。
- 首119定向通过，补实际编辑器文案后光追lib120/bin0及六Naga通过，两份offline locked构件通过。无新依赖/锁或全仓/types/业务验证，共享纯库保持前快照；源码/数学、命令提交与真实视觉分别记账。
- 新window769/PID3511145/manager3511143/诊断Node3511146，exe/cwd/hash已核；初1714×1382/1×、live8base/center-glass64 target4096、seq74、AAon/.75/.0625/1、curve/particle/speed1、F0.04/alpha0/sharp2/RRstart1/var0/EV+1、t2.45/running，实际选中Curve32仅为用户状态观察，未由助手注入。Vulkan DiscreteGpu/1941及一次有界surface重配正常；旧754核时PID3483507/Node3483508已无、exit0/manager真实process/stdout关闭，本轮未发关窗动作。

证据 `/tmp/pion-raytrace-glow-luma.egg9NU/` 保119/120回归、两构件、GUI/identity/前后窗口/旧754收口、source hashes及whitespace检查；wrapper SHA-256 `5f1a8097fca0a42a54d532c8feec9678c61f5e936e6365d1df2a86a1ec8a071c`。新769保留；亮暗不同段Ramp实际采用/视效、阈值/色相/极亮与噪声/空间扩散、原UI全交互/512/GPU/present/峰值/平台及当前正常退出继续38。无截图/系统输入注入/clipboard/新素材或字体、联网安装、业务/认证/模型、提交发布。
