# Node 连接与业务门后续清理

## 授权与实际范围

本轮只编辑：

- `src/host/native/conversation/conversation.ts`
- `src/host/native/business/{registry,plugins,auth}.ts`
- 上述模块的六份隔离单测及本记录。

`auth-source.ts` 已读；其中保留真实 credential operation/UI receipt，未发现额外纯前端启用确认，无需改动。Bridge、协议、GPUI 和其他生产文件均未编辑。模型／工具 deny、信任、计划模式、执行 ceiling、权限 pipe 原样保留；零自动重发。

## 已落源码

| 项 | 本轮变化 | 保留与接续 |
| --- | --- | --- |
| B03 | sending、aborting、external mutation 改为各自 selection 的真实在途记录；不同目标可继续操作。旧目标 unused-backend cleanup 只归旧 owner，退出仍等待其实际 Promise；去掉全连接 cleanup 门与同步 adopt 门。 | 同一真实 cwd/sessionPath 的实际在途跨 A→B→A 仍占槽。普通失败随原 Promise 收口，旧 finally 只清自己的记录。原 selection/generation 与媒体归属保持。 |
| B13 | Stop 直接以捕获的已选 target 调用原 `agent.abort`，省去前置 `session.state`；已暂存 dispatch lease 继续携带原 backendId。缺少真实路径、Bridge 返回失败均按本次正常错误收口；重复 Stop 仍等待原 Stop Promise。 | **Bridge 仍需父级同改，见下文。** |
| B17 | 读取按已存在操作分类独立 lane；Git 写入仍共 mutation lane，policy/trust 共原 policy lane，question、theme/display/session preferences、provider visibility 与 subagent settings 按既有服务分别调度；保 terminal 的 owned captureLane、Auth 与 verification cancel lane。 | 每槽原 Promise、intent 高水位及 owner/target guard 保持。adapter 已成功返回后，写入保成功事实及原 target/intent envelope，旧发布由连接/UI 归属退休；读取仍拒绝过期发布。adapter 内部完成写入后再抛 guard 的情况继续由所属 adapter 跟进。 |
| A25 | 返回的同步／普通／closed 失败记录为本次 `failed`，snapshot 回 idle，允许后续明确操作；去掉 unknown→全 mutation 禁用链。 | CLI 仍运行时 manager 原 Promise 保 pending，domain 与 shutdown 继续持有。成功事实保留，失败保旧目录与未知安装 badge。 |
| C08 | 缺 opener 仍可开始已明确选择的 OAuth；已准入的同一 operation、challenge receipt 和实际 completion 保持。无 opener 时用现有 link.label 展示原准入 URL，供手动复制。 | openUrl 仍明确返回 unsupported；不自动打开。前端启用／登录的额外确认与手动复制控件由 GPUI 所属实现接续。 |
| C17 | 现有 `prepare(action, source)` 直接承接一次明确安装／移除意图并返回 mutation；删除 domain 的风险确认 ticket 与第二轮 apply。旧 apply 只返回失效 ticket，无包操作。 | 现有包参数、scope/current owner 与 manager guard 均保留；实际包权限仍归原服务。**GPUI 需接纳 prepare 的 mutation 回包，退休其二次确认流程。** |

## 父级接续：范围外证据

1. `AgentBridge.abortNativeConversation` 当前仍要求必填 `expectedBackendId`，并 `await querySessionInfo(backend)` 后再 stop。普通已选 target 的 Stop 现在无需状态预读，父级须调整此方法：从 `existingNativeBackend(target)` 捕获原 backend/client，直接走原 `abortBackend`；保真实 target、原 client、实际 pending 与迟到归属，缺目标正常报错。`agent-service.ts` 转发类型也需相应接受可选 backendId。该端点未改，B13 整链保持待接。
2. 插件 GPUI 仍需将明确点击直接对应当前 prepare 的 mutation 回执；本轮未编辑 GPUI／协议。
3. Auth GPUI 的额外 prepare/login 确认、缺 opener 的显示与手动复制入口仍属前端接续；本轮仅处理 backend admission 及现有 label 投影。
4. B17 registry 已处理 adapter 正常返回后的发布退休。`preferences.ts`、`models.ts` 等仍有写入 await 之后的内部 assertCurrent；这些文件超出本轮范围，保持待逐服务跟进，未宣称整组完结。

## 验证

执行现有本地 Vitest，六份定向隔离单测通过（112 项）：

```sh
./node_modules/.bin/vitest run \
  tests/unit/host/native/native-conversation.test.ts \
  tests/unit/host/native/native-business.test.ts \
  tests/unit/host/native/native-business-cancel-lanes.test.ts \
  tests/unit/host/native/native-p5-plugins.test.ts \
  tests/unit/host/native/native-p4-auth.test.ts \
  tests/unit/host/native/native-p4-auth-source.test.ts --reporter=dot
```

覆盖不同目标在途分离、同目标 ABA 持槽、cleanup 与退出、Stop 无 State 及明确重试、读写并行和写冲突、成功写入原 envelope、过期读拒绝、插件一次意图／普通失败／真实 pending，以及无 opener 的 OAuth 准备与原认证 owner。

限定文件 `git diff --check` 通过。未执行类型检查、构建、全仓测试、SDK 会话调用、真实 CLI 安装、Auth 网络、用户资料、GUI 或发布操作。已复核 `AGENTS.md`；长期说明及总清理实账交父级统一同步。
