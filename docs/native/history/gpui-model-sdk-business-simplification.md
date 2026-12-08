# 模型／思考业务简化（#26、#34）

用户同意清理额外业务限制、重复读取、普通模型失败隔离和打开面板时额外的 Start／Resume；明确暂保 G1 单帧 1 MiB、输出队列 4 MiB、字段 64 KiB、模型分页至多 32 行。

## 当前实现

- **直接 SDK 语义**：捕获实际 client，调用一次模型／思考 setter，再取一次显示快照。SDK 自行查模型、认证及调整支持档位。已有会话身份回执时省去预读，缺身份才补状态查询；通常读取一次 State 与一次模型目录，思考档位复用 SDK 同一模型样本。business 的目录预检、重复读取及严格读回相等检查退出，接受 SDK 实际档位。普通失败仅结束当次，可明确重选，零自动重发或模型专属 quarantine。
- **选择器保持冷态**：打开仅查已有 runtime 或固定来源本地目录，零额外 Start／Resume／认证。冷目录卡片沿原提供商可见性过滤，完整目录仍供精确命令与子代理使用；显示只读来源，无已应用标记。显式 New、会话行与真实 Send 沿原准备流程。
- **局部单槽**：模型域与 Send／Abort／Mode／Git 的通用 mutation lane 分开。模型请求沿原单槽和最后明确目标串行；流式、压缩、排队、草稿、审批、命令及媒体准备无全局模型空闲门。反向的模型 pending 对发送、权限／问题答复、附件／引用、队列和普通导航的阻断也退出。Mode／YOLO 原规则保留。
- **实际收尾**：所属 backend 的 `modelControlPromises` 观察真实 SDK 与偏好保存 Promise，纳入原 writer shutdown；Send 按原路由执行，首发沿原直接调用路径。实际 SDK runtime 替换守所属 apply Promise 与 writer 收口；普通模型失败保当次错误、原稿及后续显式操作资格。其他域真实关闭未知仍归原服务。
- **归属交接**：Node 模型 guard 核实际选择对象和私有 view 身份；Stop 的准备代际变化保原 lease，真实 A→B→A、换 client／view 或关闭退休旧采用资格。view 数值 ABA 也退休旧结果。首发同 SDK prepared→bound 由真实 Send accepted 回执交接，Rust 保原 wire ticket／旧 target 核回包，模型零重发；草稿 journal 的辅助升版等所属请求收口。分页 target 改变时原显示保留，下一根读取重建对应游标。

权限、deny、项目信任、ProviderVisibilityStore、SDK auth、费用、编辑 Entity、草稿／媒体、IME、F12 焦点、首击、短窗与真实进程／FD／GPU 收尾保持。上述策略归 Pion；SDK setter 的目录、认证和支持档行为归 SDK。

## 验证范围

收据目录：`/tmp/pion-model-sdk-clean.1QAiqUFL/`。

- `verified/`：Node 类型检查通过，8 个相关文件共 226 项回归通过。涵盖域、Bridge、实际服务组合、Stop／首发交接、view ABA、普通失败重选和原传输投影。
- `last/`：清理失去调用方的准备提示 helper 后，最终 Rust 库 305 项、应用 604 项通过；普通运行保留 16 个 ignored，另明确选择两项状态栏 stdio、一项首发交接 stdio，3 项均匹配并通过。Release／Node 与 Debug 构建通过；源码及二进制哈希见 `delivery.json`。
- Headless／合成 stdio 使用本地临时 fixture；零真实 SDK 工厂、提供商请求、认证、用户资料或 GUI 操作。原实窗事故、实际 IME／激活点击、FPS、R/W 和业务验收保原待验项。
- 初轮 TypeScript 类型标注、旧 writer 集合断言、冷目录 fixture 缺名称及只读标题断言失败留在根目录与 `final/`；修正后的当前结果独立记账。

[入口可靠性](gpui-model-picker-open-reliability.md)与[连续调档](gpui-picker-continuity.md)的旧收据保原快照，本轮行为按此记录接续。未提交或推送。
