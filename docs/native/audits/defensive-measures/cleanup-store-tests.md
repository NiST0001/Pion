# 存储与会话来源测试收敛

## 范围

承接上轮取消时已修改的测试，仅编辑：

- `tests/unit/agent/run-store.test.ts`
- `tests/unit/agent/run-store-shutdown.test.ts`
- `tests/unit/host/native/native-p4-session-source.test.ts`
- 本记录。

生产源码、其他测试、其他文档及已有并行改动保持原样。

## 本轮调整

### RunStore

- 保留普通 write／rename 已返回失败后的明确重试回归；失败后仍可修改，并由下一次显式 flush 发布最新快照。
- 坏初读后 flush 按当前接口空操作，断言原 bytes 完整保留；create 仍要求成功读取。修复源后明确 load 成功，后续修改可落盘。
- 保留实际 read、FD close、定时 write、在途 write 与最终快照的关闭等待回归；关闭同步退休写入资格。
- 普通已结束读取失败后的 shutdown 按当前接口成功收口；最终写入仍失败时保原失败结果。去除错误 fixture 中的 unknown 命名，避免暗示旧永久写锁。

### Native session-source

- partial delete／fork 保 accepted、completed=false 和原私有 payload；后续明确意图仍可捕获，原调用仅写一次，shutdown 无自动重发。
- fork 的 partial effect 保私有原始图片及正文，尚未完成时保持 takeEffect 资格约束；shutdown 后仍持原 effect 对象。
- unknown rename 保留事实，随后明确新 lease 可实际执行成功；仅两次明确 invoke 对应两次写，原 unknown 事实保留。
- 完成的 copy／fork 仍覆盖一次性采用、原图片／文字转移、Root ACK、迟到和选择归属。

### 退休 direct revert fixture

当前 `session-source.ts::capture` 明确拒绝 direct `revert`。已删除该退休入口的成功采用参数项、等待 stop 与错目标 partial 两个测试，清理 harness 中 direct revert 分支；保留带完整 entry／leaf 参数的明确拒绝回归。生产接口保持原样。

专属 rewind 覆盖已静态核对：

- `src/host/native/business/session-rewind.ts`：`revert.prepare`／`revert.commit` 通过 `captureNativeRewindIntent`、`prepareRevert`、`commitRevert` 和 draft journal 执行，消费一次 ticket。
- `tests/unit/host/native/native-p4-sessions.test.ts` 的 `rewinds the selected entry with its exact leaf through authorized prepare and one confirmed commit`：覆盖现役 prepare／commit、exact entry／leaf、draft revision、一次调用、拒绝重复 ticket 及 direct API 拒绝。
- `tests/unit/agent/agent-bridge-message-revert.test.ts` 的 `native revert waits SDK stop plus actual exit and all stdio close before writer and retains private payload without restart`：使用 `captureNativeRewindIntent`，覆盖 stop／exit／stdio 真收口及原 payload。
- `tests/unit/host/native/native-draft-store.test.ts`：已有 rewind 丢失回执后的持久恢复及已确认 accepted 回执覆盖。

上述额外文件仅静态核对，本轮未运行、未编辑；无本轮运行通过声明。

## 实际验证

命令：

```sh
node_modules/.bin/vitest run tests/unit/agent/run-store.test.ts tests/unit/agent/run-store-shutdown.test.ts tests/unit/host/native/native-p4-session-source.test.ts
```

首次执行：43 通过、6 失败，失败来自旧 flush 拒绝预期、旧全 source 永久门与退休 direct revert fixture。调整后最终执行：3 个文件、46 项全部通过。

三个测试文件的 `git diff --check` 通过。未运行全仓检查、类型检查、构建、真实 SDK、GUI、联网、认证或真实 profile 操作。

## 剩余

本轮限定测试已完成，未发现需修改生产的实际问题。专属 rewind 的实际执行验收保留原范围，本轮仅确认既有覆盖位置与现役接口吻合。
