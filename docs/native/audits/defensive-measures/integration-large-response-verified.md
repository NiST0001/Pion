# Large response 最终验证

## 修正范围

本次仅修改 `tests/unit/host/native/native-large-response.test.ts`，生产源码保持本次接手时状态。

- fixture 的最终 `response-chunk` `_write` callback 由自身持有；`finally` 先标记清理并释放已持有 callback，再销毁管道。若底层 callback 在清理开始后才返回，沿原 callback 直接收口，避免测试断言失败被 fixture 自身永久等待遮蔽。
- 通过 `heldFinal` 等待真实底层 `_write` 回执已进入 hold 后，再检查 baseline 与 release 函数。正文可读和 Writable 回执分别观察。
- 释放后等待原 `HistoryPublication.publishedLast()` 实际执行，调用原方法后才通知断言；移除 `setImmediate` 猜测阶段。未伪造生产完成。
- 保留原 30 秒 case timeout、完整 9,100,000-byte Unicode/转义正文、实际 Context → Index → Full、逐帧 1 MiB 检查、真实 entry/index ID、3 次请求与正常 shutdown。未恢复正文截断。

## 实际结果

环境：Node `v26.15.0`，Vitest `4.1.12`。全部使用内存 snapshot／Reader／PassThrough，无真实 SDK 源、网络、用户资料、GUI 或模型请求。

最终保留源码的全文件命令：

```sh
timeout 90s node node_modules/vitest/vitest.mjs run tests/unit/host/native/native-large-response.test.ts --maxWorkers=1 --reporter=verbose
```

- `/tmp/pion-defense-complete/large-verified.log`：exit 0；**2 passed / 2**，无 skip。Context → Index → Full case 1023 ms；Unicode chunk case 173 ms；全程 48.53 s，其中 import 45.48 s。
- 首次修正 fixture 的全文件运行 `/tmp/pion-defense-complete/large-fixture-fixed.log`：exit 0；2 passed；全程 49.64 s，import 46.79 s。
- 临时仅移除 `await heldFinal` 的定位运行 `/tmp/pion-defense-complete/large-rootcause.log`：同样 exit 0、2 passed；全程 84.59 s，import 82.53 s、实际 tests 1.18 s。随后恢复 `await heldFinal`，文件与上述最终通过快照一致。此定位未复现原断言错误，故原先仅有 RUN 的超时无法据此归因到生产 history/chunk 死锁；导入耗时已直接观察到。fixture 原有清理遗漏为确定的挂起风险，本次已修复。
- `git diff --check -- tests/unit/host/native/native-large-response.test.ts` 通过。
- 旧 owned probe PID 611828 查询结果为空；未重启或终止同批其他进程。

当前 `agent-pipe.ts` 将 `responseChunks` 与 `eventChunks` 分别从协商字段读取；本 case 仅协商 `responseChunks:true` 即完整通过。最终块 callback 被 hold 时 `reusable()` 为 false，原 callback 和原 publication 实际收口后变 true。本次未发现需要修改允许范围内生产文件的实际 bug。

范围限上述内存集成与静态检查，未扩展到全仓检查、构建、Rust 或真实业务窗口。原其他审计收据保持各自快照。
