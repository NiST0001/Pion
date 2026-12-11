# 协议与权限回归清理

## 范围

延续上轮已改测试，只编辑：

- `tests/unit/host/core/host-agent-pipe.test.ts`
- `tests/unit/host/core/host-agent-event-pressure.test.ts`
- `tests/unit/host/core/host-agent-service.test.ts`
- `tests/unit/host/core/policy-client-entry.test.ts`
- `tests/unit/host/native/native-clipboard.test.ts`

生产代码及其他作者文件保持原样。开始前已检查 git 状态和以上文件已有 diff；保留上轮 replay、output budget、read-only gate 与发送回执修改。

## 本轮补齐

- 合法请求 ID 的参数错误按一次 `operation-failed` 结算，随后 `control.status` 正常工作；参数错误未派发到 service，连接未 retire。
- 更新旧 unknown-key 拒绝期望，分别保留已知非法值、未知方法、重复字段及帧错误检查；已知参数原值保持。
- cached Git／Verification／generated-image 各自 hint 位为 16／32／64，与已有四域合为 127；真实输出队列验证在途 hint 1 加单一 successor 126、严格连续 sequence 及 clipboard 顺序。
- clipboard 两种新回归：`AgentEventNotDispatchedError` 仅结算原请求为 not-dispatched，随后明确新请求正常；generic publisher 异常保原 pending，错误 ACK 和竞争请求仍拒绝，精确原 ACK 才结算，之后继续接受新工作。已有 owner closure／retirement／receipt 身份测试保留。
- policy-client 移除已退出的 `outputs.get` 与产物 exports 预检源码正则，保实际 entry 配置、strict entry signature 及运行时 `recordPermissionIntent`／`takePermissionIntent` 导出验证。保留四类工具权限分类与一次性 intent 消费。
- 增加真实 `attachPolicyOwnerPipe`／`connectPermissionRuntimeChannel` framed channel + 临时 `ToolPermissionStore` + 实际 execute wrapper 回归：deny 下 execute 零次，改为 allow 后明确新调用执行一次。FD 3 接线仅作当前源码核对；本轮管道采用进程内 `duplexPair`，未启动继承 FD 的子进程或真实 SDK。owner admission 在独立 Store deny 之前运行，测试核执行结果而非猜测 admission 调用次数为零。

## 实际验证

命令：

```sh
./node_modules/.bin/vitest run \
  tests/unit/host/core/host-agent-pipe.test.ts \
  tests/unit/host/core/host-agent-event-pressure.test.ts \
  tests/unit/host/core/host-agent-service.test.ts \
  tests/unit/host/core/policy-client-entry.test.ts \
  tests/unit/host/native/native-clipboard.test.ts
```

最终运行：**133 passed / 2 failed，3 个文件全通过、2 个文件各 1 个失败**。clipboard 两种新增回归、全部 event-pressure、全部 policy-client-entry 均通过。仅以上五文件运行隔离 unit tests；`git diff --check` 定向检查无输出。完整日志：`/tmp/pion-protocol-tests-final.log`。

## 交父处理的生产契约差异

以下两项按用户要求的“参数 schema 容忍未知 key”保留为失败回归，生产未改：

1. `question.settings.set` 的 `{ timeoutMinutes: 10, extra: true }` 仍抛 `AgentRequestParameterError`。调用点 `src/shared/desktop-protocol/agent.ts` 的 `question.settings.set` 分支委托 `validateQuestionSettings`；`src/shared/question-settings.ts:8` 明确拒额外字段。对应失败：`host-agent-pipe.test.ts` 的 `accepts unknown parameter keys without changing known values (question.settings.set)`。
2. `verification.start` 的 `{ cwd: '/repo', options: { command: 'rm' } }` 仍抛 `AgentRequestParameterError`。`src/shared/desktop-protocol/agent.ts:113–118` 的 `optionalFields` 对未知 key 检查保留，`verificationOptions` 沿用该检查。对应失败：`host-agent-service.test.ts` 的 `accepts unknown domain parameter keys (verification.start)`。此回归只检解析容忍，未执行命令。相同 helper 也用于 Verification 顶层可选参数，父可统一核取舍。

两项均从原有旧拒绝期望迁出并按新契约验证，未删除已知字段类型／值域和权限保证，未 skip／todo 掩盖失败。请父确认该两处专用 validator 的范围并处理生产实现或明确契约例外。

未执行类型检查、Rust、全仓测试、GUI、真实 SDK／profile、认证、网络、安装或系统剪贴板操作。
