# Build/Plan FD3 窄事实接线

## 实现范围

已接入唯一 FD3 方案；SDK reader 修复由独立任务持有。本次未编辑 `src/host/agent-runtime.ts`、`src/host/jsonl-reader.ts`、其测试、Rust 或父公共文档。

- `plan-mode.ts` 复用同一份 compiled factory 生成普通 CLI 源。仅组合入口传私有 callback，成功 restore、工具应用及明确命令变更后发布实际 Build/Plan。callback 未挂到 ExtensionAPI/events；shutdown 释放该 factory callback，reload 后旧实例退出发布。
- `runtime-host.ts` 沿 NativeTasks 的现成接缝，仅将实际第一方生成文件替换成 `<inline:pion-owned-plan-mode>`。同次 CLI 文件退出加载，只有一个 `/plan`。factory 位于 capability policy 之前。发布复用原 runtimeId、policyEpoch 与实际 parent/sessionManager；替换先清旧 pipe 缓存，旧 epoch callback 静默退休。
- `policy-runtime.ts` / `policy-pipe.ts` 增加现有 FD3 上的 `nativeMode.publish` 及 `readNativeMode`。缓存仅一份 `{runtimeId, revision, cwd, sessionPath, sessionId, mode}`；null 沿原 receipt 形状清缓存，pipe 退休清缓存。没有 leaf、nonce、hash、新通道、轮询、锁、配额或期限。
- `capability-state.ts` 保唯一命令与 SDK 实际 sourceInfo 校验，同步接受明确的 owned inline Plan 来源，普通 CLI 来源仍沿原路径。
- `agent-bridge.ts` 删除 `prepareNativeConversation` 为模式专用的 `client.getEntries()`。初次 Resume 在实际 State/session 采用后读取捕获 client 的原 pipe 缓存，并按现有 capability runtime/epoch/source 范围采用；`mode.get` 每次读取同源最新事实。缺事实返回 unknown，不读取文件，不猜 desiredModes，不回退整树。普通 append 没有 leaf 相等校验。

`slash-command-files.ts` 无需更改：普通生成入口仍调用原 `ensureNativePlanModeExtension`，生成函数与 compiled factory 共用实现。SDK 原始上下文快照 API 未参与 mode 事实来源。

执行权限、deny、计划工具白名单、SDK ceiling、原 owner 与真实 pending 继续沿原链。普通发布拒绝只结束当次，原 SDK hook/command 错误出口承接提示；未增加重发、prompt 或自动模式恢复。

## 回归与实际验证

先新增 compiled callback 回归并执行，原代码以 `createNativePlanModeFactory is not a function` 失败；随后接入生产实现。

通过：

```sh
npx --no-install vitest run tests/unit/agent/plan-mode.test.ts tests/unit/agent/runtime-host.test.ts tests/unit/host/native/native-conversation-prepare.test.ts tests/unit/settings/capability-state.test.ts --reporter=dot
npx --no-install vitest run tests/unit/host/core/host-policy-pipe.test.ts -t 'single mode fact|full native task' --reporter=dot
npx --no-install tsc --noEmit --incremental false --composite false -p tsconfig.node.json
npx --no-install tsc --noEmit --incremental false --composite false -p tsconfig.test.json
git diff --check
```

headless/mock 链真实执行 Pion runtime 组合、compiled Plan factory、实际双向内存 stream 的 FD3 frame 编解码/ACK/cache、Bridge 采用与 mode lease read；SDK factory、权限边界布局及资源服务使用隔离 mock。覆盖：恢复 Plan/Build、同 runtime tree、reload 新 factory、旧 callback 退休、同 client 新 runtime 清缓存及重发真实观察、session/source 失配、缺事实 unknown。Resume 回归执行实际 Bridge prepare/State 路径，断言模式整树 RPC 和 prompt 均为零。工具应用失败无正面 callback，唯一 inline 来源与重复/伪来源拒绝亦有定向覆盖。

扩大读取旧相关测试时另见以下失败，未顺手修改旧断言：

- `agent-bridge-policy-pipe.test.ts` 的旧 ComputerUse 拒绝断言；
- `host-policy-pipe.test.ts` 的 oversize 超时及 timeoutMinutes=301 拒绝断言；
- `native-model-control-simplification.test.ts` 的 ComputerUse revoke 次数、旧模型预读身份断言；
- `capability-bridge.test.ts` 的 legacy closeUnknown 后 newSession 调用断言。

这些扩大运行未全绿，本次专项通过范围仅限上列命令；未用隔离基线重跑来归因上述失败。无真 SDK 会话运行、用户资料/profile/Auth/network/GUI、依赖安装或提交；实际业务窗口观感与性能仍待单独验收。

## 接续：按本次注册实例替换与真实 SDK loader 窄集成

`runtime-host.ts` 现在仅在本次 `options.extensions` 确实列出私有环境字段指向的同一路径时替换 compiled Plan factory。父进程环境单独存在时保持空注册；普通无 Plan 入口、另一个显式扩展，以及空 `--no-extensions --no-skills --tools read,grep` worker 均有回归。沿现有绝对路径选择实际实例，未增加 basename、文件内容或 source 二次证明。

新增 `tests/unit/agent/owned-plan-loader.test.ts`，直接使用已安装 SDK **1.4.0** 的公开 `DefaultResourceLoader`、`ExtensionRunner`、内存 `SettingsManager` 与 `SessionManager`，无 SDK 全模块 mock：

- 真实 loader 只注册一个 `<inline:pion-owned-plan-mode>`，真实 runner 的 `/plan` 命令 `sourceInfo.path` 来自该 loader；callback 收到的 manager 与 runner 绑定的实际内存 manager 严格同一对象。
- 真实内存分支 restore／tree、命令与 loader reload 驱动工具集合及 Build/Plan callback；旧 factory shutdown 后停止发布，reload 仍只有一个 `/plan`；原始 `getEntries` 设为抛错 spy 且全程零调用。
- 复用本机 esbuild 将 `plan-mode.ts` 以 Node22／ESM／非 minify 的开发与生产常规样式打包到内存。分别调用编译后的 `nativePlanModeExtensionSource()`，断言生成源无 `__name`，以独立 data URL 模块导入，再把生成 CLI 源写入临时目录，交真实 loader/runner 恢复和执行 `/plan exit`，覆盖脱离原打包闭包后的实际调用。

工具目录、工具应用动作及未使用的 model registry 是纯运行时 stub；该用例验证 loader／runner／manager 的真实行为，AgentSession、ModelRuntime、认证、提供商、权限执行与真实业务窗口均未启动。本轮只用临时 cwd／agentDir，无真实 profile、网络、安装或提交。

接续定向命令：

```sh
npx --no-install vitest run tests/unit/agent/owned-plan-loader.test.ts tests/unit/agent/runtime-host.test.ts
git diff --check -- src/main/agent/runtime-host.ts tests/unit/agent/runtime-host.test.ts tests/unit/agent/owned-plan-loader.test.ts docs/native/audits/session-load-lock/narrow-mode-fix.md
```

最初内存导入 helper 使用 `new Function`，Vitest VM 缺 dynamic import callback，产生测试宿主错误；改用直接 data URL import 后上述 SDK 与编译源用例通过。另沿 `tsconfig.test.json` 编译选项，用本地 TypeScript API 对两份测试文件单独取 syntactic／semantic diagnostics，最终均为空；过程中补齐 SDK 工具 stub 的 exposure／source 字段与 shutdown reason。此范围限这两份文件，未据此声明完整类型检查、Node 整体构件或真实 SDK Agent 生命周期验收。
