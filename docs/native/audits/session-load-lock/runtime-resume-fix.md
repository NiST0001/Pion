# SDK stdout JSONL reader 接续修复

## 源码确认与改动

本机实际安装 SDK 为 `1.4.0`，`RpcClient.pionHostVersion = 1`。核对 `dist/modes/rpc/rpc-client.js`：

- `process`、`stopReadingStdout` 是普通 own 字段，`handleLine(line)` 使用实例的 pendingRequests/eventListeners。
- `start()` 创建真实 Child，安装 exit/error/stdin 和第四条 host pipe，然后同步执行 `stopReadingStdout = attachJsonlLineReader(...)`，随后才等待 100 ms。
- SDK 当前无公开 reader 注入 hook。
- `stop()` 调用 reader detach、赋 null，再沿原 SIGTERM/exit 与原 SIGKILL 后备计时器收尾。

`src/host/agent-runtime.ts` 在实例构造后、调用 start 前，给这一个 reader port 安装实例 accessor。SDK 同步赋值时立即卸载刚装上的 SDK listener，装入 `src/host/jsonl-reader.ts`；getter 返回实际 detach，null 清空原端口。调用 `port.handleLine(line)` 保 receiver。真实 Child 对象与 SDK 命令、pending、30 秒请求计时器、事件和退出流程保持。

reader 在新 chunk 内找 LF，仅在完整记录或 EOF 时组装并解码；保 Buffer UTF-8 跨 chunk、string chunk、CRLF、空行、U+2028/U+2029、EOF 尾记录及取消卸载。未改 SDK 安装文件、原型、全局行为或依赖；未增加预检、配额或期限。

SDK 1.5 的同名 port 依据上级已核源码约定；本轮运行证据限本机实际 1.4.0。

## 先失败、再验证生产工厂

本轮先运行原受控 stdio 脚本，再接入生产工厂。Node `v26.15.0`，子进程仅运行脚本自身的合成 RPC peer，无 SDK Agent、Auth、模型、网络、真实 profile 或 GUI。

| 合成响应 | 原 SDK reader | 生产 host 工厂 |
| --- | --- | --- |
| 64 MiB，get_entries 响应 67,116,311 B | 两命令约 11.826 s 返回，完整 Child close 11.828 s | entries 122.2 ms、state 122.4 ms，close 123.2 ms |
| 244 MiB，get_entries 响应 255,880,979 B | get_entries/get_state 均在约 30.069 s 失败；stdout 完整收口约 121.995 s | entries 440.4 ms、state 440.9 ms，close 441.3 ms |

244 MiB 的 host `handleLine`/JSON.parse 合计约 85.5 ms。生产工厂保留原 30 秒 timer；没有延长期限。基线使用脚本改动前的原 SDK 路径，host 增加第四 pipe 和启动半记录回归；主响应字节完全相同。

`tests/native/sdk-resume-stdio-latency.mjs --host` 内存打包真实 `src/host/agent-runtime.ts`，仍引用实际安装 SDK。peer 在启动阶段先输出半条 UTF-8 事件，收到第一条命令才补尾；事件保持完整，验证 reader 从 start 的第一次 await 前接管。实际第四 pipe 对象保持一致，stdout 始终只有一个 reader data listener。另启动受控 hold peer，沿原 SDK stop 验证 pending 拒绝、实际 Child close、reader 退订、null reader port 与 null process；Node 自身 stdout end listener 保持。

## 已执行

- `node tests/native/sdk-resume-stdio-latency.mjs 64 244`：原路径失败对照；每个 Child 的实际 close 已等待。
- `node tests/native/sdk-resume-stdio-latency.mjs --host 64 244`：生产工厂两个尺寸及真实 stop/exit/stdio 收尾通过。
- `node node_modules/vitest/vitest.mjs run tests/unit/host/core/jsonl-reader.test.ts tests/unit/host/core/host-node-runtime.test.ts`：2 文件、8 项通过。
- 相关源码 `git diff --check` 通过。

最终 host 原始收据：`/tmp/pion-sdk-reader-host-final.jsonl`；基线：`/tmp/pion-sdk-reader-before.jsonl`。首次 host 脚本导入使用了 filesystem path 配 data URL，运行前即报模块解析错误；改为 file URL 后正常。生命周期断言首次将 Node 自有 end listener 也算作 reader，随后改为核 reader 的实际退订数量。

未执行完整类型检查、全仓测试、业务 SDK 恢复、真实 ComputerUse 会话或 GUI 验收。此证据覆盖 SDK stdio reader 的独立瓶颈，完整历史投影、滚动与跳转条由对应链路另验。
