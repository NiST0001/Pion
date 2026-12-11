# A12 / A13 / A22 / A28 / A34 存储与 helper 接续清理

本页记录授权范围内的源码变化；共享清理台账及其他源文件保持原样。

| 项目 | 已改 | 真实残余／保留范围 |
| --- | --- | --- |
| A12 Verification | 首读失败释放 `loading`，后续明确 `load()` 重读修复后的源；校验成功或真实 ENOENT 后清读取错误。坏源期间保存仍拒绝，原文件保留。 | 实际读取共享原 Promise；恢复保存失败保已采用内存。验证命令、执行租约及写入层显式 closeUnknown 保持原路径。 |
| A13 UsageLedgerStore | 删除实例 `uncertainty` 与已返回 close 错误的永久留存表。返回错误结束当次，后续明确事务可再执行。rename 成功后先记录结果，后续目录耐久／锁清理失败保返回成功及已发布 revision，以 `console.warn` 报告。所属锁清理失败仅登记 `retryRelease`，下次明确事务先重试清理；清理回调只释放所属锁，零事务重放。 | 真正 open/read/write/sync/close 未 settle 时继续 await 原 Promise；坏账本、既有锁、所属锁身份及目录检查仍保留。缺少所属锁快照时保持现场。`UsageLedgerError.closeUnknown` 仍可作为当次错误事实传播，Store 已移除全实例锁存。warning 当前沿宿主日志输出，未增跨层 UI 协议。 |
| A22 references | 删除全服务 `unknownClose`。runner 已 reject 或返回缺 receipt 仅拒本次 listing，释放 pending 后允许明确重试；shutdown 仅读实际 pending。 | 未 settle runner 继续占原 pending，retire 拒迟到采用；缺 receipt 仍使本次失败。路径／Git／输出检查维持现状。 |
| A28 MCP barrier | 删除 `failed` 永久失败位。shutdown 原错误直接交当次调用方；替代 runtime 等所有原 shutdown Promise settle 后可启动。使用 `allSettled`，其中一个 reject 后其余真实 pending 仍等待。 | 同一活 factory 的 start/shutdown 仍共享原 Promise；已关闭旧 factory 保退休。enabled、deny、plan、ceiling、工具执行过滤全部未改。 |
| A34 policy-pipe 生图交付 | 删除生图请求 ID 特殊永久等待及 `Promise<never>`。断线／写失败 reject 当次交付等待；原宿主已准入保存继续沿其 Promise 收口，已生成／已保存事实保留。 | 传输身份、SHA、原交付 owner、执行 FD 通道、execution lease、deny 全保留。无自动重生成、重放、改型号、改路径或付费 fallback。 |

## 验证

仅执行隔离 unit tests（临时目录或 mock）；未执行全仓、构建、GUI、SDK 运行、认证、网络或真实用户资料操作。

- 首批：`verification.test.ts`、`usage-ledger-migration-close.test.ts`、`native-references.test.ts`、`capability-policy.test.ts`、`native-generated-image-policy-transfer.test.ts`：5 文件、82 项通过。
- 第二批：`usage-ledger-migration-close.test.ts`、`usage-ledger-unlimited.test.ts`、`host-policy-pipe.test.ts`：3 文件、48 项通过。包括原 close pending、已发布 revision、显式清理／耐久重试。
- 补核：`usage-ledger.test.ts`、`capability-policy.test.ts`、`native-extensions.test.ts`、`verification-shutdown.test.ts`：113 项通过、1 项失败。新增 MCP 多 shutdown（一个 reject、一个 pending）回归通过。
- 指定源码与单测 `git diff --check` 通过；未运行类型检查。
- 唯一失败：`tests/unit/usage/usage-ledger.test.ts:94` 的 `readSessionUsageSnapshot` 次数期望为 1，实际 2；单独运行同例仍复现。该测试及对应缓存实现本次未改，保留失败事实供集成核对，未通过改期望掩盖。

本轮测试覆盖普通失败收口与真实 pending 分离；历史实窗、平台、费用及资源完成收据继续守原快照。
