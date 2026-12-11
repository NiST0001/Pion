# Stop 集成测试期待对齐

## 范围

仅读取 `/tmp/pion-defense-cleanup/node-integrated.log` 并修正以下三文件中六项失败对应的旧期待／fixture；生产源码与其他测试保持原样，`native-queue.test.ts` 原有修改保留。

- `tests/unit/host/core/host-agent-history.test.ts`：Stop 直接调用真实 target 的 mock abort，State fixture 即使失败也无预读；mock abort 明确拒绝返回 `not-sent` 后可明确重试。冻结 history／index、完整正文续块及 publication 回执继续核验。
- `tests/unit/host/core/host-agent-service-p4.test.ts`：已保存 target 的 Stop 无 dispatch lease 时省略 backend ID；prepared 首发真实 lease 仍精确携带 ID，并核实际 target。未 settle 的模型操作以同域同 lane 重入核 pending，读取与写入各守现有 lane；原目标成功回执、SDK client、thinking clamp、迟到读取、换目标／client／view 与权限断言保持。
- `tests/unit/host/native/native-queue.test.ts`：无 lease 的 Stop 仅携 target，并核零 State 预读；已拒绝且结算的 Stop 返回 `not-sent`，后续明确队列派发继续可用。原真实 pending、Stop／ABA 退休与未发送断言保持。

## 验证

执行：

```sh
./node_modules/.bin/vitest run tests/unit/host/core/host-agent-history.test.ts tests/unit/host/core/host-agent-service-p4.test.ts tests/unit/host/native/native-queue.test.ts --reporter=dot
```

三文件 67 项通过，日志：`/tmp/pion-defense-cleanup/stop-integration-tests.log`。定向 `git diff --check` 通过。无跳过、无 timeout 调整；仅隔离临时目录与 mock ports，未调用真实 SDK／Auth／network／GUI／用户 profile。实机与全仓验证未执行。

复核 `AGENTS.md`：本次仅测试契约对齐，无职责或路径变更。
