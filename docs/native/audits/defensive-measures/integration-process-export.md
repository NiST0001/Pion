# 第二批：进程屏障与导出共享 helper

## 指派文件完成

- `src/main/process-exit.ts`：SDK stop throw/reject 和 child error 只记录事实；原 child 的 exit/close 监听持续到实际 exit、全部 stdio.closed 和原 stop Promise settle。之后原 barrier 以实际普通错误收口，零第二次 stop、零人为 never、零资源完成倒计时。普通已闭错误允许 `prepareProcessStart`；真实未退出仍归原 Promise。5 秒仅结束本次等待，错误未标 closeUnknown。
- `src/main/agent/slash-command-files.ts`：删除 32 MiB、100000 entries、1 MiB line、changelog 字节、entry ID 和路径字符额度；删除多轮 nofollow/stamp/snapshot/realpath 证明。保正常内存 SDK 分支序列化、同目录独立 scratch、实际 FD sync/close、真实 producer Promise、hard-link no-replace。发布后 unlink/rmdir 失败仍返回已发布路径，并输出 warning 和恢复目录；未发布普通失败只结束本次，下一次采用新 scratch。
- `SESSION_COMMAND_TEXT_MAX_BYTES = Infinity` 保现有调用点的导出符号兼容，实际文字字节拒门已退出；`SessionCommandFileStateUnknownError` 仅留旧 caller import 兼容，helper 普通失败沿 Error 返回。
- `tests/unit/sessions/stop-for-history.test.ts` 更新原 child 模拟回归；`tests/unit/agent/slash-command-files.test.ts` 改用 mock SDK、临时 scratch、故障注入，覆盖超旧额度、no-replace 竞争、清理 warning、close 普通失败及显式重试。

指派的两个 helper 已查余链为零。共享文档、AGENTS、任务及其他代理文件未修改。

## 跨所有权集成点：父级仍需接续

当前读取到 `src/main/agent/agent-bridge.ts::stopHistoryWriter` 的 5 秒 UI timer 仍调用 `quarantineBackendStop(backend)`，并创建 `{ closeUnknown: true }` 错误；barrier rejection 分支也再次 quarantine。该文件归父级，未越权修改。请将 UI timeout 收敛为本次普通提示，真实 owner 继续沿 `backend.historyStop.promise`；普通已闭错误沿已有 `releaseStoppedBackend` 收口。`src/main/agent/stop-for-history.ts` 末行“Rejections carry closeUnknown”注释也需同步。共享 helper 本轮没有额外 timeout 升级。

已发布后的 warning 当前沿 helper 可选 warning callback，默认 `console.warn`；三参数既有 caller 保持路径字符串返回契约。

## 实际验证

- `./node_modules/.bin/vitest run tests/unit/sessions/stop-for-history.test.ts tests/unit/agent/slash-command-files.test.ts`：两个隔离文件、118 项通过；日志 `/tmp/integration-process-export-tests.log`。
- scoped `git diff --check` 通过；已复核相关 AGENTS 与功能约束章节，按独占要求由父级同步共享说明。
- 无真实 SDK export、真实 child、用户资料、GUI、Auth、网络、安装、构建或全仓类型检查。真实 FS 操作限各 unit 新建临时目录和 scratch，稀疏 >32 MiB 夹具不读正文，测试后清除。
