# GPUI P0：Wayland 初始连接失败处理决策候选

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

**状态：方案待实施与验证，G0 保持未完成。** 本文依据 [启动接线调查](gpui-p0-wayland-startup.md) 对固定发布源码 `gpui-pre`、`gpui-pre-platform`、`gpui-pre-linux` **0.3.10** 的只读复核；目标是 P1/P2 的实现和验收方案，尚无产品代码、真实连接或 GUI 结果。Linux 首轮仅允许原生 Wayland，失败报告后退出当前启动流程；X11/XWayland 和应用 headless 回退均排除。

## 决策与边界

1. 按用户决定，先推进常见的非空 `WAYLAND_DISPLAY` 原生 Wayland 启动路径；P2 接线以公开 `gpui_platform::linux(gpui::WindowingModes::WAYLAND)` 为候选，调用 `run` 才发生初始 attach。该允许集合独立于 Cargo feature 和最终构件检查；平台构造时的内部 headless 暂存也独立于允许应用以 headless 模式启动。避免 `gpui_platform::application()` 的默认全模式及 `ZED_HEADLESS` 分支。
2. P1 在任何真实 sidecar、SDK、用户配置和后台业务启动前建立有界的启动状态及诊断通道；P2 在对应真实阶段推进状态。失败提示采用与 Wayland 图形连接独立的路径：有启动终端时输出精简 stderr；桌面入口的独立报告器为待实现候选，须验证其本身独立于目标 Wayland 会话且无需网页容器。若无可用呈现通道，记录通道失败并非声称用户已看见提示。禁止借助 X11、headless 窗口或系统浏览器呈现错误。
3. 固定版本仅能把 **已确认的阶段** 与通用异常退出区分；在上游 fallible 接口及对应证据就绪前，缺少 launch 回执、panic 或子进程异常只报告“原生界面启动未完成”，原因未知。已完成的初始 attach 也只表示该阶段成功，窗口、GPU、首帧与应用就绪各需独立回执。
4. 要求 **每种已知初始连接失败可分类并安全地经 API 返回** 时，须向上游提出 fallible 改动并取得可审查的固定版本；上游合入不可及时取得时，另行决定并审查维护补丁或 fork。该补丁既涉及 `gpui-pre-linux` 内部选择/连接，也可能涉及 `gpui-pre` 的 `Platform::run` 与 `Application::run` 返回边界；单独包装 `linux()` 或调用现有模式切换 API 无法实现等价语义。本文仅确定需求和阻塞，尚未选定 fork、补丁或提交上游。
5. `WAYLAND_SOCKET`-only 兼容保留后续推进，当前**临时不支持**：缺少非空 `WAYLAND_DISPLAY` 时不会选择 Wayland，随后按禁止 headless 断言失败；错误 FD 解析也可能被忽略。提示启动环境暂不受支持、失败退出；禁止补写虚构 `WAYLAND_DISPLAY`、篡改 socket 或宣称 socket 无效。后续支持须先完成下述补丁、FD 所有权方案及验收；当前选择只确定推进顺序，后续支持范围仍待决定。若发布时仍有限制，Linux 发布说明须明确说明，发布范围由产品验收决定。

## 固定源码证据

发布源码路径均相对于 `gpui-pre-linux-0.3.10/src`、`gpui-pre-0.3.10/src` 或 `gpui-pre-platform-0.3.10/src`；可对照 [完整调查](gpui-p0-wayland-startup.md)。

