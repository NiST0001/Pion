# GPUI 开发启动：冷暖收据

原始记录根：`/tmp/pion-startup.jtAePSUq/`。下列为不同隔离实验；未使用真实用户 profile、会话或凭据。旧截图的约 0.32 s 只归当时截图；本页的合成派发和 Node fixture 也都未测普通 `./dev.sh` 从命令到业务就绪的端到端耗时。

## Wayland：首次可见、玻璃与退出

`window/Final-exact/REPORT.md`：私有 KWin 60 Hz，真实诊断 launcher + sidecar、预建 Rust 二进制、临时跟踪构件。由合成派发起计，按同一 1280×800 窗口的非空 attach、commit 与 `wp_presentation` 反馈核对，未测物理显示。冷暖各一次，暖态仅复制同构件冷跑的两份 NVIDIA 缓存文件。此路径跳过默认 Node 构建和 SDK 预检，无业务连接。

| 样本 | 首次可见加载画面 | 首次可见玻璃 | `lens_main` 创建 |
| --- | ---: | ---: | ---: |
| 冷（空私有缓存） | 0.836 s | 269.202 s | 267.312 s |
| 暖（隔离种子） | 0.497 s | 1.197 s | 0.411 s |

- Vulkan 材质编译期间没有新帧回调请求、空刷新提交或缓冲区提交；仅有一枚已请求的加载帧回调到达。独立冷态早关样本走真实 `xdg_toplevel.close`，一次空缓冲区提交撤下窗口，KWin 同毫秒报告移除；无玻璃帧。进程仍等整个冷 worker 收尾，关窗后 267.213 s 才退出。
- 玻璃呈现后关窗：冷／暖的 KWin 移除窗口分别为 50.3／35.1 ms，进程正常退出分别为 37.079／37.601 s（均从收到关闭事件起计）。`exit-study/REPORT.md` 将约 37 s 定位在 toplevel 销毁与较晚的 Wayland surface 销毁之间；其后两个子进程屏障在 13 ms 内返回。具体阻塞调用待定位。
- **原 A1 基线**（`window/README.md` 的 qualified A1 段及 `window/A-{cold,warm}/summary.json`）：同一旧构件无加载帧，Rust `main` 至首个可见玻璃帧冷／暖 **309.588／1.666 s**；同步 `lens_main` 创建 **307.043／0.411 s**。沿用原计时起点；旧收据不变。

## 分项证据

- **Node**（`node-final/receipt.txt`）：真实 SDK 补丁预检与真实 Vite 冷建 **1.334 s**，暖命中跳过 Vite **0.201 s**。均含 fake app 检查，无 Cargo、GUI 或 SDK 会话。各次独立暂存；隔离回归覆盖安全绕过缓存以及仍然拒绝的输入／补丁错误。
- **Shader**（`compile-ab/REPORT.md`）：同一无窗 Vulkan fixture，A/B 各一次空驱动缓存，`lens_main` 创建 **399.178 → 268.540 s**（−32.7%）。八对帧的 RGBA、HDR、guide、raw R 四平面 SHA-256 逐一完全一致；两侧各 14 项 shader 测试通过。两项额外 GPU 断言在 A、B 对称失败：`four_finite_corner_lamps_reflect_on_the_session_card` 与 `wide_join_matches_measured_lip_and_filters_contact_source`；原失败保留。B 的源码和组装 WGSL 哈希与 Final-exact 对应；暖态 GPU 和既有 [Oneiron 性能记录](gpui-oneiron-120hz.md) 守各自范围，未验证 120 FPS 达标。
- **构建与告警**（`warnings/before.log`、`warnings/after-final.log`、`product-check/RECEIPT.md`）：定向检查原有 4 条 dead-code 告警，修后检查未再出现；精确工作树的锁定离线开发构建退出 0，零编译告警。该构件收据仅覆盖构建；诊断窗日志经过过滤，普通启动的 `ERROR` 仍需原日志定位。

## 后续：FUSE 工作树启动与临时关闭反射

