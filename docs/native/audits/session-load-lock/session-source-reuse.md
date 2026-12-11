# SDK 显示源：捕获与成功打开复用

## 范围

仅改 `src/main/agent/agent-bridge/session-source.ts` 及其直接测试。`agent-bridge.ts`、reader、侧栏列表、shutdown 均未编辑。既有工作树改动保持。

阅读实际 SDK 公共 `SessionManager` API、其 `getEntries/getBranch/buildContextEntries/inMemory/open` 实现，以及功能约束的普通历史／显示源契约。验证全用合成数据与临时目录；未启 SDK Agent、真实 profile、认证、网络、GUI、安装或提交。

## 实现

- 捕获先调用实际 manager 的 `getEntries()` 一次。局部 `Object.create(manager)` 只读 receiver 仅覆盖 `getEntries` 返回该次成员；SDK 原 `buildContextEntries()` 继续读取同一实际 manager 的叶子／索引并执行原 compaction 逻辑。原 manager、方法、条目均保持。局部 receiver 随同步捕获退出，无 Proxy、算法副本或版本／内容预验。
- Context 取得自己的 SDK 成员数组后，将 header 前插到已捕获的成员数组并浅冻结，省去 `[header, ...members]` 的另一份整树数组。完整 branch 仍来自原 SDK `getBranch()`。
- SDK 当前公共 API 无同时返回 branch 与 context 的方法。两次必要 ancestry 指针遍历保留；未重写 compaction/context-edit，也未为此增加缓存框架。
- cached/current 统一经 `rememberOpenedSource` 登记成功 `SessionManager.open` 后的普通 stat hint。cached-open 后 current 保同一个 manager；v1/v2 迁移后的下次 current 沿成功打开后的 hint 命中，省去重复解析。
- cold current 从一次微任务让行后执行 SDK open，只做成功打开后的一次普通 `statSync`；warm current 通过原合并异步 stat 比较。外部更新的 warm miss 为 freshness stat + SDK open + 成功结果 stat。无 FD/header/内容二次证明。
- 这是普通缓存 hint；SDK 同步 open 返回的实际 manager 为结果来源。旧“外部进程恰在 SDK parse 中途写入后必须再次 parse”的额外证明测试已改为成功 open 后外部 append 刷新。真实更新后 stamp 变化及 manager 替换继续触发来源刷新。
- 删除／owner guard、并发 waiter 原归属保留；普通失败当次退出。没有新增长期锁。

## 计数与小基准

实际 SDK `SessionManager.inMemory`，纯合成线性分支；直接 Node 脚本先采旧捕获与只读 scope 捕获，每项预热 3 次、20 次均值：

| 成员数 | 单独 getEntries | 单独 getBranch | 单独 SDK Context | 旧捕获 | 共用捕获 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 12,000 | 0.117 ms | 0.188 ms | 0.280 ms | 0.609 ms | 0.485 ms |
| 36,000 | 0.391 ms | 0.878 ms | 1.382 ms | 2.351 ms | 2.205 ms |
| 100,000 | 0.884 ms | 4.340 ms | 4.395 ms | 10.783 ms | 10.171 ms |

新 snapshot 的实际 `getEntries` 调用从 2 次降到 1 次，额外 header 整数组复制退出；`getBranch` 与 SDK Context 仍各 1 次。改动收益以减少成员数组分配为主，两个 ancestry 遍历的毫秒成本沿 SDK 保留。

现有 Bridge 合成文件基准（约 14.6 / 43.7 MB，SDK open 含真实 JSON parse）：

| 成员数 | SDK open | Bridge cold | Bridge warm | A→B→A 再捕获 | cached→current 总耗时 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 12,000 | 18.49 ms | 30.12 ms | 0.15 ms | 0.87 ms | 20.60 ms |
| 36,000 | 60.70 ms | 66.42 ms | 0.33 ms | 2.90 ms | 62.06 ms |

A→B→A 仍是 manager 复用、单槽成员快照重建，实测成本远小于 JSON parse；本轮保原单槽，未添加多层全树 cache。cached→current 的 SDK open 计数从 2 次降到 1 次。v1/v2/v3 均验证 cached/current 同一个实际 manager；迁移文件真实版本更新后继续命中，后续合成 append 会生成新 manager。

计时仅对应本机合成 CPU／临时文件；无真实窗口或用户会话性能结论。

## 回归与实际执行

- 新 Fake 与真实 SDK inMemory／临时文件测试，先临时恢复旧捕获及 unsigned cached 登记：7 项均按预期失败（成员读取 2 次、cached/current manager 实例重复）。随后恢复修复实现。
- 最终执行：`node ./node_modules/.bin/vitest run tests/unit/agent/session-source-reuse.test.ts tests/unit/agent/agent-bridge-history.test.ts tests/unit/agent/session-load-snapshot-performance.test.ts --reporter=dot`。
- 结果：3 文件、26 项通过。涵盖一个 membership 读取、真实 SDK compaction、叶子切换、冻结旧成员、v1/v2 迁移、cached/current 复用、外部 append、删除／迟到、合成大树计数与基准。
- 较早的整桶 SDK import 探测／测试曾触及命令时间上限，未作通过收据；最终上述限定命令完整收口。实际 SDK 导入在本机较慢，最终测试导入耗时与测试正文耗时分别保留，未将导入耗时记为会话解析成本。
- 完整类型检查、构建、真实用户资料和 GUI 未运行。

## 父任务／reader 协同

`SessionHistorySnapshot` 外形及 Context/Index/Full 同次冻结成员契约保持，reader 无需接口修改。`PendingSessionSourceStat.read` 扩为 `Promise<BigIntStats | undefined>`：undefined 仅表示 cold 省去 open 前 stat；仍由原 waiter 消费与清理。父任务若单独描述统计应按 cold 一次成功 open 后 stat、warm 一次 freshness stat 记账。长期文档及 AGENTS 同步由父任务统一处理，避免覆盖并行改动。