| 位置 | 事实与后果 |
| --- | --- |
| `gpui_platform.rs:13-34`；`linux.rs:38-51` | `linux(WAYLAND)` 经公开 `linux_platform` 接收允许集合；默认 `current_platform(false)` 允许全部模式且读取 `ZED_HEADLESS`。公开设置可约束模式，构造过程本身仍可能失败。 |
| `platform.rs`（core）`:227-240, 303-365`；`linux/display_connection.rs:23-39` | `GraphicalEnvironment::detect()` 只读取显示变量；`select_backend` 为 crate 内部，仅在 Wayland feature、允许标志、非空 `wayland_display` 同时成立时选 Wayland。它既未探测继承 FD，也未连接。存在显示名、`guess_compositor()`、检查文件或 socket 路径均无连接成功证据。 |
| `linux/platform.rs:310-374, 392-421, 619-622` | 构造取得 activation token 和 `WAYLAND_SOCKET`、创建事件循环与执行器；`run` 在 launch 回调前调用 `connect_initially`。无可选 backend 时断言允许 headless；已选后 `connect` 的 `Err` 转为 panic。Wayland 连接错误后该路径没有尝试 X11。内部函数与连接类型非公开稳定入口。 |
| `linux/wayland/client.rs:210-239, 912-930, 969-991` | 构造时移除 socket 环境变量，解析继承 FD 并设置 close-on-exec；选中 Wayland 后有继承流则优先使用，否则用显示名及 runtime dir 构造路径连接，继而初始化 registry。有效非空显示名是当前选择条件，继承流只在选择之后消费；socket-only 因而无法到达 attach。字符串可解析及 `fcntl` 成功本身也未证明该 FD 对应健康的 Wayland 连接。 |
| `app.rs:208-215, 260-294`；`linux/platform.rs:459-530` | `with_platform`、`with_windowing` 可公开配置，`Application::run` 和 `Platform::run` 无初始连接 `Result`；运行后 `request_windowing` 有异步结果，与初始 attach 分属不同生命周期。 |

`linux()` 在单线程启动时机调用：构造会消费进程环境并可能触发事件循环等 `expect`；查询状态、能力目录与预检均保持纯元数据，避免提前构造平台或提前建立 Wayland 连接。上面仅为静态源码事实，后台线程、失败时句柄释放和 compositor 行为须另行验证。

## P1/P2 处理方案

### 阶段与消息

- 定义单次启动 incarnation，记录 `spawn-requested`、`child-spawned`、`platform-construction-started`、`run-entered`、`launch-callback-entered`、`window-created`、`first-frame-presented`、`application-ready` 等独立阶段；仅真实执行对应代码或拿到相应平台回执后推进。名称为协议候选，前几个阶段的消息本身只证明发送端代码走到该位置，具体平台回执须先核实 API。
- 上游源码表明在当前 Linux 实现中到达 `launch-callback-entered` 意味着初始 `connect_initially` 已返回；它仍未证明窗口、首帧、GPU 或完整服务就绪。实际产品使用该推断须固定版本并在获准后验证；其他平台各自定义。
- `spawn` 失败、进程 exit/信号、诊断通道 EOF、回执超时、报告通道失败各自保留真实结果。超时只表示等待超时；进程及 stdio 仍须观察实际收口，未知持续隔离。子进程退出后无回执依旧是阶段未知，退出码、缺失消息、panic 原文或 hook 均无权单独证明 Wayland 原因。
- 建立有界、版本化、单向私有通道，消息关联真实 child 和 incarnation；关闭多余继承句柄，拒绝旧实例迟到消息。状态消息使用白名单/有界字节，普通用户提示无原始环境、socket 路径、token、调用栈或任意 stderr。诊断详细信息另做脱敏与明确的用户可见/导出设计，写入位置、权限和保留策略待 P1 设计；初期可保持内存或 stderr，避免触及用户数据。
- 示例提示：**“原生界面启动未完成。请检查当前 Wayland 会话，或从终端启动以查看诊断。”** 在仅 socket 的明确准入限制命中时，可提示“当前启动方式暂不支持仅继承 Wayland socket”；这只陈述环境形态，不判断 compositor 或连接状况。诊断送达与实际呈现分别记录。

### 进程和生命周期

- 启动器/报告器与 GPUI 子进程的拆分作为候选，优点是 GPUI 崩溃后仍有独立错误输出路径；具体 launcher 生命周期、平台打包、退出码和桌面入口交互需 P1 验证，当前未实施。成功及失败路径均禁止自动重启、自动切换显示后端或暗中启动 sidecar。
- `WAYLAND_SOCKET` 是由启动方提供给目标进程所有权的 FD，设计拆分时须明确一次性传递、FD 号、close-on-exec、重复/关闭责任和 spawn 失败清理；同时保留 activation token 的正确所有权及单次使用。普通 `Command` 默认句柄继承策略未必保留该 FD；缺少可证明的移交方案时保守限制 socket-only，勿借探测、提前消费或伪造环境变量解决。报告器不得先连接 Wayland 以测试或占用该 FD。
- 任何失败均在实际 GPUI/子进程/stdio 及已启动资源真实收口后报告对应终态；若未来调整为提前启动 sidecar，则必须沿 P1 真实 pending 和退出依赖图收尾，超时及逻辑退出保留未知。优先把业务启动推迟到确认的合适阶段，仍须防范窗口与后续初始化失败。
- `catch_unwind` 或 panic hook 最多辅助生成通用启动异常；`panic=abort`、跨线程 panic、FFI 或双重 panic 等路径无法依赖 unwind 恢复。严禁按 panic 文本分类，禁止捕获后继续使用可能处于部分初始化状态的平台。选用前须分别审查 release profile、线程、hook、资源所有权和终止语义；外层进程退出观察也有自身 spawn/报告失败边界。

