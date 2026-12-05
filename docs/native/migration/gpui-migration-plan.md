# GPUI 原生前端迁移实施计划（历史）

> 下文按阶段保留原计划、入口、许可与证据。当前仅 GPUI 前端，旧 Electron 对照和开发入口已退出；候选包与正式发行仍阻断。现行边界见 [GPUI 切换台账](../gpui-transition-ledger.md)。

> **#86 范围变更：** Electron 与 GPUI 均退役独立 `/agents` 工作流；下文的工作流接入、角色 worker 与验收项仅记录旧规划，不再执行。普通子代理、任务历史及 `/verify` 保留，旧工作流数据原地保留。

> **后续历史注记：** 用户当时选择移除原有 GPUI 界面实现，从纯色背景开始重建。业务 UI 暂停；P2–P7 阶段的界面实现与验收描述及集中收据均限各自旧快照，重建时逐项重新接线与验收。Node 后端、协议及纯模型保留，发行许可门沿原计划。详情见 [背景重建记录](../../gpui-ui-background-reset.md)；当前二进制尚未构建，本轮未运行测试、类型检查或 GUI。

> **计划快照状态：迁移实施中；P1/G1 headless 已验收。** 本文确定迁移目标、工作包和验收门；当前应用仍为 Electron + React。P0 已建立隔离候选探针和合成样本；用户已授权隔离目录下载候选 Rust 工具链、GPUI 与 `alacritty_terminal` crates、生成锁文件及非 GUI 定向构建与合成测试。GUI、认证、模型请求、用户数据、应用安装和发布分别遵守既有授权规则。

## 1. 已确定的目标

1. **桌面前端采用 GPUI，优先复用 GPUI Kit 的组件与基础交互。** 首轮保留 Node 业务服务和现有 pi SDK 会话运行时。
2. **彻底移除浏览器面板。** 删除面板、地址栏、导航状态、菜单入口、快捷入口、Dock 叶节点及其专属设置。
3. **插件商店改为 GPUI 原生界面。** 目录、搜索、筛选、详情、已安装、安装和卸载均由原生组件呈现。
4. **最终交付物去除所有 WebView。** 覆盖普通浏览、插件商店、认证、帮助、隐藏页面、弹窗和错误回退；排除以 Wry、gpui-webview、CEF、WebKitGTK、WebView2、WKWebView 等方式重新嵌入网页。
5. **Linux 原生 Wayland 为首轮目标。** 先推进常见 `WAYLAND_DISPLAY` 路径，socket-only 兼容保留后续；X11/XWayland 兼容路线移出首轮范围。Wayland 初始化失败时明确报告并退出相应启动流程。
6. 普通会话的合法网页链接和插件网页详情，经用户显式激活后交给系统浏览器；认证沿所属提供商的显式登录流程处理。
7. 保留 Pion 已有主题、动效、阅读体验和操作安全语义；浏览器功能删除属于明确的产品范围变化。
8. Windows 与 macOS 均纳入交付范围；Linux 优先，Windows 和 macOS 分别完成适配与实机验收后发布。Windows 的现有支持与质量门继续保留。

### 1.1 范围边界

- GPUI 客户端从首个原型开始保持零 WebView。现有 Electron 版本可作为独立对照实现；最终 GPUI 安装包退出 Electron/Chromium 宿主。
- 系统浏览器是用户显式打开的独立应用。Pion 自身窗口、受控宿主和安装包保持原生实现。
- 保留 `node-pty`、pi SDK、现有扩展/MCP 运行机制；后端 Rust 化与 SDK 升级分别评审。
- [Pi Durable 迁移方案](../../pi-durable-migration.md)继续独立推进；本计划先以当前运行后端建立桌面服务端口，避免同时替换 UI、传输和执行引擎。
- ComputerUse 保持受限开发功能定位，已有实验开关、逐次许可及未知状态隔离持续生效。
- P0 已按用户同意的调整收尾，候选探针及未闭合发行风险单独记录；P1–P7 按各阶段退出门实施和验收。

## 2. 工作树与实施纪律

- 实施分支：`feature/gpui-migration`。
- 当前工作树：主项目下 `.pion-worktrees/feature-gpui-migration/`。
- 主工作树及其他 worktree 的未提交修改保持原样；需要吸收变更时先核对实际提交和依赖，再显式选择。
- 按独立可验收工作包提交，代码移动、行为变化和依赖升级尽量分开；每个提交保留清楚的回退边界。
- 并行分工按文件与职责划界：Node 宿主/协议、GPUI 基础/聊天、原生商店/网页退出、终端/系统能力。共享 schema、入口装配、根构建配置由集成人统一协调。
- 运行原型时独立设置应用数据、Agent 根、会话、包配置、缓存和日志目录。按第 9 节路径矩阵传到全部 Node/SDK/CLI 派生进程，核对实际生效路径及继承环境。
- 认证默认使用 fixture 或禁用状态。隔离目录登录与受控复用原认证源均需另行确认；凭据复制、软链接、自动迁移及静默刷新原源均排除在默认流程外。
- 迁移期间同一真实会话、配置和账本仅有一个 writer。默认独立 profile；旧版、CLI 或其他 writer 尚未共同接入准入协议时，继续使用独立数据根，共享写入保持关闭。
- 每个工作包遵循 [AGENTS.md](../../../AGENTS.md) 和 [功能约束](../../feature-contracts.md)。源码相关行为落地时同步协议文档，当前功能说明继续描述实际实现。

## 3. 现状与迁移映射

以下路径以当前 worktree 为准；新目录安排见第 4 节。

| 当前入口 | 目标处理 | 重点保留 |
| --- | --- | --- |
| `src/main/index.ts` | 拆出宿主装配，GPUI 接管窗口及系统能力 | 服务生命周期、退出顺序、通知来源 |
| `src/main/agent/agent-bridge.ts` | 保留 Node 运行协调，抽离 Electron 对象 | 后端池、权限、FIFO、身份及真实收口 |
| `src/main/agent-runtime.ts`、`agent/runtime-host.ts` | 保留会话级 SDK 进程 | factory、信任、扩展身份、私有回执 |
| `src/shared/pion-api.ts`、`ipc.ts`、preload、领域 IPC | 提炼版本化桌面协议，保留过渡适配层 | 参数校验、owner、异步结果归属 |
| `src/main/projects.ts`、各设置 Store | 注入明确的数据根与发布服务 | 原子保存、坏读保源、退出等待 |
| renderer 的 `agent/reducer.ts`、`timeline.ts` | 按域移植显示投影，使用同一事件 fixture 对照 | 消息身份、空 final、历史/live 合并 |
| `features/chat/`、阅读与分页 hooks | GPUI 聊天界面及独立导航状态机 | 草稿、选区、历史、动效、阅读意图 |
| `utils/dockLayout.ts`、布局 hooks | 原生 Dock 及新版布局 schema | 稳定面板实例、顺序、比例、显隐 |
| `features/browser/`、`BrowserNavigationContext.ts` | **删除浏览器能力及专属实现** | 普通链接改走受控外部打开 |
| `features/capabilities/PluginStoreModal.tsx` | **原生插件商店，删除网页标签和 guest** | 目录、已安装、手工源、安装/卸载 |
| `src/main/plugin-manager.ts` | 保留包管理领域逻辑并补强校验与收口 | 原包配置、显式动作、来源与结果 |
| `src/main/browser-security.ts`、`src/shared/browser.ts` | 按职责退役 guest 代码，提取通用 URL 规则 | 其他窗口和系统外链安全门 |
| `terminal-service.ts`、`TerminalPanel.tsx` | Node 保留 PTY，GPUI 接原生终端模拟器 | 打开时 cwd、隐藏保进程、真实关闭 |
| `system-notifications.ts`、主题与系统对话框 | 复用纯格式化逻辑，替换平台适配 | 所属运行、隐私提示、显式用户动作 |
| `native/computer-use/` 与其宿主 | 保留 helper，重建宿主许可绑定 | Portal、原图边界、taint、实际释放门 |

