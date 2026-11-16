# GPUI P0 决策记录草案

状态：**P0 按用户同意的退出门调整收尾**。本文汇总用户决策、候选和证据；未闭合许可证、素材和构件风险继续阻塞发行，候选版本及实施角色尚未构成发行批准。现有应用仍为 Electron + React。阶段定义以[迁移计划 §6](../migration/gpui-migration-plan.md#6-阶段安排与退出门)为准，行为来源以[功能矩阵](gpui-p0-feature-matrix.md)和[功能约束](../../feature-contracts.md)为准。

## 已确定的产品范围

- Linux 首轮仅面向原生 Wayland，先推进常见 `WAYLAND_DISPLAY` 路径，socket-only 兼容保留后续；X11/XWayland 兼容路线退出首轮。Wayland 初始化失败需清晰报告并退出启动流程。Windows 与 macOS 纳入交付范围，各自适配、实机验收后发布，Windows 现有质量门保留。
- GPUI 客户端从原型开始保持零 WebView；移除内嵌浏览器及入口，插件商店改为原生界面，合法外链经用户显式激活交给系统浏览器。最终包的源码、配置、依赖、构件和运行分别验收。
- Node 随包分发并维护安全更新；首轮保留 Node 领域服务、pi SDK 和 `node-pty`。版本候选与各平台构件另行固定。数据默认使用独立 profile；认证、迁移、共享 writer 和原源复用另行审批。
- 其余能力按功能矩阵保留领域语义或原生替换；ComputerUse 继续维持实验定位和原许可门。真实派发需先通过 P3 执行安全闭环并单独取得模型调用授权。

## 可追踪候选与责任

角色为工作职责，具体人员由集成人分配；候选、探针锁与最终产品锁分开管理。

| 范围 | 精确版本与现有证据 | 责任角色 | 后续门 |
| --- | --- | --- | --- |
| GPUI / Kit | `gpui-pre`、`gpui-pre-platform`、`gpui-pre-linux` **0.3.10**；`gpui-component`、`gpui-base`、`gpui-component-macros`、`gpui-kit-assets` **0.8.1**。发布元数据分别指向 Zed `08cbb88a152c3751a43e853425a70e9f631a5918` 与 Kit `99576db58ec8103417c41a092e891b4022d24e7e`。[选型](gpui-p0-selections.md)及[探针](gpui-p0-probe-evidence.md)记录来源、checksum 与差异。 | 原生平台/依赖 owner | P2 核窗口、组件、Wayland、交互与实际 GPU；产品 manifest、目标图、release 链接和零 WebView 构件另验。`gpui-kit` façade、shell 和 webview 暂不进入候选。 |
| Rust | **1.98.1 minimal**。隔离 Linux 主机已运行该工具链；[探针](gpui-p0-probe-evidence.md)记录一次 Linux `cargo check` 与一次仅引用 API 的定向测试。 | 依赖/平台 owner | 为产品固定工具链、目标、系统库和锁；Windows/macOS 分别编译、实机及发行验收。Linux 探针未启动平台或窗口。 |
| 终端 | 用户选定 `alacritty_terminal` 库，**0.26.0** 为版本候选；固定来源及声明许可见[选型](gpui-p0-selections.md)，引擎 API 与独立 Node PTY 设计见[交互方案](gpui-p0-interaction-design.md)。 | 终端/UI owner、P6 平台 owner | [独立联合探针](gpui-p0-terminal-probe-evidence.md)已完成 Linux 非 GUI 编译和 6 项合成 VT 测试；P2 继续验证渲染与输入，P6 验证实际 PTY、编码、背压、退出及各平台 ABI。产品锁及完整许可待核，版本调整须单独评审。 |
| Node / SDK / PTY | Node **v24.22.2** 为[Node 设计](gpui-p0-node-design.md)的首个当前候选；SDK **1.4.0**、`node-pty` **1.1.0** 为现有锁定版本。[早期选型](gpui-p0-selections.md)记录的 Node v24.13.1 属早期实验候选；发行前按安全公告重新确认实际版本、官方签名和平台构件。 | P1 宿主/SDK owner、发行/安全 owner、P6 终端 owner | P1 固定绝对可执行路径、SDK 补丁、派生入口和真实退出；P6 分平台核原生模块、helper 与 PTY；发行前验签、SBOM、安全更新及回退。 |
| 协议 | P1 首选顶层 `typebox` **1.3.7** 作为 TS schema 事实源，导出候选 JSON Schema **Draft 2020-12**；SDK 的嵌套 TypeBox **1.3.27** 独立管理。[协议决定](gpui-p0-protocol-decision.md)记录 npm 锁及证据。 | 协议集成人、Node/Rust owner、安全 owner | P1 固定 Rust serde、validator 和生成器的精确版本与许可；以同一 schema 的正反例验证两端、optional/null、开放事件及生成漂移。Typify 是待评估路线，具体版本尚未选定；手写 serde 为备选。 |

GPUI 探针 `Cargo.lock` SHA-256 为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`；[GPUI + 终端联合探针](gpui-p0-terminal-replay-evidence.md)使用独立锁，当前 SHA-256 为 `2c463016ff215f8542c41756aee210c9ad1d70cdbb09af79578d66bc9c2adcbb`，加入测试依赖后原有版本与校验和保持。Linux 两个候选图经隔离解析和非 GUI 编译，联合探针完成真实 JSON fixture 的有限 VT 回放；Windows 及 macOS 图在 Linux 主机跨目标解析，平台编译、链接和运行均待验证。

## 关键技术缺口及阶段门

1. **Wayland 启动**：公开入口 `gpui_platform::linux(gpui::WindowingModes::WAYLAND)` 可表达只允许 Wayland；隔离类型检查和源码分析见[启动接线](gpui-p0-wayland-startup.md)。无显示名称时断言，初始 attach 错误转为 panic，公开启动 API 未提供结构化 `Result`。仅有 `WAYLAND_SOCKET` 而缺少非空 `WAYLAND_DISPLAY` 的环境，当前 backend 选择也会断言。用户选择先推进常见显示名路径；[启动方案](gpui-p0-wayland-decision.md)提出独立诊断及真实收口方案，socket-only 兼容保留后续。产品 owner 仍须审查受控错误呈现，补丁/fork、进程包装等方案分别审查，环境预检或 panic 文本分类的保证范围需如实标注。P2 获准实机验证正常连接、失效 socket、仅 `DISPLAY`、双变量、继承 socket、headless 环境、退出与无回退。公开模式约束本身已具备，真实错误呈现和可靠收尾仍待解决。
2. **feature 与实际构件**：Linux 探针图的 `gpui-pre-linux` 未启用 `x11` 后端 feature；组件同时启用核心 `gpui-pre/x11`，锁中保留可选 X11 项。运行模式、依赖图、最终链接和动态加载分别核对；其他架构、profile、最终包及运行时均需各自证据。
3. **SDK 显式 Node 路径**：所查 SDK 1.4.0 RPC 使用 `spawn("node", ...)`，公开 options 未见 Node executable 选项；普通 Agent 和 workflow 均受影响，插件 CLI 另有直接 `node` 调用。P1/SDK owner 须提供并固定受支持的显式绝对路径 API/补丁或上游版本，核对源码、产物、无 PATH 依赖和真实 exit/stdio；插件 CLI 使用同一 resolver。缺少这些证据时 G1 及相关发行门保持阻塞。Git、shell、MCP 等外部工具保留各自路径和授权语义。
4. **协议与交互**：P1 先完成握手、双端结构校验、实际 owner、连接 incarnation、帧预算、背压及真实收口；P2 先用合成 fixture 与获准 Wayland 实机核中文 IME、跨块选择、变高列表和终端引擎。终端字符串链路存在截断与编码损失风险；原始字节及完整快照均为待验证方案，断档须显式报告。
5. **许可与资源**：[许可普查](../licenses/gpui-p0-license-inventory.md)的四图 576 个不同包版本均有包级声明，但其中 49 个包版本未命中许可/通知文件名规则，须逐项追索固定上游原文，文件名扫描结果本身保留其范围。后续已取得 GPUI Kit 固定提交的 Apache 原文；[资产审查](../licenses/gpui-p0-license-asset-audit.md)发现 12 个附加图标来源待核，其中 4 个引用 Segoe Fluent，需取得授权依据或采用经审查的替代方案。[自有资源探针](gpui-p0-asset-probe-evidence.md)验证了测试内白名单选择；上游构建输入、最终构件与源码包仍需独立审查。[49 包逐项核查](../licenses/gpui-p0-license-package-audit.md)、[终端新增依赖审查](../licenses/gpui-p0-license-terminal-audit.md)及 [Node/SDK 审查](../licenses/gpui-p0-license-node-audit.md)列出仍缺的固定版本版权、NOTICE、原生构件和 WASM 来源；最终产品、系统库及实际发行内容继续分别审核。法务/发行 owner 需补原文、来源、选择及适用义务；按真实 release 图和构件另行签收。

## G0 判断与后续签收

**G0 按用户同意的调整收尾。** 许可盘点和风险隔离方案已形成；未核清的素材、依赖和最终构件继续作为发行硬门。以下工作仍需按所属阶段闭合：

- 候选依赖许可原文、资源来源与适用条款尚有上述缺口，Node 侧依赖亦需实际发行图复核；未关闭时相关发行保持阻塞。
- Wayland 初始失败的受控用户可见诊断与收尾方案尚未确定，socket-only 环境存在已知断言路径；需由平台 owner 给出经过审查、满足产品启动要求的处置路线。P2 的真实 Wayland 验收独立保留，G0 的方案签收本身无需冒称实机通过。
- GPUI 与终端已有独立联合探针锁及 Linux 有限编译/合成测试，产品依赖锁、完整兼容和许可仍待核。各目标的发行构件、跨平台实机及零 WebView 运行签收继续归后续平台门和 G7。

SDK 的显式 Node 路径缺口已有具体 P1 处置候选，当前仍阻塞对应实现和 G1/发行；应在 G0 风险清单与责任分配中保留，且不得将现有 SDK 视作已满足随包路径要求。协议双端实现、P2 IME/终端体验和 P6 PTY 的真实验收同样按各自阶段门跟踪。

用户决定当前暂不设置性能数值目标；[历史提案](gpui-p0-performance-targets.md)仅供参考，无签收效力，数值目标不构成 P0 退出条件。完整应用如获准进行同机对照，结果和缺测分别报告；是否设置数值门另行决定。后续验证、构建、GUI、真实 PTY、认证、模型和用户数据访问分别依项目规则取得授权。

## 本次检查范围

本记录汇总各项文档及隔离探针证据；联合探针的具体构建、测试及失败记录见其证据文档。GUI、认证、模型调用与用户数据操作均未在本轮探针中执行。
