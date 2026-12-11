# S11 第二轮只读彻查

- 完整覆盖 **12 个生产文件、210 个候选**，输入 SHA256 全匹配；partial 0，未读生产范围 0。
- **84 个机制、71 个 family、167 个明确实现位置**。位置按主入口与明确附加位置计，同一行可归不同机制；此数未冒称全部分支数。
- 未核 **5 项跨组/上游证据问题**；另有 **3 个机制来源待定**。逐项见 JSON。
- 只读对照 `main@2c4e063db548c7868587cecee28667823642adcc` 的完整文件差异。主干同文、原生新增接缝、混合及来源待定分别记录，upstream 排除 0；无 Git 作者或 LLM 作者推断。

## 关键扩大与释放区别

1. `src/main/verification.ts:670–679`：定制 runner reject，或错误结果缺关闭确认且缺未执行例外，会写 `unconfirmedCommandRuns`。该 Map 无 delete/clear，影响同 cwd 后续验证、工作树删除和退出汇总。真实尚未 close 的命令保持 Promise pending，只占真实 execution，单独计资源门。
2. `src/main/command-runner.ts:52–75,197–223,237–305`：`spawnNotExecuted` 具有严格负回执条件。普通非零退出且 close、已 close 的超时/错误都可结束；taskkill 已结束失败与 helper closeUnknown 分开，后者才锁本次 terminationUnknown。stdin close/write/end 和原进程/helper 的真实 join 另列。
3. `src/main/process-exit.ts:52–101`：capture、SDK stop 或 child error 的拒绝被 WeakMap 留存，后继 start 拒绝；已 reject 的 barrier 缺重观察恢复。`145–164` 五秒 UI 等待只退 waiter，底层 barrier 仍可后来成功，两者分列。
4. `src/main/git/commit-tree.ts:163`：任意 shallow 文件 close 拒绝统一包装 `GitMetadataCloseUnknown` 并保原 handle；普通已拒绝 close 也升级，外层隔离及恢复范围待跨组核。
5. `src/main/git/branch-delete.ts:155–158`：删除闭包在写前消费单次尝试，普通预检失败也失去本闭包重试资格；重新 prepare 可建立新事务。
6. `src/main/verification.ts:237–267`：坏源读取锁住实例，修好源后未见显式重读。`816–834` 普通保存失败仅结束当次，队列可继续；closeUnknown 保存失败才锁存。`src/main/git-service.ts:83–100` 普通请求失败会移除 pending，关闭聚合错误的外层处理另列未核。

## 候选外完整检查

补录临时 index/ignored 过滤、发现失败回落、numstat/porcelain 残缺记录忽略、diff 可选性、未跟踪 4MiB 预览、sink epoch、逐写 hook、全祖先 inode 冻结、ignored-clean/合并前检、no-fetch/引用投影、验证发现顺序、30 条列表/60 条留存、自动修复来源与次数、输出尾部、真实取消和保存 join。正常产品规则、协议、身份及资源条件与额外政策分开分类。

## 来源及未核

只读安装 SDK 的 public 导出链及 RpcClient start/stop：`package.json:3` 为 1.4.0，安装件带 `pionHostVersion=1`；`dist/modes/rpc/rpc-client.js:43–49,97–115` 显示三/四 pipe，以及 stop 一秒后请求 SIGKILL 即 resolve、随后清 process。该证据支持补真实屏障的用途；Pion 形状门及失败锁存继续按应用实现记录。原始未补丁包及其他 SDK 命令方法未读。

未核五项：原生 hook/scoped runner 消费方、metadata unknown 消费方、Git 官方边界约束来源、原始未补丁 SDK、GitService 普通关闭失败外层处理。三项机制来源待定为新增并行 settleAll、冲突工作文件 FD 读取核验、只容忍 ENOENT 的传播收紧。

仅写本目录 `S11-review.json`、`S11-review.md`。完成源码阅读、只读 Git 对照、hash 和报告结构/候选覆盖静态核对；生产、旧记录和其他组文件未改。无测试、构建、GUI、实际 Git 变更、SDK 运行、网络、真实资料读取、任务工具或再委派。