- `/Misc` 工作树及截图中的暂存目录实际报告 `0777`。隔离 NTFS/FUSE 重放时，旧启动器在 SDK 预检与 Vite 成功后报 `Native Node stage ownership changed`，退出 1。修复后按工作树选择 POSIX 私有暂存区、保留 `0700` 与身份校验；相同挂载条件下冷建成功，`./dev.sh --branch feature/gpui-migration` 再次启动命中缓存。两次均到达替身应用并正常退出，使用真实 Vite 及补丁字节检查；SDK 根助手和应用进程使用替身。来源：`/tmp/pion-dev-stage-reflection.w7PeMPum/launch-proof/` 及 `$HOME/.pion-launch-proof.axzQjqPR/evidence/`。
- 开发窗口默认关闭玻璃的灯光 R 与后壁倒影 W。`optics/receipt.txt`（同一临时记录根）：Vulkan 实际读回的反射 RGB 全零；开启后灯光和后壁各有非零贡献。透射、玻璃覆盖与直视橙灯均有定向验证。在私有 KWin 中，未插桩开发构件提交 `1280×800` 材质帧，关联窗口收到帧回调，应用与诊断 sidecar 正常退出（`$HOME/.pion-window-proof.iYTYadn9/REPORT.md`）。该轮未加载真实会话、测量实际显示时间或 FPS；上表的冷暖耗时归此前完整光学快照。

### 暂存写入：`UNKNOWN: unknown error, write`

`$HOME/.pion-stage-write.LSDfqs1B/`：采样时 `/tmp` 尚有 10,080,280,576 B 全盘空间，该用户硬配额仅余 913,408 B；当时命中的 Node 缓存需还原 1,965,126 B。隔离的等容量 tmpfs 上，旧入口写 `main/agent-sidecar.mjs` 时收到 `ENOSPC`；独立的 `EDQUOT` 注入确认本机 Node 将该错误显示为截图中的 `UNKNOWN`。改用可信用户缓存目录后，最终 25 项启动器回归通过。用户随后一次普通启动确认私有暂存在 `~/.cache/`，Cargo 和 Node 均 ready，并已进入原生窗口。此后出现的设备丢失见下文。

## 后续：RTX 5090 驱动超时与兼容启动

用户截图中的开发进程 PID 945993 在内核日志中对应 NVIDIA Xid 109（CTX SWITCH TIMEOUT），随后 wgpu 30.0.1 在 `Device::poll` 报 `Parent device is lost`。此前 Node、Cargo、诊断握手和 1714×1382 首帧提交均已通过，具体触发超时的 GPU pass 待定位。若 poll 首次观察到这条已知设备丢失错误，宿主停止提交并保留原设备和进程，其他 panic 沿原路径传播。

