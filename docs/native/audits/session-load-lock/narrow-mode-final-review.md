# Node 窄模式事实最终静态审查

初审范围：当前工作树 Node diff、`owned-plan-loader.test.ts` 与相关 fixture；交叉阅读本机 SDK loader／runner／reload 调用链。下列缺陷记录保留初审调用链；本次修复与定向验证见末节。

## 初审具体缺陷（本次已修复）

### 1. 工具应用失败后，同值命令会发布未经成功应用的 mode

- 位置：`src/main/agent/plan-mode.ts`，`setMode()` 的同值分支及 `restore()`。
- 调用链：`/plan start` 先将 `enabled` 置为 true → `enableTools()` 中 `pi.setActiveTools()` 抛错 → 首次调用未发布；用户再次 `/plan start` → 命中 `enabled === nextEnabled` → 直接 publish plan，省去了上次失败的工具应用。退出方向同样成立；restore 也先写 enabled 后应用工具。
- 影响：新增事实可能声明 plan/build，而对应工具应用尚无成功回执。当前新增测试覆盖“抛错当次不发布”，随后只恢复 stub 并 shutdown，漏掉“失败后同值明确重试”路径。
- 收敛点：同值发布需沿已成功应用事实，或在此次明确重试中完成原工具应用；无需新 quota、deadline 或全局锁。

### 2. 同 runtime 的 reload/shutdown 未清除旧 pipe fact

- 位置：`src/main/agent/plan-mode.ts` 的 `session_shutdown`；`src/main/agent/runtime-host.ts` 的 mode callback／clear。
- 调用链：已发布 fact → SDK `AgentSession.reload()` 发 `session_shutdown` → 旧 factory 仅令自身 `publish = undefined` → SDK invalidate 旧 runner，再读取 settings／resource loader → 若这些步骤或新 restore/tool application 失败，则新事实缺席。
- `publishNativeMode(null)` 只在 `createRuntime()` 执行；同一 `AgentSession.reload()` 仅重载 resource loader，不经过该 factory。owner 内旧 fact 因此继续存在；client/cwd/session ID/path 均未改变，`readNativeModeFact()` 仍采用旧事实。
- 影响：reload 已退休旧 factory 后，mode.get 仍可显示其事实。现有 loader 测试验证旧 callback 停发及成功重载，未验证重载失败后的事实清除。
- 收敛点：沿原 factory 生命周期清除其当前事实，保留现有 runtime epoch 归属；无需扩大 ExtensionAPI 或事件发布权限。

## 已核对的实现边界

- `backendArgs()` 首个 `--extension` 为本机生成 Plan 路径；Bridge 将该值传入 `PION_OWNED_PLAN_MODE_EXTENSION`。runtime 仅在私有 policy channel 可用且该路径实际列入本次 CLI extensions 时替换；继承环境但本次未列出的 worker 不注入 Plan。
- Plan 替换未新增 basename、hash 或生成文件内容回读；`capabilityCommandFrom()` 的既有文件名映射用于命令执行来源兼容。task extension 的 basename／内容回读为既有代码，本轮 Plan 路径未复制它。
- 正常 start/tree/显式切换在 restore、工具应用和持久化之后发布；SDK runtime 重建先退休旧 epoch 并 clear，callback 再核真实 `parent.sessionManager`。同 Client 的树切换通过 `session_tree` 更新 revision。
- `publishNativeMode()` 的普通拒绝及非 null ACK 均只 reject 当次调用，无 `io.fail()`；未向任意 ExtensionAPI 或 events 暴露 publisher。runtime replacement 的 clear ACK 仍为 await，失败会结束该次创建；这与全局 pipe fail 分开。
- Bridge 的 `readNativeModeFact()` 仅沿真实 client 对应 pipe、cwd、backend path、State session ID/path 取事实，已退出旧 `getEntries()`／capability command 预读。模型／会话重建后的事实读取也复用该路径。
- `captureNativeModeControl()` 外层仍保原 capability 对象／epoch、真实 applyPromise 等资格门；它们未新增异步目录读取。`setPlan` 的实际 idle、信任、来源和工具应用路径保持。能力替换本身原有的 `readCapabilityCommands()` 验证仍存在，事实 helper 未再等待它。
- 计划只读 builtin／SDK question 来源、原 active subset 恢复、执行时 tool_call gate、loadout ceiling／defaultTools、deny、codemode 逐次费用授权及第四权限 pipe 的执行路径保持；本轮新增字段仅作显示事实。
- Node diff 未新增 quota／deadline／hash 拒门。`agent-runtime.ts` 新 stdout reader 改动为 LF 分帧与完成记录解码，既有 Node hash、host patch 和模型 timeout 路径未由此次 mode 改动引入。