## Fallible 补丁要求与决策门

- 基于固定版本提出公开、明确所有权的初始启动结果：将无允许显示、继承 socket 解析/接收错误、socket connect、registry/protocol、平台构造及其他初始化错误区分到可维护的稳定错误域；未知及内部错误保留通用类别，详细 source 不直接进入用户提示。是否细分由上游 API 审查，禁止通过底层消息字符串推断。
- 后端选择须显式接受真实传入并成功接管的继承 socket 作为 Wayland 候选，保留现有 socket 优先语义；针对无效 FD 的错误语义、激活 token、关闭责任及已给 display 名的行为形成协议。处理同时存在 `DISPLAY`、`WAYLAND_DISPLAY` 与 socket 的场景时严格遵守允许集合，禁止失败后换 X11/headless。
- 在实际初始连接点向调用者返回错误，launch callback 只在成功后调用；检查是否需要变更公开 `Platform::run`/`Application::run` 或引入兼容的 fallible 入口。构造期 `expect` 需单独纳入 fallible 边界，避免只覆盖 attach。失败时部分注册事件源、连接、FD、线程及其他资源的真实释放须可审查和验证；缺证据保持未知。
- 先提交上游 API/兼容性方案并确定固定来源、补丁审查、许可及升级策略；若上游无法满足时间要求，受维护的补丁/fork 需另行审批、锁版本及回归，缺失则结构化分类能力和正式 socket-only 支持继续关闭。任何补丁都需分别验证 Wayland 连接、窗口/GPU 和后续断连，避免把初始 attach 的 `Result` 当作全生命周期成功。

## 验收矩阵与发布门

以下均待授权与执行；静态分析和历史类型检查并不替代实机：

| 场景 | 期望与证据 |
| --- | --- |
| 正常 Wayland、仅 `DISPLAY`、两种显示共存、`ZED_HEADLESS` | 实际 backend 与 launch 回执分开记录；失败明确退出，验证无 X11/XWayland 或应用 headless 回退；`ZED_HEADLESS` 对候选显式模式无权改变允许集合。 |
| 缺失/空显示名、无效/失效 socket、相对名缺 runtime dir、绝对路径 | 检查实际退出及真实阶段，提示与通道失败分别记录；上游补丁前不可声称已知具体连接错误分类。 |
| 继承 socket：仅 socket、同时有显示名、非法/已关闭 FD、无法接管、对端断开 | 在受控启动器中核 FD 移交、单次消费、关闭及子进程收口；未补丁时 socket-only 保持明确限制，补丁后才作为支持目标验证。 |
| spawn 失败、panic unwind/abort、信号、无回执、乱序/旧 incarnation、报告器失败 | 均按真实已知阶段和实际 exit/stdio 区分；未知原因保持未知，禁止重启及借超时宣布释放。 |
| 启动后 compositor 断连、窗口/GPU/首帧失败 | 与初始 attach 分开报告，验证真实生命周期及资源收尾；独立验收 GPU 路线。 |

分别审查 Linux 目标 feature 图、完整构件及动态加载，确认无自动 X11/XWayland 回退；错误报告路径也纳入零 WebView 检查。受限开发原型可在明确标注未知错误与 socket-only 限制后继续设计，实际启动及 GUI 必须单独获准。正式 Linux 发布需有可用且经验证的失败提示通道、无回退证据、所承诺环境的兼容性和已收口的失败生命周期；若签收要求结构化分类或 socket-only 支持，fallible 补丁及相应验收是硬门。完整许可、平台、性能与 G0 其他事项继续独立阻塞。

## 本次范围

本次仅只读复核固定 registry 源码及既有 P0 证据，新增本文；未运行 GUI、认证、模型、测试、类型检查、构建或安装，未访问用户数据。未实现启动器、修改上游或提交补丁；实际错误显示和收尾均待验证。