下列收据对应此前启用设备特例的构件：当 Wayland 窗口选中 NVIDIA 独显 `10de:2b85` 与驱动 `NVIDIA 620.73.04` 时，未设置 `PION_NATIVE_FORCED_COLORS` 也会走黑底高对比。按用户后续要求，该自动切换已移除；当前版本仅在显式设置 `PION_NATIVE_FORCED_COLORS=1` 时使用这条路径。常规材质的超时仍待定位，见[开发说明](../../development.md#光追开发窗口linux-wayland)。

`$HOME/.pion-dev-gpu-loss.WvuhxrM3/selected-chat.M34GRAc8/`：锁定离线开发构件 `733968df49f4…`，真实诊断 launcher 和诊断 sidecar，私有 KWin、1714×1382、scale 1、`scene` 本地 Chat。两个外观变量均未设置。首个预检因测试环境遮蔽 GLVND 而在创建 Vulkan instance 时停止，窗口与 sidecar 均未启动。保留系统驱动元数据后，`selected-02/adapter.json` 核对唯一 Vulkan 设备，产品日志记录自动选择和 `forced colors; optics uninitialized`。
- 从派发至完整高对比帧提交标记 1.035 s；随后观察 8.022 s，17 个完整尺寸缓冲区提交均收到合成器帧回调，跨度 7.57 s。无新增 Xid，隔离外观文件字节原样保留。
- 对同一窗口正常关闭；窗口移除、诊断 sidecar、原生进程、launcher 和私有 KWin 的退出均已核对，再释放 GPU 锁。收据：`frames-02.json`、`selected-02/exit.json`。这次覆盖自有高对比诊断窗；真实业务、普通玻璃及物理显示另验，未采集 `wp_presentation` 或 FPS。

## 关闭自动高对比后的黑窗：启动顺序对照

2026-12-02 06:13:23.535217 +08:00，内核记录 PID 1393306 的 NVIDIA Xid 109 / CTX SWITCH TIMEOUT。对应开发启动已输出普通玻璃 `shared glass/GPUI frame submitted at 1714x1382`：记录点在原队列 `present` 返回之后。该次运行缺少逐帧设备完成与实际呈现记录。与优化前冻结源码对照，单次 surface acquire 的 1000 ms 和诊断握手的 5 s 均已存在；新增的 worker 等待由完成事件唤醒。

私有记录根 `$HOME/.pion-start-order.7mbqLPTj/`。A 在第一次 underlay 上由主线程同步构造，B 保持加载画面→暂停→原设备 worker→唤醒。两组沿用当前材质构造、设备检查和退出屏障；Oneiron 对照共用同一条仅诊断用的普通对话入口。真实 launcher 和诊断 sidecar、独立空 HOME、1714×1382、scale 1，两项外观变量均未设置，仅向应用暴露 SwiftShader CPU Vulkan。无业务数据或物理 GPU。

- **首轮布局缺陷（已修）：** `oneiron-A-stack/app.log` 定位到 `RootView::sync_terminal_surface`：编辑器已持焦点，隐藏终端却在第一棵键盘派发树建立前调用 `Window::context_stack()`，触发 GPUI 断言。现在仅当焦点确属已绘工作区的子控件时才查终端上下文；隐藏已聚焦的终端仍释放焦点。修复后 `fixed-A` 到达主线程上的材质入口，按既有 CPU 适配器检查退出。
- **交接（拒绝路径）：** `fixed-B` 在 worker 得到同一适配器错误后完成 join、刷新和唤醒；同一个 surface 先后提交加载和错误画面，原队列两次给出工作完成回调。私有 KWin 虚拟后端缺少输出渲染设备，两个 `wp_presentation_feedback` 在服务端均为 `discarded`。关闭对应窗口后核对 surface 销毁；两组均记录 GPU 收尾及 sidecar、原生进程、launcher、KWin 实际退出后才释放锁。应用退出码 1 对应预期的材质拒绝。
- **验证边界：** 工作树锁定离线构建和首轮焦点、worker 唤醒／晚到等待、显式外观的定向回归通过。该轮只在对照构件启用前台同步，当时的产品仍保留加载画面与后台初始化。这里修复的是材质构造**前**的断言；RTX 事件已越过首个普通帧的宿主提交。普通材质的完成、同帧呈现与随后帧仍待安全的独立硬件取证。未重跑共享 RTX 事故场景。

### 07:17 普通启动再次丢失设备

2026-12-02 **07:17:36.371213 +08:00**，内核为截图中的同一 `pion-native-dev`（PID `1564439`）记录 `NVRM: Xid 109 … CTX SWITCH TIMEOUT`。已核对当时在运行的可执行文件与开发目标的设备号、inode 和 SHA-256（`e052b4d5de0a…`）。这是独立于 06:13 PID `1393306` 的一次启动。记录：`$HOME/.pion-device-stop.SByQIDJK/{kernel.log,product,incident.json}`。

终端先记录 `shared glass/GPUI frame submitted at 1714x1382`，随后出现 `graphics stopped: GPU completion unknown: device lost (Unknown: Device is lost)`。前一行取自首个普通帧的宿主 `Queue::present` 返回；后一行中的原因由原设备丢失回调锁存。GPU 完成状态未知，退出路径停车并持有原资源，窗口已停止绘制。现有记录缺少同帧 GPU 完成、合成器呈现和随后各帧的序号；故障帧与具体渲染 pass 仍待定位。本次仅读取既有内核事件及核对源码，未操作该进程、用户会话或桌面，普通配色沿用原设置。

### 局部回退：恢复首帧同步初始化

按用户选择，开发工作树已撤回先提交加载画面、再交给后台线程准备材质的顺序。首次预绘直接布局工作区，首帧 underlay 在窗口线程上使用原设备与队列同步构造所选材质；冷缓存编译可推迟窗口显示。原有设备丢失观察、首帧 `present` 后的业务准入与 GPU/子进程退出屏障保留。玻璃着色器、自动高对比关闭策略和暂存修复保持原样。

`$HOME/.pion-foreground-restore.b35ZH0vb/`：Rust 1.98.1 锁定离线构建成功（`build/out/pion-native-dev` SHA-256 `2c3645abe96d…`）；`regression/tests.log` 中首布局焦点、关闭、反射开关三项通过，`node/tests.log` 中三项源码契约通过。该构建环境未连接物理 GPU 或桌面。回退之后的普通启动见下。

### 08:18 回退后仍有黑窗：按 PID 核对

2026-12-02 **08:18:06.779214 +08:00**，内核为 `pion-native-dev` PID `1691909` 记录 NVIDIA `Xid 109 / CTX SWITCH TIMEOUT`。磁盘开发目标在 **08:18:00.873875 +08:00** 更新，与上节同步初始化构件逐字节一致（SHA-256 `2c3645abe96d…`）。核查时该 PID 已消失，缺少活进程映像哈希；可用日志也缺少该 PID 的逐帧 GPU 完成和合成器呈现。用户在回退后仍见黑窗；07:17 的宿主提交回执只归当时的进程。

**共用渲染路径的离线检查：** 取当前工作树的普通玻璃、磨砂、最终合成、默认海面及 GPUI 矩形／单色字形着色器。用锁定的 Naga 30.0.1 按 Vulkan 后端逐入口编译，分别检验反射关与默认全反射。三组编译设置下共 36 个应用变体，原编译器有 21 个被 Vulkan 校验器以 `VUID-StandaloneSpirv-None-10684` 拒绝：显式内存布局标注出现在工作组或函数局部变量的类型上。玻璃主计算、磨砂首级、最终合成的两个阶段和两种 GPUI 顶点着色器均有命中。磨砂后续缩小与默认海面的两个阶段通过。该缺陷跨启动顺序；校验器未记录事故 GPU 最后执行的指令。

在独立编译器副本中，先限制标注范围：磨砂和最终合成转绿，玻璃着色器中的 `Primitive` 同时用作缓冲区记录及局部变量，仍报错。再分开带布局的缓冲区类型与局部值类型后，36/36 个应用变体和 3/3 个最小双用途类型对照通过同一校验。对两组无调试信息的 24 对应用产物核对了资源绑定、缓冲区布局及去除类型复制后的指令与操作数。此为离线编译结果，未执行像素对比或窗口呈现；候选只覆盖该类型范围，未接入开发程序。保留普通材质、原驱动保护和原依赖。后续优先验证编译器修正的覆盖范围与输出，再在安全的独立环境关联 GPU 完成和实际呈现。

原始记录：`$HOME/.pion-render-audit.oxmWBAGl/` 下的 `audit/{kernel,identity}`、`result.json`、`emit/split-writer.patch` 和 `emit/out/pair-check.json`。本轮未启动 GPU 工作或桌面窗口。

### 编译器修正接入开发构建

GPUI 和独立渲染器的 Cargo 根现在都选用[固定 Naga 源码补丁](../../../native/naga/PION.md)。SPIR-V 1.4+ 的常规图形／计算着色器分别生成带显式布局的缓冲区类型与局部值类型；整条记录的读写沿逻辑类型复制。WGSL、光学采样、分辨率、普通配色、适配器准入和原设备退出屏障保持。依赖版本及上游许可保持，宿主 Cargo 缓存未改写。

- Rust 1.98.1 锁定离线构建成功，私有开发构件 SHA-256 `9a6afdba068a405f72452edd9c89a695671ce5e60459de32782cc8733806bc76`。首布局焦点、关闭和显式反射三项通过。普通启动器沿本工作树构建；此轮没有覆盖用户此前的开发二进制。
- Vulkan 1.2 / 1.3 的两组离线检查中，每组 44 个应用着色器变体从上游 **24/44** 到 **44/44**；含普通玻璃反射开／关、磨砂、合成、海面与 GPUI 图元。在先前 24 对应用产物上，资源布局与去除逻辑类型复制后的指令、操作数一致。独立的两行矩阵 uniform、binding array 对照保原字节。在 Vulkan 1.0 / 1.1 两组配置中，44 个应用变体均保原字节，各保留原有的三项显式布局校验失败；这些旧目标不在本次修正范围。
- SwiftShader（单一 CPU ICD、无显卡节点、无窗口）实际执行了缓冲区／工作组／函数之间的记录读写和产品 `frost_seed`。等对应提交与映射完成后，**612 条记录的有效字段、153 个非均匀 RGBA16F 像素**均与独立参考值逐字节一致，含跨工作组与右／下边缘。测试进程及私有命名空间退出后释放独占锁。该读回覆盖布局转换和磨砂首级；完整玻璃帧和合成器呈现仍待安全的独立验证。
- 收据：`$HOME/.pion-layout-fix.JQQGfGse/{verified.json,final/all.log,tests/two/all.log,software/round-01/result.json,extended/out/product-final/extended.json}`。本轮未启动共享 RTX 或桌面业务窗口。

### 09:07 编译器修正后仍丢设备

截图中的 PID `1814005` 先打印 1714×1382 的首个完整帧宿主提交，随后记录 device lost。内核于 09:07:33.196218 +08:00 对同一 PID 报 `Xid 109 / CTX SWITCH TIMEOUT`。普通开发目标于 09:07:16.070039 +08:00 更新，磁盘文件与上节布局修正构件逐字节一致（`9a6afdba068a…`）；09:08:46 核查时该 PID 已消失。时间差仅关联两个事件。此实例缺少故障提交序号和匹配的呈现反馈，故障阶段未知。上节的独立磨砂测试与编译器修正均保留。

**开发默认玻璃路径：** 旧版向完整模块传反射关闭常量，关闭了外部 R/W 的语义求值，但 Vulkan 模块仍带 128 项灯源工作组数组及整套后壁／灯反射代码。[构建器](../../../native/raytrace/build.rs)现在从同一 WGSL 生成两个模块；[材质管线](../../../native/raytrace/src/lens_preview.rs)按原外观选项直接选择。普通关闭路径仅留聊天的两个工作组掩码字，保内部反射、磨砂、采样顺序、覆盖率及独立直视灯。开启反射的 WGSL 与上版逐字节相同，三组 Vulkan 编译设置的完整模块产物也相同。普通路径在无调试信息的 Vulkan 1.3 配置下由 105,495 降至 36,851 个 SPIR-V 字，含后端辅助函数由 189 降至 76；三组配置均通过目标校验。这里量的是送往后端的程序，驱动原生分配和超时成因仍待确定。

**执行结果：** 在仅 SwiftShader 的无显示、无硬件节点环境下，使用实际黎明海面、完整磨砂金字塔、玻璃主计算和最终显示合成，放入合成的切角 Composer、会话卡、气泡、前景玻璃及有限橙灯。以旧完整模块的关闭常量作为对照，两套尺寸（83×59、1714×1382）和直视灯关／开共四对，对每次原队列提交等完成再读回。HDR 与覆盖键、反射与覆盖率、几何 guide、BGRA 显示颜色四个平面逐字节相同；1714×1382 下指定灯芯的红色通道从 13 升到 232。新旧两臂在软件设备上都完成。本测试覆盖材质输出，无 GPUI 文字／交换链／合成器或业务数据。

离线开发构件 `b597f61742bb549801174e3c6ee6609d36820022ce62f698c5a15d25e95a44e9` 含两个已核 WGSL 模块。启动日志会指明实际模块。发生完成未知时，额外记录普通材质提交调用数、返回数和原有非阻塞 poll 最近实际观察到队列为空时的材质序号；`None` 表示无此观测。没有新增 GPU 查询、等待或提交，也不改设备准入及关窗屏障。未覆盖用户二进制，未启动共享 RTX 或业务桌面窗口。截至该轮收据，尚未取得同一普通窗口的设备完成与呈现记录。

原始收据：`$HOME/.pion-ordinary-loss.drD4ZXlb/{incident/identity,incident/kernel,verified.json,spv/results.log,software/final/run.log,software/final/result.json,product-final/all.log}`。

随后用户确认普通窗口已可正常打开，启动可用性按用户反馈收口。先前 Xid 109 的具体 GPU 提交和指令仍未知；后续输入框材质修正与反射性能单独跟踪。