## 4. 目标架构与目录建议

```text
GPUI 原生客户端（Rust）
  ├─ 共享组件、主题、Dock、焦点与无障碍
  ├─ 项目/会话、聊天、Git、原生插件商店、原生终端
  ├─ 平台端口：窗口、剪贴板、文件选择、通知、系统外链
  └─ 版本化私有本地通道
          ↕ 请求 / 响应 / 事件 / 快照
Node 业务 sidecar
  ├─ 运行与会话协调、权限、计划、队列、能力开关
  ├─ 项目/Git、配置、账本、插件包管理、PTY
  ├─ 既有 pi SDK 会话进程与独立工作流 worker
  └─ 既有 ComputerUse 原生 helper（开发门保持）
```

### 4.1 职责

- Node 持有执行、权限、持久存储和实际资源生命周期的权威状态；Rust 持有显示、焦点、选区、滚动、草稿及交互意图。
- 每个状态域明确单一 owner。SDK 会话历史仍是会话事实源，Pion 操作记录及账本保持原职责。
- 领域服务通过宿主端口发布事件、请求系统能力；通过注入路径替换 `app.getPath`，通过事件 sink 替换 `webContents.send`。
- 所有授权和执行准入继续由后端独立检查；Rust 端的 disabled、隐藏和选择状态只表达界面资格。
- Electron 适配层仅作迁移期对照接线，最终 GPUI 发行链路仅装配原生宿主与 Node 服务。

### 4.2 建议的新增布局

以下均为待创建路径，P0 确认后再实施；首轮采用单个 GPUI package，按增长需要拆分 crate。

```text
native/gpui/
  Cargo.toml、Cargo.lock、rust-toolchain.toml
  src/
    app.rs、main.rs
    platform/       # 系统能力、Wayland/Windows 适配
    protocol/       # 生成类型、校验、连接与事件接纳
    features/       # 聊天、项目、Git、商店、终端、设置
    components/、theme/
  tests/            # 定向协议与 UI 状态回归
src/host/
  sidecar-entry.ts  # 独立 Node 入口
  host-ports.ts    # 路径、事件及系统能力接口
  transport.ts     # 本地通道与生命周期接线
src/shared/desktop-protocol/
  ...              # 跨语言 schema 与生成入口
```

现有领域源码先留在 `src/main/`，逐项解除 Electron 运行时依赖，减少无关搬迁。Node 入口和共享模块继续生成可直接执行的 ESM 文件；系统 Node 的真实磁盘路径与 Windows 路径另行校验。

## 5. 跨语言协议与生命周期

### 5.1 协议工作项

| 项目 | 要求 |
| --- | --- |
| 单一 schema | 从现有 API 清单提炼协议，生成或核验 TS/Rust 类型；两端均有运行时校验 |
| 启动握手 | 协议版本、支持的消息族、所属进程/连接代际；版本冲突可见失败 |
| 传输 | 优先继承式私有管道；长度分帧、有界读取、独立 stderr；本地 socket 路线另评平台权限 |
| 请求身份 | 请求 ID、所属连接/窗口 incarnation、领域 target；操作前登记真实 pending |
| 领域 target | 按领域携 cwd、session path/ID、backend/client、run、revision/generation；实际 owner 由服务维护 |
| 事件 | 有序序号、真实来源与修订；快照和增量共享接纳规则，空 final 保持权威 |
| 数字和路径 | 大整数、UTF 索引、时间、精确路径和空值建立明确编码，拒绝截断或模糊比较 |
| 数据预算 | 沿既有正文、图片和工具预算设置消息族上限；历史通过真实分页传送 |
| 背压 | 控制/ACK 与正文独立持槽，预留控制容量；可合并显示增量须保正文和终态，断档显式触发显示同步 |
| 错误 | 区分拒绝、已接纳、送达未知和资源收口；诊断与用户安全提示分离 |

随机 token、nonce 和请求 ID 仅作关联。通道所属、进程关系、窗口生命周期和实际权限策略共同承担准入校验。

### 5.1.1 owner 登记与通道准入

- Rust 宿主持有实际窗口生命周期；Node 依据受控启动及私有连接建立 owner 登记，RPC payload 中的窗口/owner 字段只用于比对。
- 业务请求绑定接收连接的真实上下文，禁止调用方自行登记任意 owner 或会话映射；窗口创建、销毁和重连各有独立 incarnation。
- Unix 仅向所属进程传递指定 FD，其他句柄保持 close-on-exec；Windows 明确限制继承句柄。SDK、包管理器及工作流子进程仅继承各自 stdio，拒绝继承桌面控制管道。
- 断连由原 sidecar 接管实际收尾。新宿主须先确认旧 sidecar、SDK writer 和相关 stdio 收口，才准入替代 writer；未知锁/运行标记跨宿主重启仍保守保留，禁止按 PID、年龄或重启清除。

### 5.1.2 控制进度与饱和策略

- 控制、撤权、终态和内部 ACK 使用独立容量及优先级；采用独立管道或具备明确进度保证的分帧复用，避免大正文阻塞控制。
- 队列饱和时限制新任务准入、合并合格显示增量或报告显示断档；真实权限请求、撤权和内部 ACK 保留所属状态，禁止静默丢弃。
- UI 发布资格退休后，原 runtime/helper 的所属 watch/unwatch、取消响应及释放 ACK 继续处理；清理进度独立于已销毁界面的消费速度。
- 控制通道失效或 ACK 未知时保持真实占槽及隔离，拒绝以清空队列模拟收口。

### 5.2 保持的执行语义

1. 每次异步返回再次核对所属连接、cwd、会话、backend/client、run 和代际；A→B→A 的旧回包保持退休。
2. 断连立即撤销结果发布资格及窗口交互许可；已派发操作留在原 owner 下继续收尾，送达未知项保守隔离。
3. 重连快照只恢复显示。模型输入、工具、权限、任务和计费均沿原执行收据处理，禁止连接恢复时自动重放。
4. FIFO 按所属 `agent_settled` 加全部实际 RPC、检查点、完成监听器收口逐条推进；任务面板状态与队列门分开。
5. 取消、等待超时和 UI 关闭只推进相应意图；原进程、stdio、文件事务和底层请求的实际 pending 继续持槽。
6. 相同请求的重取仅返回同 owner 已确认的结果或未知状态；禁止以通用重试机制重复执行模型和工具副作用。
7. 私有 widget、子代理显示包和 usage 在通用正文/UI 前消费，保留来源校验和单次计费语义。

### 5.3 关闭顺序

关闭新准入、撤销窗口交互/原图交付许可 → 按真实依赖并行发起 SDK、PTY、helper 的停止与自有输入释放 → 持续处理所属内部响应、watch/unwatch 与释放 ACK → 汇合实际 RPC、检查点、文件事务、SDK stop、进程 exit/stdio close、helper/PTY 释放 → 最后关闭所需通道及 Node 服务。

P1 先列出实际收尾依赖图，避免用统一串行顺序造成 RPC 与 helper/内部 ACK 互等；撤权后仍允许完成自有资源释放。未知收尾保留隔离与诊断；操作系统进程退出观察、SDK 轮次结束和远端收费状态分别报告。复用 `src/main/process-exit.ts` 的共享停止 Promise 与原独占门。

### 5.4 ComputerUse 迁移硬门

- 原始捕获/模型图片保留在受控后端；UI 通道仅接纳沿原预算核验的独立预览（至多 512 px/边、96 KiB），绝无原图透传。
- capture、历史图 upload/egress、control/display 许可分别绑定实际窗口 incarnation 及 scope；Node 独立校验真实 factory/client/backend/root/run 来源和执行层权限。
- 保留交图前持久 taint、SDK append/私有 ACK、后续历史图 egress，以及每次实际 provider 请求、重试和自动认证/摘要/压缩的 facade gate；显式登录沿原规则。
- 同账户桌面协调 marker 继续按原真实桌面作用域共用，profile 隔离保持其独占语义；Portal 来源选择和逐次风险审批继续独立生效。
- 保留 PipeWire/FD/线程、输入释放、GPU 同步完成与实际 helper exit/stdio/账本/协调 FS 的关联释放凭证；同步完成未知保持隔离，失败路径禁止自动重拍或重放输入。
- 上述门逐项验收前，新宿主相关路径保持关闭；真实模型交图、输入控制与跨平台兼容分别获准验证。

