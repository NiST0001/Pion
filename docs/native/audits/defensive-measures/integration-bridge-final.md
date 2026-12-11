# Bridge 最终集成

## 已完成

- 独占修改 `src/main/agent/agent-bridge.ts`，精确保留此前子批成果；按本轮明确要求同步其直接 helper `agent-bridge/session-commands.ts` 的复制／导出调用。
- 删除只写 `sessionMigrationInFlight`、`sessionCommandExportInFlight`、`holdsGate` 及失去消费方的 `sessionOperationsInFlight` 计数。`revertMessage` 的真实 native hook 没有 warning callback；保留原 `console.warn`，删除虚构 callback 调用。
- `stopHistoryWriter` 五秒只结束当次 UI 等待，普通 Error，无 quarantine 和 closeUnknown 升级；`backend.historyStop.promise` 保留原实际 writer／RPC 屏障。SDK stop 返回错误且捕获 child 已退出、全部 stdio 已闭时沿原 `releaseStoppedBackend` 释放；真实未闭仅标记原 backend。删除停机派生 cwd／路径 reservation、启动 cwd 隔离及其后继本地锁。迁移停止失败直接保留原错误，省去“已闭却宣称未确认”的替代提示。
- `/copy`、`/session`、`/changelog` 删除自设同类 busy 拒门；每次真实 Promise 独立入集合，`shutdownServices` 等待该集合。旧 clipboard ACK 在途时可发起下一次明确 copy；真实消息来源、client、SDK、窗口及选择归属继续核验。
- `session-commands.ts` 删除 Infinity 额度常量依赖、旧 UnknownError import/catch 和 onUnknown 空 callback；删除复制 64 KiB、会话名称 4096 字符门。普通导出保真实 backend export Promise、scratch 和 no-replace，已返回错误释放当次槽。
- 删除恢复候选默认 50、后端队列恢复 50、运行工具 80 条裁剪；completion notice 同步使用完整工具计数。`getRunTelemetry` 已直接传原 query，保持无额外默认裁剪；显式 caller limit 仍按请求采用。
- 删除 question options 20、title／message／placeholder／prefill、customAnswer／value 小门；删除命令 description／source、撤销 preview、cwd／entry／session ID 与 rename 的人工字符额度。保实际选项匹配、SDK／run／费用去重、权限及有效字符串／数学基础。

## 调用余链核对

已对 Bridge 与直接 helper 检索：上述只写字段、holdsGate、虚构 warning、Infinity 兼容依赖、UnknownError catch、旧 quarantineBackendStop、停机 cwd 集合、50／20／80 裁剪及 256000 字符门均无匹配。

`final-bridge.md` 的共享 process-exit／slash-command-files 接续已读取 `integration-process-export.md`：本轮仅收口 Bridge 侧 UI timer、复制／导出 caller 与停机派生锁。共享 helper 已有独立实现报告；其两个历史兼容导出当前已无生产 caller，本轮未越权编辑共享 helper。

## 实际验证

- `./node_modules/.bin/vitest run tests/unit/agent/final-bridge-cleanup.test.ts tests/unit/agent/slash-command-bridge.test.ts`：两个 mock unit 文件、90 项通过。日志 `/tmp/integration-bridge-final-tests.log`。
- 新增回归覆盖五秒仅结束 UI 等待、原 writer Promise 保持、读 Promise 随 shutdown 等待、旧 clipboard ACK 在途时后继明确 copy、完整大文本复制、81 工具计数及恢复 query 无默认条数门。
- 指派源码与单测 `git diff --check` 通过。初次运行遇到旧全局 busy 字段断言；已更新到真实 backend Promise 断言并重跑通过。
- 未运行类型检查、构建、真实 SDK／Auth／GUI／网络／profile。原三项类型错误对应的只写字段及未声明 callback 已从源码删除；完整编译收据由父级统一取得。
- 未改共享台账、AGENTS、任务或其他代理文档；未再委派。