## 新测试与 fixture 真实性

- `owned-plan-loader.test.ts` 确实使用实际 SDK `DefaultResourceLoader`、`ExtensionRunner`、`SessionManager.inMemory()`；命令 sourceInfo 和 inline 路径来自真实 loader，分支切换来自真实 manager。
- 工具应用是 host stub，模型 registry 为空 stub；未创建 AgentSession／ModelRuntime，未覆盖真实 runtime replacement、实际权限执行或完整 Bridge 启动。SDK 版本断言仅在测试中。
- development／production 两例对 Plan 模块独立 esbuild 内存打包，再将生成的独立 CLI 源交真实 loader；这能检查 `.toString()` 的独立可加载性，范围仍为单模块 bundle，未代表完整 Node 构件。
- `runtime-host.test.ts` 将实际 duplex policy pipe 与 mock SDK services/runtime、手工安装 Plan hooks 和 prototype Bridge 组合；可验证 FD3／事实匹配，未覆盖真实 SDK lifecycle 调度。普通 `getCommands()` 失败后事实仍可读的断言有效，模型／会话替换的完整实际 SDK Client 路径仍缺该新测试的直接覆盖。

初审结论：窄来源与读取去 capability 依赖方向成立；发现上述两条生命周期／失败接续缺陷。

## 本次修复与验证

修改范围仅 `src/main/agent/plan-mode.ts`、`src/main/agent/runtime-host.ts` 的 callback 清 cache 适配、三份对应定向测试及本报告；保留工作树原有修改，未编辑父文档、Bridge／pipe 或 Rust。

- `setMode()` 在工具应用成功后提交 `enabled`，再沿原稀疏 `persist()` 保存、发布。相同 Plan 明确点击复用 `enableTools()`，只在尚未捕获时捕获原工具；相同 Build 仅在 `toolsBeforePlanMode` 尚待恢复时应用恢复。SDK 原显式子集和空集保持。
- `restoreTools()` 成功应用后才清原集合，失败保原集合供明确重选。已返回的 apply／persist 失败清旧 fact，清理失败保原错误；无自动重发、verified latch 或分支证明框架。
- `session_start`／`session_tree` 先实际 restore，再发布成功观察；restore 失败出口清旧 fact。发布 ACK 失败无前置清理，也未阻断实际工具恢复。移除两个 lifecycle handler 中 restore 已完成后的重复 Plan 工具应用。
- shutdown 沿原 manager 发布 null，并在 finally 退休旧 callback；同 runtime reload 的新工厂恢复失败时保持 unknown。runtime callback 仅窄加 null 分支，继续复用已有 manager identity 与 epoch。

先新增失败回归后执行 `npx --no-install vitest run tests/unit/agent/plan-mode.test.ts`：6 项失败，覆盖旧 fact 未清、restore／shutdown 退休和 persist 重选缺口。修复后执行：

```sh
npx --no-install vitest run tests/unit/agent/plan-mode.test.ts tests/unit/agent/owned-plan-loader.test.ts tests/unit/agent/runtime-host.test.ts
```

结果：3 文件、61 项通过。覆盖 enter／exit 工具应用抛错后明确重选、显式空集及子集、同值 persist 重试、工具错误与清理错误优先级、publisher 失败后实际工具恢复、真实 SDK loader／runner 的 reload 恢复失败和 callback 退休、同 runtime pipe cache 清除及 Bridge 原读取保持 unknown。另执行所改已跟踪源码／测试的 `git diff --check`，通过。

验证仍限隔离 loader／runner、纯工具 stub 与既有 mock runtime／duplex pipe fixture；未运行完整类型检查、完整 Node 构件、真实 Agent／profile／GUI／Auth／network／安装或提交。