## 6. 阶段安排与退出门

```text
P0 基线、固定依赖、契约清单
  ├─ P1 宿主解耦与 Node sidecar
  └─ P2 GPUI 原生 Wayland 原型
       P1 + P2 → P3 聊天与阅读纵切 → P4 业务功能对齐
       P1 + P2 → P5 浏览器退出与原生商店
       P1 + P2 → P6 终端与系统能力
       P3 + P4 + P5 + P6 → P7 数据、性能、发行与退役
```

P0 的盘点与方案设计可并行；用户已批准隔离目录内的依赖下载、锁文件生成及候选定向构建测试。其他执行验证分别取得授权。每阶段产出实际完成项、静态检查、已执行验证、未执行验证、阻塞和后续决定。

### P0：固定基线与技术可行性

**产出**

- [x] 建立[当前功能矩阵](../history/gpui-p0-feature-matrix.md)：保留、明确删除、原生替换、实验性待验收；唯一明确删除的产品能力为内嵌浏览器及所有网页容器入口。
- [x] 盘点完整 [`PionApi`](../history/gpui-p0-api-inventory.md)：系统能力、只读数据、持久变更、Agent 控制和事件分别归类。
- [x] 固定可追踪的 GPUI/组件/Rust 候选、平台 features、探针锁及上游来源；Linux 非 GUI 编译已验证，产品锁、各平台实际构件与兼容性留待 P1/P2/P6。
- [x] 盘点直接/传递依赖、字体和图标许可并记录未知及隔离方案；用户同意将未闭合项作为发行硬门，来源未核清的素材须经替换或授权及构件核验，fork/补丁另行批准。
- [x] 确定 Linux 仅允许 Wayland 的候选接线，完成[非 GUI 探针](../history/gpui-p0-wayland-probe-update.md)及依赖图盘点；常见 `WAYLAND_DISPLAY` 路径优先，真实启动、失败提示和无回退留待 P2 验收，socket-only 兼容保留后续。
- [x] 选定 Node 随包及维护安全更新，记录 SDK 可执行路径、PTY ABI、资源布局和各平台风险及验证方案；实际接线和构件留待 P1/P6。
- [x] 准备首批合成流式事件、长代码、变高消息、附件、终端及旧布局 fixture，记录性能比较方法；完整 adapter 和 replay 留待后续。用户决定暂不设置性能数值目标。
- [x] 评估富文本跨块选区、IME、变高列表和终端方案；用户选定 `alacritty_terminal`，Linux [联合探针](../history/gpui-p0-terminal-replay-evidence.md)已有非 GUI 编译及有限合成 VT 回放，实际交互与各平台接线留待 P2/P6。

**P0 证据与待决**：详见 [版本与许可候选](../history/gpui-p0-selections.md)、[隔离构建探针](../history/gpui-p0-probe-evidence.md)、[传递许可清单](../licenses/gpui-p0-license-evidence.md)、[跨语言协议候选](../history/gpui-p0-protocol.md)、[性能阈值提案](../history/gpui-p0-performance-targets.md)、[样本校验](../history/gpui-p0-fixture-evidence.md)和[数据根初查](../history/gpui-p0-paths.md)。Linux GPUI 与终端联合候选已完成隔离依赖解析、非 GUI 编译和合成 VT 测试；Windows 及 macOS 图已跨主机解析，平台编译和完整许可审查仍待完成；性能数值目标按用户决定暂不设置。

