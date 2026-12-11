# S01 第二轮只读审计

## 覆盖

- `src/main/agent/agent-bridge.ts:1–1400` 全段已读，118/118 词法候选逐行归类，未读区间为空。输入中的 869 是全文件候选数。
- 源文件 SHA256 与输入一致。补读 `1400–1511` 理解跨界函数；1400 后起始分支交下一段，未重复计数。
- 42 个机制，21 个政策组：10 个 extra-policy、4 个 repeated-admission，其余为产品规则、协议、身份、资源与格式。
- 完整字段、全部候选映射和来源证据在同名 JSON；6 条未核问题独立保留。

## 主要扩大

1. **只读查询升级隔离**：`readCapabilityCommands` 在 client/来源验证失败时调用隔离（`agent-bridge.ts:870–898`），设置页读取也会走此路径。`quarantineCapabilityBackend` 同时设置 backend.quarantined、cwd 集合和 session 路径集合（`:1003–1011`）。本段没有解除实现。
2. **已拒绝RPC继续扩大影响**：control 已调用后遇非白名单负回执（`:1057–1058`），或能力替换调用后任意异常（`:1273–1279`），均进入上述隔离。实际 Promise 槽在 finally 释放，隔离状态独立保留。
3. **多层应用前置与严格读回**：全局调度受导出、迁移、提供商、其他 backend 等操作制约（`:1072–1099`）；每步重复核 owner/idle（`:1142–1151`），替换前叠加 SDK state、FS 与 SessionManager（`:1156–1174`），最后严格比较模型、思考和名称（`:1261–1264`）。
4. **候选外补漏**：子会话隐藏过滤（`:247–258`）；384/512 回执阈值（`:454–458`）；命令三项白名单和字段截断（`:908–914`）；目录 unavailable 降级/公开字段筛选（`:948–974`）；同修订尝试抑制（`:1087–1091`）；原生认证关闭自动外链（`:737`）。

## 来源

- 固定比较 `main@2c4e063db548c7868587cecee28667823642adcc`，读取 `git show` 精确段和 `git diff main`。
- 24 个机制保有 main 原段；7 个含 main 与原生适配；11 个相对当前 main 新增。main 已有的配额、隔离和重复准入仍列 Pion 额外层。
- 相对 main 新增集中于宿主服务、FD3/policy pipe、原生 Git mutation、原生认证及 ComputerUse 实验桥。最早引入提交、历史分支来源和具体 LLM 作者未核。
- 本段相对 HEAD 的工作树变更仅类型 import，无新增运行机制。
- 只读安装 SDK **1.4.0** 的公共导出和 RpcClient：确认 prompt/steer disposition、new/switch cancelled、30 秒请求超时以及 spawn/process 赋值顺序。安装件带 Pion host/FD3 补丁，原始发布包未对照。

## 未核

6 条问题详见 JSON：原始 SDK 与服务端替换/shutdown；回执去重与预算的上游对应；隔离集合完整释放与消费者；原生新增最初 Git 来源及 Git helper；能力 helper/Store/SessionManager 内部；busy 与 attempted 状态的全部唤醒路径。

仅完成源码静态读取、Git 比较、hash 与 JSON 字段/候选覆盖校验。生产文件、旧输出及 manifest 保持原样；未执行测试、构建、GUI、网络、认证或 SDK。
