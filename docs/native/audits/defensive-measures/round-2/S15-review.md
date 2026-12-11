# S15 第二轮只读复核

- 覆盖：20 文件/20 生产段全部读完；392 候选全部映射，未读生产范围 0。归并 56 个机制，4 项来源/跨模块问题待核。
- 最严重扩大：`agent-pipe.ts:406` 的参数解析在单请求错误结算外；任何参数解析抛错进入 `finally` 退休全业务连接。普通已派发 SDK/业务失败在 `:445-450` 只回本请求失败并减槽。
- 域 0 完整可达清单：`GitSnapshot`、`VerificationRuns`、`VerificationLog`、`pion:native-clipboard`、`pion:native-generated-image`。拥塞先收缩可恢复显示，仍交付失败在 `agent-pipe.ts:352` 退休全连接。未知未来 channel 默认 0；白名单外 legacy 事件由 service 静默丢弃。
- 域 1/2/4/8 使用工作树新增合并失效提示；`AgentTree` 有域映射但被 service 白名单排除。
- `policy-pipe.ts:322-339,359-360`：生图 begin/chunk/commit 断线保原 pending，并有显式无出口 `Promise<never>`；bind 走普通 reject。累计 512 调用配额、image 事务残留、真实未结束 lease 各自独立。
- 显式只读 10 方法、1 MiB 主帧/4 MiB 总输出、28+4 请求槽、512 B 提示、单拒绝槽、EOF 与真实 write/exit 收口分别计账；它们与普通 SDK 拒绝分开。Profile pipe 与诊断端点另列。
- SDK 实证：安装版本 `1.4.0`；已读 public `rpc-client.js:26-90,370-507`、`rpc-mode.js:602-645`。SDK 普通 JSON/命令错误回单次错误；已安装 RpcClient 含 Pion host patch，未当作无补丁上游。
- main 实证：`main:src/main/tool-permissions.ts:637-686` 已有 deny/forced/canRemember；`main:src/main/agent/agent-bridge.ts:1214-1217` 已有 sessionOperation。main 缺 host 路径仅作路径差异证据。工作树事件恢复由 `git diff HEAD` 实证。
- 补漏：内部槽/共享内存拒绝、历史工作流目录名字保护、只读任务历史的信任过滤、冲突 push 1/8 阈值、跨项目登记重复核验、remote shutdown 拒绝后 set 删除被跳过、native shutdown 聚合与缓存失败。

## 未核

1. DEFAULT_MODEL 精确定义。
2. SDK tool-call/execute 对象身份及 confirmProcessExit 全部调用链。
3. SDK pin/目录证明/remote shutdown/导入额度内部细节。
4. 所有机制逐提交来源；已读证据以 JSON 为准。

仅新增本轮 JSON/MD；未改旧审计或生产。静态 JSON/映射/hash 核验已做；测试、构建、GUI、SDK运行、认证、网络与真实资料均未执行。
