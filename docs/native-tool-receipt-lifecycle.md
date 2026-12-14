# 已完成工具回执自动回收

源码保留 SDK 和原 RPC 协议，以当前进程私有临时索引回收已完成对象。安装、打包与实际会话行为独立验收。

## 回收过程

- [AgentBridge](../src/main/agent/agent-bridge.ts) 为每个实际 BackendRecord／RpcClient 保存已见调用 ID。旧 ID 跨轮保持去重，后端替换使用独立作用域。运行列表和计时行只供展示，计费沿[运行事件](../src/main/agent/agent-bridge/run-events.ts)核对所属运行、后端、父调用及消费状态。
- 使用临时索引时，内存回执达到 384 条后，在登记下一个新调用前尝试[批量回收](../src/main/agent/completed-tool-receipts.ts)。运行中、用量未消费的对象及其全部 parent/root 祖先继续保留，已结束的独立叶子可先回收。旧 512 条准入上限已退出。
- 整批已完成 ID 记档成功后，才释放对应对象。查询或事务失败时保留原对象，该作用域继续用内存去重并接纳新调用。rollback 未确认时索引实例保留原错误。

聊天历史、工具结果、运行计费、子代理显示快照和原权限/计划/队列门保持各自原行为。已失败批次保持原结果，历史统计误记也保留原记录，后续恢复通过显式操作验收。

## 最小去重索引

`SqliteToolReceiptArchive` 使用 Node 内置 `DatabaseSync('')` 惰性创建连接私有临时数据库，无新增依赖。仅保存当前进程实际作用域和已记档的 toolCallId，省略参数、正文、结果和凭证；SQLite 管理临时文件及关闭清理。

SQLite 页缓存目标约 1 MiB。Bridge 的已见 ID 集合随所属后端的调用量增长，记录对象和 ID 的回收时点独立。

旧 `userData/tool-receipts/completed.sqlite` 及其 sidecar 保原样，当前实现无访问、迁移或删除。临时索引仅服务本进程来源生命周期，无跨重启恢复、FULL 同步、旧库路径巡检或重复 schema 防篡改协议；批量事务、rollback 未知及真实关闭门继续保留。长期用量账本独立保存。

普通停止在捕获的真实 stop/exit/stdio 及所属 RPC 屏障收口后退休来源并删除该 scope 去重行；有界 UI 等待到期保留原屏障，迟到真收口仅回收所属实例。已确认同会话 runtime 替换同样退休旧来源；后端重建使用新 scope。其他尚未明确退休的 scope 行继续保留。应用退出沿既有停止流程关闭索引，close 未确认继续保留数据库对象与失败状态。

## 验证边界

[回收](../tests/unit/agent/completed-tool-receipts.test.ts)、[索引](../tests/unit/agent/tool-receipt-archive.test.ts)、[Bridge](../tests/unit/agent/final-bridge-cleanup.test.ts)和[运行事件](../tests/unit/agent/subagents-bridge.test.ts)回归覆盖活动祖先、根／嵌套调用、跨轮重放、重复用量、故障后内存去重及作用域隔离。真实会话与发行环境另验。

子代理首个 starting widget 按真实运行中 root source 与当前记录容量最佳努力接纳，无预留配额/同步 ACK；来源随真实父工具结束、已确认 runtime 退休和显示到期回收，无累计批次/退休数量寿命门。显示失效仅降级为摘要，来源校验、费用、SDK 执行权限、并发及预算门保持。ComputerUse 活动来源、taint、外发审批与未知 watch 收尾继续保留各自生命周期门。
