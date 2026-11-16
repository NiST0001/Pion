# GPUI P0：跨语言 schema 与传输可行性

状态：**静态研究与 P1 候选提案**。本文件未实现协议，未选定 Rust crate 版本、生成器或平台句柄方案，也未证明可运行。现行行为以 [API 清单](gpui-p0-api-inventory.md)、[功能约束](../../feature-contracts.md) 和源码为准；目标门槛见[迁移计划第 5 节](../migration/gpui-migration-plan.md#5-跨语言协议与生命周期)。本提案供 P1 原型检验，授权、策略和资源收口语义保持原样。

## 1. 现状与问题边界

- `src/shared/pion-api.ts` 声明 TS API，`src/shared/ipc.ts` 定义 Electron 频道，`src/preload/index.ts` 转发；领域 owner 和主帧/异步复核在主进程实现。TS 类型本身无运行时效力，也尚未形成 GPUI 跨语言 schema。
- `package.json` 直接依赖 `typebox` 1.3.7；`src/main/agent/computer-use.ts` 等使用它描述工具参数，部分对象显式 `additionalProperties: false`。这支持复用经验，现有工具 schema 的覆盖范围与未来桌面协议是两件事。
- `src/shared/types.ts` 的 `WireEventInput` 包含已知事件和 `{ type: string }` 开放事件；`WireMessage`、`WireEntry` 也允许扩展字段。`onEvent` 与 `SessionInfo.liveState.events` 均可能承载此类投影；私有 widget、usage 必须先按真实来源消费。API 清单第 5、6 节列出订阅、空会话列表、队列身份和复合变体。
- 当前 Electron 订阅返回单个 unsubscribe；该动作只退订 UI 监听，资源停止另有实际生命周期。新通道的连接、握手、序号和 ACK 均属目标设计，当前 IPC 未承诺它们。

## 2. 候选与研究结论

| 候选 | 价值 | 限制与 P1 判断 |
| --- | --- | --- |
| **首选原型：TypeBox 定义受限 JSON Schema 子集**，导出带明确 draft 的机器可读 schema；TS 静态类型及 Node 运行时验证复用同源定义；Rust 对同一 schema 验证后以 serde 解码 | 延续现有 TS 工具栈；JSON 可表达开放载荷；两端可对同一结构运行验证。[TypeBox 1.3.7 文档](https://github.com/sinclairzx81/typebox/blob/1.3.7/readme.md)说明 JSON Schema 构造、静态类型和运行时验证能力；[Rust jsonschema 文档](https://docs.rs/jsonschema/latest/jsonschema/)说明 schema 校验能力 | 锁定同一 draft、关键字子集与依赖后才可评估一致性；TypeBox 的 JS 扩展类型、格式、正则、数值及引用解析需逐项核验。禁止把 TS 类型推导或 serde 成功解码单独当成完整验证。原型通过前属于建议 |
| TypeBox/JSON Schema → Rust 类型生成（[Typify](https://docs.rs/typify/latest/typify/)）+ schema 验证 | 减少重复声明，生成结果可纳入版本审查 | 文档说明部分灵活 schema 的 Rust 映射需取舍；开放对象、混合联合、缺失/null 的准确性须实测。生成失败或丢语义时可先手写少量 serde 类型并由共享 fixture 双向核验；不得静默简化契约 |
| Rust serde + [Schemars](https://docs.rs/schemars/latest/schemars/) 生成 JSON Schema，再生成 TS | Rust 类型先行，serde 和 schema 均从 Rust 派生 | 面向既有 TS API 需重建领域表示；schema 输出与 TS 生成器仍需跨语言验证，开放事件和缺失/null 仍有歧义。P1 保留对照，暂不优先 |
| Protobuf 等 IDL/二进制 | 有显式消息与演进工具链 | 现有开放 JSON 事件需额外设计有界 `Value` 投影及版本映射；控制协议和生成体系要整体重建。当前缺实际对比证据，暂不选 |

[JSON Schema 对象规则](https://json-schema.org/understanding-json-schema/reference/object)支持 `additionalProperties` 等约束；组合 schema 的附加属性作用域需单独验证。serde 默认忽略 JSON 未知字段，`deny_unknown_fields` 可拒绝未知字段，且与 `flatten` 组合受限，见 [serde 容器属性](https://serde.rs/container-attrs.html#deny_unknown_fields)、[flatten](https://serde.rs/attr-flatten.html) 和[枚举表示](https://serde.rs/enum-representations.html)。schema、serde、语义校验分别承担结构、解码与领域责任；均需显式配置，避免默认值差异决定安全行为。

### 2.1 拟定 schema 事实源及演进

1. 每个版本导出固定 draft、受限关键字集合、消息族及生成物；CI 将生成结果与源对照，禁止未审阅漂移。Rust 优先评估生成类型；生成器遇到开放字段或联合不忠实时停用该生成路径，手写类型需在同一 schema 和共享样例下核验。`jsonschema`、Typify 及其版本、格式/正则行为均待评估，以上链接的 `latest` 仅作为候选说明。
2. 启动时协商协议主版本、受支持消息族和必要特性。控制消息的新增字段或新变体只有双方协商支持后发送；未知命令、控制标签、字段、非法组合明确拒绝。主版本或必要能力不匹配可见失败，禁止降级绕过策略。
3. 控制请求、回复、内部 ACK 和其嵌套对象逐层封闭，明确必填、可选、null、数值范围及版本；权限决议、路径、请求 target 均由领域语义二次校验。默认值只有各字段明确约定时可用；删除字段、修改含义和强制字段升级需版本规划。
4. 事件外层的版本、来源、序号、target 和投影类型严格验证。经真实来源/私有消费处理之后，公开事件内容允许有界开放字段；先按 `type` 分派，已知事件按对应 schema 验证，已知类型畸形按协议错误或显示断档处理，禁止降为未知事件绕过检查。未知类型保留有界 JSON 值并安全忽略，仅用于兼容显示，绝不推进权限、任务、计费、完成或清理状态。P1 核验真实消费顺序，保留现有允许的未知内容和最终消息语义。
5. 必填、缺失与显式 null 分开：例如 `WireEntry.parentId: string | null` 与可缺省 `sessionPath`、`taskSnapshot` 有不同意义。serde 的普通 `Option` 对缺失/null 可能合并，须用 presence-aware 表示或先检查 JSON 对象；禁止用 `[]`、`0`、空串替换未知/错误。快照与增量依据真实身份和修订合并，空 final 具权威性。

## 3. 数据表示提案

- **分帧与预算**：帧为固定宽度无符号长度头 + UTF-8 JSON，长度按字节计；字节序、头宽、每族最大值、最大深度/节点数/字符串字节数在 P1 固定并握手核对。读取长度前仅保有界头，校验后才分配；截断、超限、非法 UTF-8、重复对象键和畸形 JSON 拒绝，禁止以修复字符或最后同名键覆盖。解析器须在丢失重复键信息之前检查。正文、图片、历史和工具预算沿领域现有门，历史走真实分页；全帧上限须容纳经批准的既有族，避免误缩功能。单次图片/二进制 JSON base64 成本与分段策略待实测，ComputerUse 原图继续留在后端。
- **Unicode 与索引**：[RFC 8259 §8](https://www.rfc-editor.org/rfc/rfc8259#section-8)提示未配对 UTF-16 代理会导致互操作异常。JSON 字符串提案仅接纳 Unicode scalar 序列，拒绝转义孤立代理；JS 发送前检查，Rust 严格解码。现有 JS 内容可能含孤立代理，P1 须清点来源及无损兼容方案；出现时显式报告表示受限，保留原始数据与操作槽，不以替换字符改写路径/正文或宣称原样交付。游标、选择范围明确标注 UTF-16 code unit、UTF-8 byte 或 Unicode scalar；跨端转换检查边界，禁止截断代理对/多字节序列。JSON Schema `maxLength` 与 JS `.length` 的单位差异需样例核验，字节预算单独实施。
- **数字/时间**：JSON 整数只用于安全整数范围及更窄的领域上限；超出 JS 精确范围的整数用规范十进制字符串，约定符号、范围、前导零及单位，Rust 解码前验界。RFC 8259 §6 指出 ±(2^53−1) 的互操作整数范围；计数、revision、序号都须溢出拒绝，绝不回绕。浮点仅接受有限值并按字段约定精度，拒绝 NaN/Infinity；金额继续作为 SDK 估算。时间保留真实来源/单位/时区和缺失语义，用户消息 SDK 时钟及真实 `agent_settled` 收据沿现有契约，禁止由传输补造时间。
- **路径**：路径作为领域 owner 发出和接纳的精确值，分清 cwd、sessionPath、项目相对路径与平台形式；不做大小写折叠、Unicode 归一、分隔符改写、shell 展开或按显示名猜身份。既有普通编码路径和图片字面路径各自沿原策略。Unix 非 UTF-8 文件名、Windows 路径编码及 JS/SDK 既有字符串边界待清点；无损表示与真实 owner 校验未建立前保守报告受限，禁止有损替换后操作。路径值本身非认证或 OS 沙箱。
- **机密与诊断**：认证输入、提问、正文、图片与原始工具内容禁止进入通用帧日志；控制错误返回有界安全码，内部诊断遵循现有敏感信息约束。帧长度、序号及性能指标也应限制暴露范围。

## 4. 私有传输与生命周期提案

### 4.1 启动与信任

首选 Rust 创建受控子进程 Node sidecar，继承式私有字节管道、独立 stderr；对照本地 socket 的权限与清理成本。优先研究双向控制和双向数据各自独立管道，目标是大数据帧排队时仍能处理撤权、终态与内部 ACK；具体 FD/Windows 句柄建立和继承白名单均待平台验证，禁止向 SDK、PTY、包管理器和 worker 子进程泄漏。stdout/stderr 的现有用途须实测，不假设已空闲。进程关系和受控句柄建立通道归属；随机 token、请求 ID、payload 的 owner 字段只关联/比对，均非独立认证。

Rust 持有真实窗口生命周期，Node 将实际连接登记到主机提供的受控窗口 incarnation；调用方无法凭 payload 登记任意 owner。握手校验版本、消息族、连接代际和实际受控启动上下文。每次请求先绑定接收连接、真实窗口及操作槽，再核领域 target；异步返回前再核连接/窗口、cwd、session、backend/client、run、revision/generation，A→B→A 旧结果保持退休。不同域的 target 不应被降为通用字符串。

### 4.2 顺序、背压与饱和

- 控制与数据各有有界队列及内存预算，控制留出撤权/终态/内部 ACK 专用容量；多路使用公平调度，读写各自持续推进。Node [stream 文档](https://nodejs.org/api/stream.html#buffering)指出 `highWaterMark` 是阈值；[`write()` 返回 false 后等待 `drain`](https://nodejs.org/api/stream.html#writablewritechunk-encoding-callback)，它本身并非硬上限或资源收口证明。上层必须另行限制待发内存及准入。
- 同一来源的数据事件有单调序号，控制和数据分离后跨通道没有天然总序。终态、快照及需要先看到增量的控制消息携带所属数据水位/屏障，接收端等已接纳序号或显式断档同步；控制/撤权和内部 ACK 自身始终可处理，禁止等待 UI 绘制。快照的 revision、水位与来源必须原子捕获或提供可验证的切换规则；禁止将后到旧快照覆盖新增量。
- 可合并的纯显示增量须按同一来源/序号拼接并保完整正文，禁止合并权限、原始私有 widget、usage 或终态；超过预算时标记所属显示断档，停止接受该流的后续显示增量并请求有界真实快照/分页同步。逐消息族登记快照是否完整、真实身份、revision 与水位的原子获取方式；同步仅恢复显示，不重新派发工具或计费。若源端无法提供完整等价快照（包括终端后缀截断），明确显示缺失并保旧结果，禁止冒充完整正文。
- 控制饱和先限制新业务准入，真实权限请求、撤权和 ACK 保留原 owner 状态；若无法保证进度则标记通道失败、撤销发布资格并按真实收尾隔离。UI 关闭后内部 watch/unwatch 和资源释放回执继续处理；通道或 ACK 未知仍持槽。上限、调度和实际公平进度是 P1 验收项目。

### 4.3 请求与关闭

- 区分本地拒绝、已登记待派发、已调用/送达未知、已确认结果、实际资源收口；`requestId` 按连接及 owner 唯一，重复请求只可返回同一已确认结果或未知，禁止重复执行。P1 拟按连接代际采用单调且不复用的 ID；去重记录容量、可安全退休的水位及满额拒绝新准入须明确，避免淘汰后当作新请求。跨重连的送达未知项继续由领域 owner 隔离。客户端断连或超时撤销发布资格，原执行/RPC/文件事务仍由原 owner 持槽；重连快照只恢复显示。
- 关闭新准入、撤销窗口交互及图片交付许可后，按实际依赖并行启动停止/自有输入释放；持续处理必要的内部 RPC 和 ACK，再汇合真实 pending、SDK stop、进程 exit 和 stdio close 等。复用 `src/main/process-exit.ts` 的共享停止 Promise 与领域原有独占门。取消、逻辑 stop、窗口关闭、通道 EOF、超时和远端收费状态分别记录。
- 原 sidecar 断连后接管真实收尾；仅旧 sidecar、SDK writer 和相关 stdio 实际收口且领域门满足后准入替代 writer。未知 marker/锁/进程状态继续隔离，禁止按 PID、年龄或重启清除。ComputerUse 继续按计划 §5.4 的来源、授权、图片、GPU/FD/线程及真实回执硬门执行；本提案不开放相关路径。

## 5. 最小 P1 验收矩阵（待授权执行）

| 场景 | 最小证据与通过条件 |
| --- | --- |
| schema 与版本 | 固定 draft/依赖/导出结果；同一共享正反例由 Node 和 Rust 校验，涵盖嵌套未知字段、联合、optional/null、范围、默认值及版本不匹配；控制严格拒绝，错误可见。生成 Rust 类型如采用，检查生成漂移和反序列化一致性 |
| 开放事件与私有消费 | 已知合法/畸形及未知 type、扩展字段同时覆盖 live 和 snapshot；未知事件安全忽略，私有 widget/usage 来源先消费且只一次；空 final、来源与真实 entry/revision 接纳正确，快照无副作用重放 |
| 编码与帧 | 两端交叉编码解码：汉字、补充平面字符、UTF-16 索引边界、孤立代理、坏 UTF-8、重复键、安全整数边界及超界十进制、浮点非有限、缺失/null；检查半包/粘包、超长、深嵌套、截断和关闭，均有界且无损或显式拒绝 |
| 路径与领域身份 | exact cwd/session、特殊字符、相似但不同路径及平台边界；旧 owner、旧 revision、A→B→A、不同 backend/run、空 `onSessions` 场景均禁止跨作用域发布；非 UTF 路径覆盖受限处理 |
| 传输与饱和 | 受控慢读/大帧持续发送时，撤权、终态及内部 ACK 有实际进度；预算上限、顺序/跨通道屏障、断档及快照恢复可观察；控制通道断开后真实 pending 持槽 |
| 请求与关闭 | 重复请求、派发前失败、派发后断连、取消/超时、迟到回包、退出与 stdio close 分别注入；副作用最多一次，新 writer 等真实收口，未知继续隔离，内部清理无 UI 也能推进 |
| 平台与继承 | 隔离构件上核 Linux Wayland 受控管道、FD 白名单及子孙进程不继承；Windows/macOS 按发布范围单独核句柄和清理，任何未验证平台明确标记。无需 X11 路线 |

该矩阵是 P1 最小原型门，领域行为、ComputerUse、模型和收费路径各有独立验收，样例或 mock 成功只证明其覆盖范围。

## 6. 未验证点与 P1 决策

1. TypeBox 1.3.7 的实际 draft 导出、全部拟用关键字与 Rust validator 对 draft/format/regex/引用解析的一致性；serde、Typify 对开放 union、缺失/null、宽整数及未知字段的实际映射和版本许可。须锁版本、记录 fixture；失败先缩小支持子集或另评候选，不静默放宽。
2. 现有事件私有消费顺序、所有消息族大小/深度和可能包含的非 JSON 值、孤立代理及非 UTF 路径仍需源码清点；待确认统一预算可容纳既有语义。端到端零损传输尚无证据。
3. 多管道的 FD/Windows 句柄继承、受控启动、跨平台读写/断开、背压和公平调度尚无运行证据；跨通道屏障与快照一致性需要原型证明。独立管道本身不自动保证协议进度或认证。
4. 真正的窗口登记、owner 重连、旧进程隔离、并发停止依赖图以及 SDK/PTY/helper 各领域收口仍须沿源码逐项建模；异步 RPC 收口与 provider 底层请求及收费状态分开。
5. 本轮仅阅读源码、计划及官方资料；未运行测试、类型检查、构建、安装或 GUI，未验证真实平台、远端服务或收费。P1 原型执行及任何实际认证、模型/输入/ComputerUse 验证均按项目规则分别取得授权。

## 参考资料

- [TypeBox 1.3.7 README](https://github.com/sinclairzx81/typebox/blob/1.3.7/readme.md)：JSON Schema 构造、TS 静态类型与验证。
- [JSON Schema 2020-12 Validation](https://json-schema.org/draft/2020-12/json-schema-validation)、[对象关键字](https://json-schema.org/understanding-json-schema/reference/object)：结构约束与对象字段。
- [Serde 容器属性](https://serde.rs/container-attrs.html)、[枚举表示](https://serde.rs/enum-representations.html)、[flatten](https://serde.rs/attr-flatten.html)：解码属性及限制。
- [Rust jsonschema crate](https://docs.rs/jsonschema/latest/jsonschema/)、[Typify](https://docs.rs/typify/latest/typify/)、[Schemars](https://docs.rs/schemars/latest/schemars/)：候选验证、生成与反向生成；版本均待锁定。
- [RFC 8259 §4、§6、§8](https://www.rfc-editor.org/rfc/rfc8259)：重复键、数字和 Unicode 互操作风险。
- [Node.js Streams](https://nodejs.org/api/stream.html#buffering)：缓冲阈值、`write`/`drain` 与背压。
