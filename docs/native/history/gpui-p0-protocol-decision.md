# GPUI P0：版本化跨语言协议选型决定

状态：**P0 选定 P1 首选路线；实现与兼容性待验证**。本决定固定事实源方向、版本策略和实施责任，具体 schema、Rust 生成器、验证器及传输构件均尚未落地。[协议候选研究](gpui-p0-protocol.md)和[迁移计划 §5](../migration/gpui-migration-plan.md#5-跨语言协议与生命周期)保留详细生命周期及安全门；[功能约束](../../feature-contracts.md)与现有源码描述当前实际行为。

## 1. 核实证据

- [TypeBox 1.3.7 上游 README](https://github.com/sinclairzx81/typebox/blob/1.3.7/readme.md#overview)称其构建内存 JSON Schema，支持推导 TypeScript 静态类型；[Type 章节](https://github.com/sinclairzx81/typebox/blob/1.3.7/readme.md#type)同时区分标准 JSON Schema 与 JavaScript 扩展类型。[Schema 章节](https://github.com/sinclairzx81/typebox/blob/1.3.7/readme.md#schema)称编译器支持 Draft 3 至 2020-12，提供 `Compile`、`Check` 等接口。这是上游声明；特定输出、关键字和另一实现的一致性仍须验证。
- 项目 [`package.json`](../../../package.json) 和 [`package-lock.json`](../../../package-lock.json)固定直接依赖 `typebox` **1.3.7**；[npm 官方版本元数据](https://registry.npmjs.org/typebox/1.3.7)的 tarball 和 SHA-512 integrity 与锁文件一致。此处比对元数据，尚未下载归档并独立核对内容、签名或 tag 与归档的逐文件对应关系。
- 同一锁文件中 `@earendil-works/pi-coding-agent`、`pi-agent-core`、`pi-ai` 为 **1.4.0**，各自依赖 TypeBox **1.3.27**；因此桌面协议源使用的顶层 1.3.7 与 SDK 的嵌套副本分开固定，禁止为协议试验改动 SDK 依赖或假设两者同一实例。具体解析路径和打包去重效果在 P1 构件中核验。Node 随包精确版本仍是[独立候选](gpui-p0-node-design.md)，与 TypeBox 版本各自管理。
- 当前 [`pion-api.ts`](../../../src/shared/pion-api.ts)是 TS API 声明，[`ipc.ts`](../../../src/shared/ipc.ts)列 Electron 频道，[preload](../../../src/preload/index.ts)转发，[`owner.ts`](../../../src/main/ipc/owner.ts)核真实主窗口与活主帧；领域注册、执行层和异步复核各有职责。它们提供迁移来源，尚未形成可执行的 GPUI 版本化跨语言 schema。当前 [`WireEventInput`](../../../src/shared/types.ts)允许未知事件类型及字段，且 `WireEntry.parentId` 可为 null。

## 2. 首选与边界

**P1 首选：TypeBox 1.3.7 编写受限的桌面协议 schema，导出版本化 JSON Schema；Node 与 Rust 各自对同一版本执行运行时结构校验，随后做领域语义校验。** TypeScript 类型从同源定义推导；Rust 优先评估从导出 schema 生成类型，再经 serde 解码。结构校验、反序列化、owner/执行授权分别负责各自边界。

目标导出初选 **JSON Schema Draft 2020-12**，以明确 `$schema`、版本化 `$id`、固定受限关键字和本地引用闭包表达；P1 先核实际导出、TypeBox validator 与 Rust validator 的支持和一致性，随后冻结可用子集。暂不采用 TypeBox 的 JS 扩展类型、依赖环境的自定义 format、未核语义的正则或远程引用。具体格式/正则启用须有一致性证据。TypeScript 类型推导和 serde 解码各自只提供部分保障。

| Rust 表示 | 价值 | P1 准入条件 |
| --- | --- | --- |
| **代码生成优先评估**：如 [Typify](https://docs.rs/typify/latest/typify/) 消费导出 schema | 减少双份模型，生成结果及变化可审核 | 固定候选版本和许可；以共享正反例验证联合、嵌套对象、开放事件、未知字段和 missing/null 的保真度及重生成稳定性。上游支持说明仅作候选依据，实际生成与兼容尚未验证。 |
| **手写 serde 备选** | 复杂有界开放事件及 presence-aware 类型可精确控制 | 每个手写类型映射到同一版本 schema；显式字段策略，双向编解码及共同反例验证，CI 检查漂移；不得因生成失败省略 schema 校验或静默缩减语义。 |
| Rust-first schema / 二进制 IDL | 可另评 | 现有 API 与开放 JSON 事件需额外映射和对照证据，暂缓作为首轮事实源。 |

`serde` 默认未知字段处理、`deny_unknown_fields` 与 `flatten` 的约束见[官方容器属性](https://serde.rs/container-attrs.html#deny_unknown_fields)和[flatten 文档](https://serde.rs/attr-flatten.html)。无论类型生成或手写，Rust 均需校验同一 schema、限制资源并执行领域语义；序列化成功仅说明对应解码路径成立。

## 3. 版本与演进规则

1. **仓库内单一事实源**：P1 在 `src/shared/desktop-protocol/` 定义版本化消息族，导出可复现 schema 与清单；清单记录 draft、`$id`、消息族、源版本、工具版本、引用与内容摘要。导出产物、版本差异和锁文件经评审；CI 在授权配置后比对重生成结果，禁止未经评审漂移。
2. **依赖固定**：沿用顶层 TypeBox `1.3.7` 和 npm lock 的精确版本/完整性；Rust `serde`、schema validator、候选生成器及其传递图由 P1 选定精确版本并提交 Cargo.lock，记录许可和工具链。任何升级独立变更，重做双端语义样例、生成漂移及安全审查；未知项保持待决。
3. **协商**：引导握手本身使用双方已明确支持的最小版本化格式，协商主版本、消息族和必要特性；无交集或必要能力缺失时可见失败。控制请求、回复、ACK 及其嵌套字段默认封闭；新字段、变体或能力仅在双方已协商支持后发送。删除字段、改变意义、增加必填及降低安全保障需主版本/显式迁移评审；双版本共存窗口与退役日期按实际兼容证据确定。
4. **公开事件分层**：严格校验外层版本、来源、序号和领域 target；真实来源的私有 widget/usage 先在后端消费。已知事件按对应 schema 校验，畸形已知事件显式报错或标记显示断档；未知 type 仅保留有界 JSON 并安全忽略，禁止推进权限、完成、清理或计费。快照只恢复显示，空 final 保持权威。
5. **数据表示**：缺失、显式 null 与空值分别建模；宽于 JS 安全整数的整数用规范十进制字符串并验界。明确 UTF-8/UTF-16 索引单位、拒绝重复键、孤立代理的受限处理及平台路径无损边界；字节、节点、深度及各消息族预算独立限制。无法无损表示的值须显式报告并保源，禁止静默替换。详见[协议研究 §3](gpui-p0-protocol.md#3-数据表示提案)。
6. **传输独立于 schema**：首选受控继承式私有管道与有界长度分帧，控制/数据的容量、顺序屏障及平台句柄待 P1 原型证据；连接身份由宿主/真实 owner 建立，payload、nonce 和请求 ID 仅作比对或关联。断连、取消及超时之后，原 pending 和实际资源收口仍由所属 owner 管理。

## 4. P1 分阶段交付与责任

职责为实施角色，具体人员由项目集成人分配；共享 schema 和入口装配由集成人统一协调。

| 阶段 | 负责角色 | 交付与门 |
| --- | --- | --- |
| 1. 定义与清点 | 协议集成人、各领域 owner | 从 [API 清单](gpui-p0-api-inventory.md)及实际发布端逐族映射请求/事件/快照，标注权限、真实身份、私有消费、字节预算及非 JSON 内容；先选握手、只读状态和合成事件纵切，真实派发保持关闭。 |
| 2. 冻结 schema 子集 | Node/协议 owner、安全 owner | 编写 TypeBox 源、版本化导出和 manifest；确定 2020-12 引用、对象闭合、数字、字符串及 format 策略，建立正反例。确认顶层 1.3.7 解析及与 SDK 副本的边界。 |
| 3. 双端校验与类型 | Rust/协议 owner、Node owner | 锁定候选 validator 和生成器版本，用相同 schema/合成样例比较两端接纳结果；对比生成与手写 serde 的字段存在性和开放联合保真度，再记录实际方案。失败先缩小经批准的语法子集或重新选型，原有领域行为保持。 |
| 4. 传输与生命周期 | 宿主/sidecar owner、平台 owner | 定义帧、预算、握手与连接 incarnation，核 FD/句柄白名单、控制进度、断档及屏障；请求按实际 owner/target 入槽，逐项建立取消、迟到、重连和真实退出收据。Linux Wayland 首轮，Windows/macOS 各自验收。 |
| 5. 集成签收 | 集成人、安全与质量 owner | 对照 Electron 领域实现及功能约束，审查权限、快照、资源收口和版本冲突；报告执行授权、样例覆盖、平台与实际限制。G1 以[迁移计划](../migration/gpui-migration-plan.md#p1宿主解耦与-node-sidecar)为准，合成结果与真实运行分别记录。 |

## 5. 有证据要求的待决门

| 待决 | 后续证据 | 缺口期间 |
| --- | --- | --- |
| Draft/导出/双端 validator 语义 | 固定版本输出与共享正反例，覆盖 `$ref`、`additionalProperties`、组合、默认值、数值、format、正则、Unicode 长度及资源预算 | 方案处于候选阶段，协议兼容性待验证。 |
| Rust 类型生成或手写 | 固定工具的生成源码与漂移检查；已知/未知事件、optional/null、嵌套封闭字段及双向 round-trip 对照 | 生成路径尚未获准作为已验证实现；需保留手写候选。 |
| 既有数据可表示性 | 按真实源码清点非 JSON 值、重复键、Unicode 孤立代理、路径、图片和终端字符串；合成样例及受限情况处置 | 涉及无法无损表示的操作保持受限，保原数据及真实 pending。 |
| owner、流控、退出 | 真实来源/窗口/连接登记、跨通道屏障、可恢复快照水位、FD/句柄继承、断连后 SDK/PTY/helper 和 stdio 收口的定向证据 | 未建立正面凭证时保持隔离；禁止自动重发副作用或启动替代 writer。 |
| 依赖及平台 | 固定 Rust 依赖图、许可与目标平台编译/句柄验证；Node 和 SDK 运行时构件按独立方案验收 | 未核验的平台和构件保持待验收。 |

本次仅只读查阅项目文件、上游 README 和 npm 版本元数据，并新增本决定文档；未运行测试、类型检查、构建、GUI、认证或模型调用，未读取用户数据。任何后续执行沿项目授权规则分别确认。