- GPUI Kit 发布包 `0.8.1` 的源码元数据指向提交 [`99576db`](https://github.com/longbridge/gpui-kit/tree/99576db58ec8103417c41a092e891b4022d24e7e)；其[工作区依赖声明](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/Cargo.toml)固定 `gpui-pre` 与 `gpui-pre-platform` 为 `0.3.10`，并声明 `x11` 和 `wayland` features。[Cargo feature 合并规则](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)要求核查实际选用组件的完整传递图；直接依赖关闭默认 features 本身不足以消除其他依赖启用的 feature。依赖/构件包含 X11 与运行时自动回退需分别验证，组合、解决路线和零 WebView 构件均待确认。
- 当前发布链使用 Electron ABI 重建 `node-pty`；sidecar 的 Node 分发、原生模块 ABI 和 Linux/Windows/macOS 构件需单独验证。跨语言协议首选 TypeBox 定义并导出 JSON Schema；Rust 生成器、双端运行时校验及版本演进仍待验证。
- 用户选定 [`alacritty_terminal`](https://github.com/alacritty/alacritty/blob/94e7c8874e526b1e67b349d9ba30ddf81669119e/alacritty_terminal/Cargo.toml)，联合探针已有 Linux 有限编译和合成测试；其传递依赖许可、GPUI 交互与真实 PTY 接线继续审查。Zed 终端组件许可沿第 13 节单独评估。

**退出门 G0：已收尾。** 候选组合、平台边界、职责角色和验证方法已记录。按用户明确同意的调整，未核清的许可证、素材与最终构件作为发行硬门继续追踪，P1/P2 可在开发范围推进；这项阶段收尾不代表完整许可、产品构件或任何平台实机通过。Wayland 错误提示、无回退和真实收口须通过 P2 门；依赖/素材/构件风险未关闭时不得发行，fork/补丁及发布另行批准。

### P1：宿主解耦与 Node sidecar

**依赖：P0。G1 headless 核心闭环已通过本机 Linux 隔离验收。** Node 业务入口复用 AgentBridge、原 Store、Git、Verification 与 Workflow，显式注入 userData、SDK 根、可信 Node/runtime 路径和连接 owner。设置域与业务域采用独立白名单协议，共用参与式 profile writer；Electron 对照入口继续复用同一领域实现及分阶段关闭。原生启动器仍运行诊断 sidecar，GPUI 业务交互留在 P2/P3。

SDK 第四条继承 pipe 绑定实际 backend。生成 gate 记录真实输入意图，实际 execute wrapper 经父侧同一策略 owner 完成审批与执行租约；策略收紧阻新调用并等相关旧租约真实结束。长期批准在同步发布前复核原请求、管道、owner 与策略意图，提问设置经同一管道读取原 Store。普通 Agent、Workflow、插件 CLI 已使用显式 Node；SDK 补丁具备版本/内容预检与安装接线，Node 构件具备目标 manifest/hash 预检及随包资源映射。

- [x] 注入数据根、事件及系统服务窄端口，移除业务领域的 Electron 实例依赖；原生尚缺的 OS 能力显式 unavailable，具体实现沿 P6 验收。
- [x] 连接 owner 与领域实例归属独立，保留执行前校验、异步返回复查及 backend/run/revision fence。
- [x] 独立 Node 入口、私有通道、白名单 schema、事件预算、并发操作槽、背压和实际关闭屏障。
- [x] 复用 SDK factory、原生扩展、能力/计划/信任及显式工具集合；子代理继续继承父级内置工具。
- [x] 普通会话与 Workflow 经真实 Node/SDK fixture 验证，Verification 执行真实本地命令；未知退出及后台 pending 分支有定向回归。
- [x] Electron 与 sidecar 复用领域实现，同一 profile 的参与式 writer 准入先于领域加载，真实 producer/请求/Store 收口后才释放。

**退出门 G1**：领域服务已在纯 Node 中运行；版本冲突、畸形消息、迟到结果、断连和退出未知具备确定拒绝/持槽行为。状态及能力目录查询保持只读和惰性边界。真实 SDK fixture 覆盖审批、read/write/bash、终态/落盘、实际退出与 profile 重开；Workflow 保角色工具子集，Verification 等实际命令收口。证据及 mock/实进程范围见 [P1/G1 记录](../history/gpui-p1-profile-sidecar-evidence.md)。

**后续门保持独立**：GPUI 业务 UI、Electron GUI/Windows/macOS 实机、真实提供商/计费及 PTY 深层资源继续沿 P2–P7 验收；本轮无登录、远端请求、安装或发行。生产 Node 二进制尚未装配，最终来源/签名/许可与 prepackaged 路径保留发行硬门。

### P2：GPUI 基础与高风险原型

**依赖：P0；可与 P1 并行。** 用户明确优先交付可启动开发版。本机已建立 `native/gpui/` 原生 Wayland 窗口及 `src/host/dev-sidecar.mjs` 诊断进程，`./dev.sh --branch` 选择工作树后自动启动对应前端；离线编译、真实管道握手/关闭和一次用户确认的正常窗口显示/关闭通过，入口见 [开发说明](../../development.md#光追开发窗口linux-wayland)。该纵切禁用全部 Agent/认证/工具并标注待迁移项，开发专用规范消息协议独立于完整 desktop-protocol 候选；P1/G1 headless 与 P2/G2 本机原型矩阵已分别验收；业务 UI 沿 P3 接线，其他平台/输入法组合与发行门继续保留。

原生输入纵切：已复用 `gpui-base 0.8.1` 多行编辑状态，接入 IME/选区/历史及本地草稿预览；marked range 期间拒绝预览，Enter/Shift+Enter 分工，关闭不持久化。离线构建、纯策略回归和用户反馈的本机中文编辑通过，sidecar 真实收口已观察；本机 Fcitx5 的候选、编辑、复制与草稿切换已有定向反馈；其他输入法/缩放、全套 grapheme 导航及读屏软件继续扩展矩阵。

原生四页原型已完成：共享颜色/高对比、原生控件和分栏、流式正文/行锚点、固定 VT 网格、常驻编辑器；窗口状态仅内存保存，业务仍关闭。本轮获准真实 Wayland 测试及仅窗口截图，已记录 niri、RTX 5090 / Vulkan、缩放 1、Fcitx5 手动反馈、最小窗口像素与正常进程收口。系统缺 emoji 字体后另获准临时官方字库复测，字体来源/许可与正式供应继续保发行门；完整证据和手动/自动边界见 [P2 工作区记录](../history/gpui-p2-ui-shell.md)。

- [x] 原生窗口、共享主题令牌、按钮、选择器、弹窗、焦点、图片容器与 Dock 骨架，优先复用组件库。
- [x] 用内存 fixture 显示流式 Markdown、思考、代码、工具组和可变高度消息。
- [x] 本机中文输入法组合、候选确认、光标及撤销重做；中文/emoji/组合字符与索引转换，记录字库前提和定向范围。
- [x] 跨正文、列表、表格、代码块的选择复制，以及流式更新时选区保护，记录用户定向反馈。
- [x] 前插、主动上滚、图片增高、工具展开及分栏变化的阅读锚点原型和定向反馈。
- [x] 记录实际 Wayland 连接和 GPU 后端；连接失败显示真实错误并等待真实退出。状态读取保持纯元数据。
- [x] 固定终端字节 fixture 的 ANSI/VT 呈现、选区与字体宽度评估；真实 PTY 继续沿 P6 另获准后验证。

**退出门 G2：本机定向矩阵已签收。** 上述关键交互按原型范围在获准真实 Wayland 环境验收，实际绘制/进程回执与用户手动反馈分层记录；已处理短窗、初始阅读、失败退出及本次字库缺口。此结论限已记录环境与合成样本，跨组合、真实业务、性能及正式字体/构件继续沿后续门。

### P3：聊天、会话与阅读纵切

**状态：按冻结范围完成 P3，G3 已签收。** 最新源码离线集成、实际 SDK/faux、集中 GUI、同根阅读恢复及真实资源收尾证据见[最终签收](../history/gpui-p3-g3-acceptance.md)。以下原始能力账目保留完整产品对齐待办，P3 退出状态以三个固定门为准。

**收敛决定：范围冻结。** 用户要求收敛后，P3 以现有聊天/会话/阅读主链路及已接源码的引用、PNG 预览、时间与队列为验收对象，停止新增功能。下列原始条目保留为能力账目，G3 仅按本节末的三个固定退出门签收；扩展能力转入 P4/P7 后续清单，保留原功能契约。

**依赖：P1 + P2；以下保留阶段历史。** 首轮已实现 Rust G1 信封/帧状态机、带代际与稳定 render key 的消息归并、内存 A/B 合成会话页。离线构建、定向 Rust 回归及原诊断探针通过；本轮按用户选择暂不开 GUI。后续已加入并隔离验证真实 headless 只读管道、服务端只读门和 client 创建拒绝工厂；新增 GUI 只读 owner/元数据页及退出屏障已接源码，Linux FD 历史快照与 SDK inMemory 分支分页/索引、Rust 文本投影已有离线构建/回归及定向进程证据。默认 GUI 现为简化只读工作区，仅诊断握手；样本/诊断工具限显式开发 fixture。完整隔离路径存在时，普通工作区首帧单次启动本机只读服务并自动加载会话与历史，普通界面无连接步骤；滚动分页、紧凑导航及本机后端自动启动已通过定向验收。后续历史正文/索引 GUI 已接入，用户已确认实际文件列表与长正文加载；索引摘要重叠已修复并通过本机定向复测，分页/阅读保持获得用户确认，该隔离实例正常退出；复杂阅读、持久化与完整业务闭环继续待验，详见[历史 GUI 进展](../history/gpui-p3-history-browser.md)。后续显式交互入口已接 scoped 执行意图、常驻草稿/权限/提问、真实 SDK append 显示身份及 profile 阅读存储；隔离补丁 SDK/faux 完整进程主链路、本机聊天交互与跨重启阅读已取得定向证据，见[业务记录](../history/gpui-p3-conversation.md)。附件私有原字节/opaque 收据、原生文件选择与顺序 chip/删除确认、精确队列移除/编辑/发送及调用前预验已接源码，离线与隔离 SDK/faux 进程已有证据；本批附件/队列 GUI 待验，图片预览、@ UI、未知取回恢复 UI、跨后台复杂矩阵与真实模型服务继续推进，该段保留当时范围，最终 G3 状态见上方签收记录。见 [P3 首轮](../history/gpui-p3-chat-slice.md)及[只读管道记录](../history/gpui-p3-readonly-pipe.md)。

- [ ] 接入项目、worktree、会话发现和真实分支历史，基础列表优先返回、可选 Token 后补。
- [ ] 真实派发前先完成最小执行安全闭环：deny/项目信任、计划/YOLO/能力/显式工具集合交集、写检查点、权限/提问回应、取消与真实 pending、原生斜杠命令拦截。闭环缺项期间仅连接合成后端，真实派发保持关闭。
- [ ] 实现真实消息身份投影，覆盖历史/live/缓存合并、空 final、终态错误、工具结果及压缩事件。
- [ ] 输入框保留 Enter 发送/steer、Tab 入队、Shift+Enter 换行，IME 组合和菜单焦点优先级沿原契约。
- [ ] 附件按真实 ID、数组顺序和编号绑定；@ 引用、删除确认、队列编辑取回和草稿恢复拒绝旧回执。私有附件 Store、顺序 chip/删除确认与 exact backend/revision/run 队列通道已有源码/隔离进程证据；附件顺序及 Tab/队列取回已获本机分层定向 GUI 收据；后续 @ 文件快照引用、PNG 私有预览、unknown 原 ticket 链恢复与跨现存后台精确控制已接 source-only；本阶段未运行构建/types/测试/GUI/实际 SDK，历史收据保原快照范围。JPEG 预览、图片双击编号引用及完整安全/几何/跨后台矩阵待验，此项保持进行中。
- [ ] Markdown 解析/高亮与排版分层缓存，支持动态结构和可见窗口渐显；原生渲染过滤 raw HTML 与危险链接。
- [ ] 普通会话保留现有远程图片与合法工具/附件预览能力，使用原生受控资源加载器校验协议、来源、重定向及字节/像素预算；禁止任意本地路径读取、凭据附带和 ComputerUse 原图透传。只读子会话维持文字投影及导航/图片限制。
- [ ] 分页、定位、末尾跟随分别维护；真实 entry + 偏移恢复阅读，用户手势立即退休旧跟随意图。
- [ ] 浮层、任务/队列、权限/提问、输入增长均按真实几何避让；隐藏父会话保草稿及视图状态。
- [ ] 消息与轮次时间沿真实 SDK 用户时钟及 branch 轮末收据展示，history/live 同视口源码已接；保留未知与时钟回拨处理，当前 source-only 待授权验证。

**退出门 G3（冻结三项均已签收）**：

- [x] **集成通过**：现有缓存离线完成 Rust 构建、Node/test types 及覆盖本次改动的定向回归；只修集成错误和本范围缺陷，不扩展功能。
- [x] **主链路通过**：新隔离根、本地 faux SDK 进程及集中 GUI 验收覆盖发送/流式/停止、A/B 切换保稿、历史分页/基本阅读恢复、附件顺序与队列取回、@ 文本引用、PNG 预览及真实来源时间显示。跨后台仅验现有控制的基本 A/B 场景，不展开组合矩阵。
- [x] **安全收尾通过**：deny/信任/计划及权限交互沿既有执行门；无已知错身份、重复派发、迟到覆盖或提前释放阻断。进程、stdio、真实 pending、profile marker 有实际收据；源码/mock/GUI 证据分层，未知保隔离。

JPEG 预览、图片双击编号引用、远程图片/通用资源加载、跨重启草稿持久化、扩展 Markdown/动画优化及复杂字体/分栏/浮层/异常组合转入 P4 功能对齐或 P7 加固，继续保留原契约。主链路丢稿、错误授权/派发、历史破坏及未知资源提前释放仍属 G3 阻断项。真实模型、认证/费用兼容性另获授权并单独验收；字体/许可/构件等发行硬门保持。上述计划未授予任何构建、测试、进程或 GUI 执行权限。

### P4：业务能力与安全对齐

**依赖：P3。状态：P4 实现任务 #5 已完成；G4 留待后续 UI 迭代联合验收。** 当前 #5 已将 Models / Capabilities / Tasks / Git / Workflows / Sessions / Usage / Commands 八域注册 Node adapters 并接 GPUI 常驻页；上轮基础七域离线/metadata GUI 保原快照。strict `business.request`、owner/target captured guard、domain 实际 pending 与 intent 高水位已接线；默认只读八方法继续拒绝 business。toolbar 切换保聊天/阅读，当前可见 tab 仅明确 Refresh 请求。逐域可用范围、unsupported/unavailable/disabled 与缓存日志见 [P4 工作台记录](../history/gpui-p4-business-workbench.md)。

当前 main 共同后端与 GPUI 运行适配、本轮 narrow 修复已完成源码与非 GUI 集中验证收敛，合并尚未提交。完整 coverage、三套 types、Rust all-target build/test、Node 构件资格及限定目录/设置、Git 实写、Workflow 维护/正确 partial cleanup、Session effects/active-delete/CAS/Root2 重启已有分层收据；checkpoint/steer/listener 三 gate 已核同进程 direct composition 的 actual hold/release/single FIFO 与所属 close。当前子代理最佳努力 starting、exact root/run 与实际 child read/write 正面独立于 gen0→1 driver 误断言 false，后续 stale/foreign 负例未执行。计数/路径及 raw/qualified 差分集中见[当前证据](../history/gpui-p4-business-workbench.md#同步后当前源码与非-gui-集中收敛)，Rust outer rc 缺口、旧 builder scanner1、旧 v15b/source04/v7–v19 收据及全部历史失败/未知实例保原 scope，无全局释放结论。Workflow resume 保人工 interrupted 来源，real crash 待验；未 merge candidate/warning/无 cleanupCompletedAt 保正确 partial。旧 GUI 草稿挂起、单独获准 SIGTERM 与修后 normal-close 分层，退出通过仅签退出。用户最新调整退出门：先完结 P4 实现任务 #5，后续一边做 UI 一边完成 G4 联合验收：A/B/JPEG 目视恢复、完整八域交互、混排/编号/Markdown 真 paint、子会话 inert/TTL 实际过期及原后台/几何矩阵待恢复后逐域签收。原认证/真实模型/收费、公网生图/资源及 OS clipboard 实写分别准入，P5–P7 保原阶段门；当前非 GUI 收敛未扩签完整 UI。以下待办及[固定矩阵](gpui-p4-final-matrix.md#当前剩余门g4-待签收)继续保留。

当前已中央接源码：active backend plan/YOLO controlLease/externalMutation/backendId 正面模式 receipt；owned task 实际 append/branch→FD3 权威缓存，历史显示独立；原会话 copy/fork/revert/delete/migrate、真实 destination、私有 effects take→Root 实际应用→ACK；commands 第八域/明确 Send 前拦截；Git trust/readiness、策略执行租约、discard 与原 worktree 生命周期；全局 Auth/真实异步 OS URL helper及独立取消 lane；显式 executable/最早 Rust 分流/Node 私有 JPEG worker。原图/秘密保私有，已发布事实与选择退休分开；未知 FD/FS/child 保原请求及实际租约。离线通过仅签所属快照，完整实际功能仍待逐域验收。混合拖排 full-members CAS、私有草稿 blob/atomic journal/分页/活窗口 flush、图片引用原子恢复与双击编号、hunk/line ApplySelection、workflow cleanup/receipt-only 重建、子会话 readonly surface、pending 快跳、生图私有回执链、每次明确点击 fresh service 的受控远程资源及原创 Markdown owned block/leaf 真实 paint 渐显均已落盘。JPEG 8-bit sequential/progressive/multi-scan 已接严格有界子集，无普适兼容性承诺；预算与各项剩余验收见[固定矩阵](gpui-p4-final-matrix.md)。真实认证/远端模型收费/Git 写/工作流副作用各自独立审批。

#### 后续 UI 联合验收清单（G4）

以下未勾选项保留为后续验收清单；源码实现已交付，随 UI 迭代逐项确认。

- [ ] 承接 P3 收敛后的原契约余项：JPEG 预览、图片双击编号引用、远程图片/通用资源加载、跨重启草稿持久化及扩展 Markdown/动效；复杂字体/分栏/浮层/异常组合与跨后台完整矩阵在 P4 定域后沿 P7 加固。以上源码已集成，限定进程/选图/落盘与正常关闭已有收据，完整恢复目视及逐项签收继续保留 G4。
- [ ] 在 P3 最小执行安全闭环基础上补全权限、提问、项目批准、计划模式和 YOLO 的设置、快跳及跨会话交互；不可记住/风险请求仅显示合法选项，后端再次检查。
- [ ] FIFO、单项发送、编辑取回、删除、steer、abort 保持真实 run/queueScope 与实际收口规则。
- [ ] 原生计划、任务历史、运行统计、子代理摘要及临时只读子会话保持独立事实源。
- [ ] 工具/MCP/Skill/扩展开关保留 desired/available/应用状态与真实空闲应用顺序。
- [ ] 模型、提供商、思考等级、显式登录/登出、子代理默认设置保留精确身份和保存语义。
- [ ] 原生斜杠命令沿现有目录拦截；待接入项继续明确标注，资源命令仍交 SDK。
- [ ] Git 审查、提交图、worktree、验证、工作流和清理按原快照、权限及生命周期门接入。
- [ ] 会话复制/分叉/撤销/迁移、归档、目录排序与混合拖拽保持原选择代际和数据归属。
- [ ] 使用总览沿全局长期账本，保留 lineage 去重、跨项目覆盖和年/月/日口径；原统计窗口继续独立。
- [ ] Codex 生图、参考图和预览保留原认证、额度说明、文件事务及单次回执；能力展示保持真实验证状态。

**后续联合验收门 G4（独立于已完成的实现任务）**：功能矩阵逐域签收，权限执行、未知 pending、旧 owner、坏读保源和计费去重有定向回归；所有临时禁用项有明确状态及后续门。

### P5：删除浏览器、零 WebView 与原生插件商店

**依赖：P1 + P2；实现任务 #6 已完成。G5 随后续 UI 迭代联合验收。** 本轮只交付源码、回归用例与静态检查，未执行新 types、测试、构建、GUI、联网目录或包安装；P4 冻结收据未扩签这些改动。实现路径与待验门见 [P5 记录](../history/gpui-p5-native-store.md)。

- [x] 退出浏览器菜单、面板、guest、网页商店与链接 Context，加入严格旧布局 v1/v2→v3 剪枝及读取不写回。
- [x] 普通链接与包详情接 typed 系统外链，保显式激活/窗口主帧/owner；OAuth 保原专用通道。
- [x] 实现 GPUI 原生商店与 Node plugins 全局域、目录预算、独立读取、精确来源与一次性风险确认。
- [x] 候选声明未新增网页引擎；Electron 对照拒 guest，最终依赖/包/运行层退出沿 P7。
- [x] 编写迁移/外链/商店/资源应用回归，同步脚本和协议；测试与实机结果待后续验收。

**后续联合验收门 G5（独立于已完成的实现任务）**：浏览器入口完全退出，商店全流程为原生 UI；布局重复迁移稳定，源码与候选依赖审查符合零 WebView 目标。实际构件及运行层签收留至 P7。

### P6：终端、系统能力与平台适配

**依赖：P1 + P2；实现任务 #7 已完成，G6 随 UI 联合验收。** 本轮仅源码/回归编写及静态检查，未运行 types/测试/构建/GUI/ABI probe/实际系统调用。实现包括唯一 Node PTY、GPUI VT/输入、增量有界 pull、文本/静态 PNG 剪贴板和明确新文件保存、原生 picker、窗口/appearance、显式通知 helper 与私有 Node ABI 准备；ComputerUse 新宿主保持关闭。下列项为后续 G6 定向验收清单，源码与限制见 [P6 记录](../history/gpui-p6-terminal-system.md)。

- [ ] Node 暂保唯一 PTY owner，原生终端模拟器只承担协议状态、绘制和输入；核对所选引擎接入方式。
- [ ] 覆盖 ANSI/VT、Unicode 宽度、替代屏幕、选区、粘贴、resize、滚动缓冲、退出及高输出背压。
- [ ] PTY 绑定创建时 cwd；隐藏保持进程，关闭清理并等待所属资源收口，系统 shell 权限提示保持。
- [ ] `node-pty` 按选定 Node ABI 构建/分发，GPUI 发行路径退出 Electron ABI 重建假设。
- [ ] 剪贴板文本/图片、原生文件选择、通知、窗口状态与系统主题逐项适配。
- [ ] 保留主题 ID、圆角尺度、键盘焦点、减少动效/高对比语义；毛玻璃默认关闭，平台能力不足走实色回退。
- [ ] ComputerUse 如接入新宿主，按第 5.4 节逐项迁移窗口许可、真实来源、原图/taint/facade 和 helper/GPU 释放门；原开发开关与实验状态保持。
- [ ] Windows 和 macOS 的启动、路径、进程退出、PTY、字体/IME、通知和打包分别独立验收；Linux 原生 Wayland 为首轮。

**退出门 G6**：终端和所选平台系统功能通过定向实机验收；缺失的 ComputerUse 安全接线保持关闭并明确待接入。原生界面迁移与真实模型/输入控制闭环分别记录。

### P7：数据兼容、性能、发行与 Electron 退役

**依赖：P3–P6 的相关退出门；任务 #8 源码实现与 #20 G7 验收分开跟踪。** 已新增显式离线迁移/保源、旧显示快照与共享 converter、六入口候选构件/显式启动、四层审查、手动 CI 与性能取证源码。实际 ledger capture owner/CLI 根、五叶 Dock 树/比例、常驻业务实体、冻结分页收藏排序、导航/耗时/预览偏好与当前 paint 阅读恢复已接；Linux 并列安装维护/参与式 profile 卸载已有独立显式源码，完整 G4–G7/许可/实际平台/安装发布门保留。未执行新 types/回归/构建/GUI/实际候选或采样，不改默认客户端；详见 [P7 当前进度](gpui-p7-delivery.md)。

- [ ] 完成第 9 节显式数据导入、单写者准入、失败保源与回退演练。
- [ ] 按第 10 节同机、同数据比较完整进程树，记录 GPU 路线和实际收益。
- [ ] 按第 11 节完成源码、依赖、构件、运行四层零 WebView 证据。
- [ ] 准备 GPUI + Node + SDK + 原生模块的实际发行布局、平台依赖清单、许可与签名方案。
- [ ] 分离 Node 服务构建与遗留 Electron 构建；最终发布链路退出 Electron、React/DOM、xterm 前端及 guest 资源。
- [ ] CI 保留领域测试和各平台质量门，补充 Rust/协议/原生定向检查；逐项替换 Electron Playwright 专属验收。
- [ ] 用户批准发布前，同步 README、AGENTS、开发/功能文档、安装脚本、release workflow 和实际版本日志。
- [ ] 验证安装、升级、卸载保配置及回退行为；默认客户端切换、提交/推送/打标签/发布分别获准。

**退出门 G7**：功能、数据、安全、目标平台和性能结果完整；最终包满足零 WebView，Electron 对照实现完成退役或留在明确的历史版本。未完成平台与实验能力如实列出。

## 7. 浏览器删除与旧布局兼容清单

### 7.1 源码与入口

| 范围 | 待处理触点 |
| --- | --- |
| 面板本体 | `features/browser/BrowserPanel.tsx`、`BrowserNavigationContext.ts`、`styles/browser.css` 及导入 |
| 主界面 | `App.tsx` 中 lazy import、导航状态、首次挂载、面板显隐、菜单、拖拽和 Provider |
| Markdown | `Markdown.tsx` 中浏览器导航 Context；改为通用、受控的外链动作 |
| 布局 | `utils/dockLayout.ts`、`hooks/useDockLayout.ts`、`usePanelLayout.ts` 中 `browser` 叶、标签、默认值及恢复逻辑 |
| 宿主 | `src/main/index.ts` 的 guest 接线/`webviewTag`、`browser-security.ts` 的 partition 和 attach/request 门 |
| 类型和样式 | `src/shared/browser.ts` 中 guest 常量、`env.d.ts` 的 JSX webview 声明、商店网页样式 |
| 脚本与回归 | 浏览器测试、Markdown 链接测试、子会话 guest 断言、遗留 UI 脚本及采样宿主 |

通用 URL 校验提取后继续复用。过渡期 Electron 对照宿主可保留拒绝 guest 的防御代码，相关旧开关及允许路径随删除工作一起退役。

### 7.2 旧布局迁移算法

1. 建立新布局 schema（计划为 v3），旧 v1/v2 reader 和显隐导入器按格式分别处理；读取失败或坏数据保留原记录。
2. v1 及无版本但符合旧四槽格式的记录：验证 `slots` 的四个唯一面板及尺寸，沿旧规则转换为分叉树，再补入保留的提交图面板；该格式本身没有浏览器叶。
3. v2：验证已有分叉树，兼容可选浏览器/提交图叶缺失的历史记录；递归剪除合法 `browser` 叶，单子树分叉折叠为剩余子树，其他比例与相对顺序保持。缺失提交图时沿原保留面板补齐规则处理。
4. 保留项目、会话、审查、终端、提交图的显隐、已有实体和状态；浏览器原占位由相邻存活子树承接。
5. 当前 `normalizeDockLayout` 会补入 `browser`，新 reader 需退出该补叶路径。两种旧格式转换后统一做 v3 校验，重复导入结果相同。
6. 仅移除浏览器元数据；其他缺失必需项、重复叶、未知版本和非法比例分别报告或按既有恢复政策处理，避免整树默认覆盖。
7. 成功恢复和确认保存前保留旧导出/备份；用户调整或显式确认导入后写入新版存储。
8. 旧 guest cookie、缓存、partition 数据继续留在旧 profile；清理旧磁盘数据单独确认。

### 7.3 外链与认证

- 普通 Markdown 仅允许有界、无 URL 内嵌用户名/密码的 HTTP(S)，由真实用户激活触发；禁止脚本、data、文件及任意外部协议。
- Rust 平台适配器使用所属窗口的有效意图，通过系统 OpenURI/等价 API 打开；后端再次核对 URL 与来源，拒绝 shell 字符串拼接。
- 中键、键盘和普通点击分别处理，重绘、恢复历史、预取、悬浮及图片加载均无自动导航。
- 只读子会话保持无可导航链接、无网页和图片副作用。
- OAuth 使用所属提供商真实登录请求及既有回调/URL 规则，状态查询保持惰性；敏感 URL 参数避开普通日志。
- 系统浏览器调用失败时显示错误，用户可显式复制合法链接；禁止内嵌网页回退。

## 8. 原生插件商店规格

### 8.1 原生界面

- 使用共享 GPUI 列表、搜索框、分类选择器、卡片、详情区、确认弹窗和状态提示；沿用统一主题与键盘/焦点语义。
- 页面包含目录、已安装、手工来源；包详情显示名称、描述、类型、精确 source、已安装状态、已知下载量及受控外链。
- 关闭现有“网页”标签、webview、网页加载/失败/reload 状态和所有 guest 引用。
- 目录未载入、刷新失败、缓存过期、离线、空结果和已安装状态未知分别呈现；错误保留成功快照。
- 安装和卸载只响应明确动作，来源与真实作用范围在确认前显示。现有 source-only API 面向当前 Agent 根的包配置（默认用户级，现实现 cwd 为 home），原生 UI 仅展示已核实范围；项目级安装另立协议与授权提案。查询失败保持未知，已安装状态仅依据真实包管理结果/成功读取。

### 8.2 后端复用与补强

已复用 `getPluginCatalog`、`getInstalledPlugins`、`installPlugin`、`uninstallPlugin`，并接通 shared API/schema、原生 plugins 域、宿主生命周期及资源变更通知。下列勾选仅表示源码实现已交付，types/回归/构建/运行和 G5 留待后续联合验收。

当前 `src/main/plugin-manager.ts` 从 `https://pi.dev/packages` 获取 HTML 并解析目录，整批缓存后由 UI 筛选；安装使用 Pi CLI 或 SDK 包管理器及系统包管理工具。迁移保留可用逻辑，同时完成：

- [x] HTML 仅作为非执行数据输入，输出字段白名单；目录抓取沿限定来源、重定向规则、期限及响应/字段预算。
- [x] 列表以 source/目录身份为准，校验 URL 和 source，拒绝选项注入；描述中的命令只作非执行文本。
- [x] 官方目录格式变化或解析失败保留旧缓存并提示；禁止创建隐藏网页补救抓取。
- [x] 大目录采用本地分页或虚拟化，已安装读取独立；明确区分当前整批获取与未来可选的服务器分页。
- [x] 打开商店/显式刷新才发起所属目录请求；设置能力目录、状态查询和后台初始化继续维持原惰性边界。
- [x] 包安装可能执行第三方代码并修改当前 Agent 根的 Pi 包配置，确认中明确风险与已核实作用域；该确认与 Agent 工具授权分别处理。项目级能力须先设计 typed target、路径归属、并发槽与授权，验收后再展示。
- [x] 手工 npm/Git/本地源沿当前受支持语法校验，传递 argv；凭据、私有仓库 URL 和原始包日志采用独立保护与净化。
- [x] 变更操作持真实槽至 CLI exit/stdio、SDK 包管理 Promise 与设置保存实际收口；关闭页面只退休发布意图。
- [x] 部分成功、未知退出、保存失败保留实际状态，拒绝自动重装、自动回滚包或猜测已安装；提供原身份的显式查询/恢复入口。
- [x] 安装成功后的资源刷新沿现有能力/运行时应用门；全局开关、信任、计划及显式工具子集持续约束新资源。

## 9. 数据与回退

### 9.1 数据分类

| 数据 | 迁移策略 |
| --- | --- |
| userData 的项目、主题、权限、组织、能力、子代理和提问配置 | 显式导出/导入，版本校验、备份、原子发布；保未知字段与失败源 |
| localStorage 的布局、收藏、排序、阅读、显示偏好 | 通过旧版显式导出入口提供有版本数据，GPUI 转为原生存储；旧 Chromium 存储保持原样 |
| SDK JSONL 会话及分支显示元数据 | 原格式兼容，保持真实 session/entry/lineage；涉及 writer 的操作沿既有独占与退出门 |
| 使用账本 | 保完整去重/lineage 证据，迁移前 capture；坏读或锁未知保守拒绝覆盖 |
| 凭据与认证源 | 默认留在原 SDK 管理边界，原源复用/新登录方案另行确认 |
| Browser partition、网页 cookie 和缓存 | 排除导入，保留旧 profile，删除另获批准 |
| 内存草稿、临时子会话与未知执行 | 逐域保留原承诺；迁移快照仅用于显示，已派发操作保持原所属 |

### 9.2 导入与单写者

先建立实际路径矩阵，P1 启动回执逐项核对：

| 写入者/资源 | 必须核验的传递与落点 |
| --- | --- |
| Node 领域服务 | 注入 userData 根，覆盖项目、权限、主题、能力、组织、运行记录和账本 |
| SDK 会话 runtime / ProviderAuthService | 核实 `getAgentDir()`、认证/设置/包目录与 `SessionManager.create(root)` 的实际路径，在必要模块加载前传入已核验配置 |
| 插件管理 SDK / Pi CLI | CLI 环境、SDK Agent 根、home cwd 与目标包配置逐项对照，拒绝继承回默认原源 |
| 工作流、验证及独立 CLI | 每个派生进程的 cwd、环境、会话/日志写入根及真实收尾分别记录 |
| ComputerUse helper | 私有数据按原门隔离，同账户桌面 marker 继续保持原共享独占作用域 |

1. 用户显式选择源和目标 → 等实际 writer 收口 → 获取准入 → 校验版本、来源及备份 → 按数据域暂存转换 → 复查源 → 逐域发布与记录回执。
2. 每个域分别遵循其暂存、sync、close、发布和目录同步协议；轻量配置沿原子 JSON 原语，账本沿专属锁与 lineage 收据，会话操作沿 SDK 独占门。单文件提交与多文件迁移分别记录。
3. 多文件导入采用迁移 manifest/逐项回执记录已发布、未发布、失败和未知。中途失败保留源、已发布结果和恢复路径，明确报告部分成功；禁止自动删源或宣称整体回滚，续作/撤回由用户显式选择。
4. 进程内 Promise 串行与跨进程独占分别建立。旧版、CLI 和新宿主所有参与 writer 均须遵守准入；正面凭证缺失时继续独立数据根并关闭共享写入。未知锁保守保留，杜绝按 PID/年龄猜测清锁。
5. 数据根由所属宿主传到全部 worker，并以实际打开路径/回执验证；仅设置变量或只隔离 userData 的状态继续标记未完成。
6. 阅读恢复保留真实用户 entry 与末尾意图；字体/宽度变化后依据实际新布局定位，可达性未知时保源并提供显式回底。
7. 旧版导出工具归独立迁移流程，最终 GPUI 包退出 Electron helper；源数据、凭据和旧 profile 保留原所有权。

### 9.3 回退门

- 默认客户端切换前保留可用 Electron 版本及原 profile，GPUI 使用独立 profile 完成验收。
- 涉共享会话回退时先核双方及 CLI writer 的实际停止、文件格式、账本 capture 和 writer 所属；未知状态停止自动切换。
- 按迁移 manifest 逐域核对部分成功及格式兼容，源和已发布目标均保留；回退仅改变客户端选择，已执行工具、文件修改、模型请求、费用和已发布数据继续保留真实记录。
- 新版独有元数据采用独立版本和位置；旧版兼容性经实际验证后再决定共享写入范围。

## 10. 性能目标与比较方法

性能方向为降低基础资源开销、改善流式与长会话响应。用户决定当前暂不设置性能数值目标；P0 保留场景与样本方法，后续同机对照如实记录结果。数值门如需设定，另行明确决定。

- 范围覆盖 GPUI 宿主、Node sidecar、SDK/工作流进程、PTY 和 GPU 内存；Linux 优先记录 PSS，其他平台采用可解释的等价指标，避免简单累加共享 RSS。
- 分开记录冷/热启动、首个可见帧、首个可交互时刻、服务握手和后端就绪；模型服务延迟单列。
- 记录空闲 CPU、持续流式、输入/滚动延迟、帧耗时 p95/p99、长时内存趋势及退出后资源。
- 沿用 [渲染性能采样](../../renderer-performance.md) 的合成输入，补充长会话、图片变高、工具展开、Dock 和中文输入场景。
- 两端使用相同数据、字体、窗口尺寸、缩放和动效语义；记录实际渲染后端、驱动、合成器及硬件/软件路线。
- 现有文档的历史采样属于软件合成路径。新比较需分别说明真实用户路线和受控对照条件，框架收益与路线变化分别解释。
- 原型与完整业务窗口、CPU 提交与实际呈现、组件 benchmark 与真实模型使用分别报告。
- 保留渐显、选择复制、阅读定位和安全规则，优化先采用可见窗口、增量缓存、事件合并和后台解析。

## 11. 零 WebView 最终验收

以下为硬性发布门，任一项缺失则标记待验收：

- [ ] **源码层**：GPUI 运行路径无浏览器面板、网页标签、guest、iframe 或网页窗口；链接和商店走原生组件/系统外链。
- [ ] **配置层**：Dock 默认/恢复/菜单/快捷键/显隐均清除浏览器项，旧 v1/v2 数据反复导入保持稳定。
- [ ] **依赖层**：检查 Rust features、Cargo.lock、Node 生产依赖及平台链接，无嵌入式网页引擎与隐藏回退依赖。
- [ ] **构件层**：检查最终包、资源、辅助可执行文件、动态库及安装清单，Electron/Chromium、Wry/CEF、WebKitGTK、WebView2、WKWebView 运行组件退出 Pion 发行物。
- [ ] **运行层**：获准后检查实际宿主/受控 helper 的模块与进程，商店、帮助、认证和错误路径均保持零嵌入网页。
- [ ] **交互层**：包目录、安装/卸载、普通链接、OAuth、旧布局恢复及重启逐项验证；外部浏览器仅由用户真实激活打开。
- [ ] **残留审查**：检索 WebView/partition/旧浏览器符号并分类记录。计划文档、历史样本、删除回归和独立 Electron 对照源码可有文字引用；最终活动实现和构件需符合上述门。
- [ ] **数据层**：旧 guest 磁盘数据保持原样，清理行为单独确认，发行安装过程保留用户配置。

## 12. 定向回归与验证授权

优先覆盖高风险语义，复用现有 fixture 和领域回归，避免大量重复端到端场景。

| 类别 | 最小重点 |
| --- | --- |
| 协议/生命周期 | 版本、畸形帧、旧 owner、重复请求、断连、背压、取消及未知 exit/close |
| 权限/执行 | deny、计划模式、不可记住请求、能力应用顺序、FIFO 实际收口 |
| 聊天 | 空 final、同文不同消息、历史/live 合并、终态、私有内容消费、UTF 索引 |
| 阅读/输入 | IME、选区、前插补偿、A→B→A、图片/工具变高、草稿与减少动效 |
| 零 WebView | 浏览器全入口退出、旧布局剪枝幂等、商店原生、系统外链拒绝路径 |
| 商店/数据 | 格式变化、离线、未知安装、保存失败、单 writer、坏读保源及回退 |
| 原生/发行 | Wayland 实际连接、终端、通知、平台安装升级、最终包依赖与资源 |

可作为既有参照的回归包括：

- `tests/unit/dock-layout.test.ts`、`tests/renderer/dockLayout.test.tsx`、`panelLayoutPersistence.test.tsx`。
- `tests/unit/plugin-manager.test.ts`，以及商店原生动作的新回归。
- `tests/renderer/MarkdownLinks.test.tsx`、`MarkdownProjection.test.tsx`、`SubagentConversation.test.tsx`。
- 浏览器删除时退休或改写 `BrowserPanel.test.tsx`、`tests/unit/browser-security.test.ts` 与 `scripts/ui-change-test.mjs` 的 guest 成功断言。
- 新增 Rust/协议状态回归，原 TS 领域测试继续保留；GUI 与收费服务路径分别设执行门。

源码静态 diff、类型检查、单元/mock、构建、实际安装包、真实桌面、远端模型和账号权益分别记录结果。本文及阶段状态均仅作计划，执行授权沿用户明确许可。

## 13. 风险与待决事项

| 风险 | 处理与阻塞点 |
| --- | --- |
| GPUI/组件版本演进 | P0 锁定兼容组合；升级独立提交，关键 API 变化重新评审 |
| IME、跨块选区、长历史 | P2 前置真实原型；关键体验缺口阻塞全量 UI 展开 |
| Node 解耦低估 | 按领域抽端口，保旧适配层，避免一次改写全部后端 |
| 数据双 writer | 默认独立 profile，共享前验证跨进程准入和真实退出 |
| 商店目录 HTML 格式变化 | 白名单解析、缓存保源、可见错误、原生手工源；持续零 WebView |
| 终端与第三方许可 | 审查完整依赖；Zed 的 terminal/terminal_view 为 GPL，选用时单独评估；可评估 Apache-2.0 的 alacritty_terminal 并自建所需呈现 |
| Wayland/GPU 差异 | 固定环境记录，显式报告失败；兼容范围按实测逐步扩展 |
| ComputerUse 授权/退出迁移 | 单域评审，保留原图、taint、helper 与未知状态门；缺口期间保持关闭 |
| 性能收益偏离预期 | 同数据测完整进程树并定位热点；当前无数值签收门，后续是否设置另行决定 |
| 并行 Durable/主线演进 | 在宿主端口会合，按真实提交吸收，分别保留原事件和数据格式 |

P0 已确定 Linux 优先，Windows 与 macOS 后续分别验收；Node 随包分发并维护安全更新；终端引擎选用 `alacritty_terminal`。仍需确认 Node 具体发行版本和 ABI、终端组合兼容与许可、跨语言 schema 生成工具、旧 profile 导入及认证方案；性能数值目标当前按用户决定暂不设置。浏览器删除、原生商店与零 WebView 已固定为本计划范围。

## 14. 参考与维护

- [功能约束](../../feature-contracts.md)：当前实际行为与逐域安全规则。
- [开发、构建与安装](../../development.md)、[平台设计](../../coding-agent-platform.md)、[性能采样](../../renderer-performance.md)。
- [Pi Durable 独立迁移方案](../../pi-durable-migration.md)：运行后端迁移的分轨边界。
- [GPUI 官方说明](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md)：平台、开发状态及 API 学习入口。
- [GPUI Kit](https://github.com/longbridge/gpui-kit)：组件复用候选；实施时核对固定版本。
- [gpui-webview 当前限制](https://github.com/longbridge/gpui-kit/blob/main/crates/webview/README.md)：用于追踪已排除的网页集成路线。
- [Zed terminal 许可](https://github.com/zed-industries/zed/blob/main/crates/terminal/Cargo.toml)、[alacritty_terminal 许可](https://github.com/alacritty/alacritty/blob/master/alacritty_terminal/Cargo.toml)：选型依据，发行前核对完整依赖。

上游链接的 main/master 内容会变化；实际采用的版本、提交、完整性与许可证据在 P0 固定并随实现维护。每阶段完成后更新对应工作包与退出门，保留未执行和阻塞记录。
