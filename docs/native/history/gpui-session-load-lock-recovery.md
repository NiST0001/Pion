# 会话加载与发送资格收口

## 范围

用户要求提交累计成果后继续检查会话加载与偶发锁住。累计成果已提交为 `4a535ebc`（`refactor(native): simplify runtime guards and retire ComputerUse`），未推送。以下为该提交之后的修复，覆盖选择 → 恢复 → 模式 → 草稿绑定；现场原始触发包仍待对应。

## 已复现与修复

| 路径 | 原问题 | 当前处理 |
| --- | --- | --- |
| 冷恢复模式 | STATE 先生成空模式，随后同 client 的实际分支读取已确认 Build／Plan，返回的恢复回执和缓存仍为空 | 在真实分支确认处同步同次 `info.nativeControls.mode`；未知保持未知 |
| 普通 State 读取 | 刷新先清模式，普通读取失败后持续失去发送资格 | 普通读只退休本次 idle 确认，保同 producer 的已确认模式；实例替换、真实 inactive 与所属变更照常退休 |
| 激活与独立模式读取 | accepted Resume 已有模式仍等待额外读；恢复前的模式读迟到后覆盖或清掉激活事实 | 复用恢复回执已有模式；以原 pending 的 `runtime_changed` 退休恢复前模式／活性投影，原 wire 请求继续结算；普通读错误保已有事实 |
| 后发模式事实 | 首轮修复笼统保留已有模式，会忽略恢复后有效的 Plan／inactive 样本 | 后发有效读正常更新；真实 inactive 退休活性并让下一次明确行点击进入恢复；无自动 Resume／Send。新增回归在中间实现实测失败后收敛 |
| 同会话明确重选 | 激活后模式读普通失败，重选直接因已有活性返回 | 明确行点击可补读缺失模式，原请求未返回时仍保原槽 |
| 草稿交接 | staged destination 的 bind 收到派发前 `Rejected/operation-busy` 后仍冻结编辑器，并在常规 cycle 自动重提 | 结束本次 staged 冻结，保原稿、媒体与 CAS；journal 等明确 retry，常规 cycle 零重提 |
| 待处理会话首次进入目录 | 同 cwd 先以 `pending:*` route 开会话并绑定草稿，Sessions 首次发现时换成 `session:*`；同 key 草稿拒绝新 route，后续发送持续失效 | 首次跳转即复用普通 session 路由编码；原 `undiscovered` 生命周期保列表暂缺时的选择，首次发现退休该标记，真实移除仍正常退休。外部 cwd 保原只读 pending 范围 |

路由回归跨 `BackendChat::select_pending_target`、`accept_list` 与 `BackendDrafts::set_selection/can_send`，旧代码实际失败于 `draft editor route or key changed`；修后同一 selection／route／target、原稿与发送资格保持，后续真正移除仍退休。原 Drafts route／key 校验保留。

Restore 隐藏／IME 残留本轮未复现；新增纯状态回归核一次性 update 退休及原稿保留。正常 UUID 首发分配的既有 route 复用保持。

## 保持

- Context → Index → Full、完整分支、跳转条、阅读锚点及已有显示恢复。
- SDK 模式事实、deny／信任／计划模式／工具 ceiling，真实 setter pending、producer 与选择归属。
- 原 Draft Entity、媒体、实际 marked text、journal CAS，所有实际 RPC／Child／FD／GPU owner。
- 零自动消息重发、自动模式写入、自动激活或草稿覆盖；未读取真实会话／profile／认证资料。

## 最终验证

日志位于 `/tmp/pion-session-load-lock/`：

- Node：`native-conversation-prepare.test.ts`、`native-conversation.test.ts`，**109 passed**，`node.log`。
- Rust：`backend_chat::` **104 passed / 4 ignored**；`backend_drafts::tests::` **20 passed**。唯一 headless rewind 用例显式排除，四个既有真实 transport 环境用例保 ignored；无 GUI。见 `rust-chat-final.log`、`rust-drafts-final.log`。
- `npm run typecheck`：Node 与测试 tsconfig 均通过，`typecheck-final.log`。首次执行指出原生回执的静态类型缺 `nativeControls`，已用既有投影的 `ReturnType` 补齐原生 getter 类型；无新增运行检查。
- Rust 1.98.1 `--offline --locked --bin pion-native-dev` 默认开发构建通过，`rust-build-final.log`。
- 原 `buildNativeNode` 开发三入口与共享 ESM 构建通过，未执行构件；私有输出 `/tmp/pion-session-load-lock/node-dev-00IMYq`，`node-build.log`。
- 会话测试中两处前轮清理已退出的旧限制断言同步：完整逻辑正文与物理 G1 帧分开核验，兼容附加字段仍保必要 target 校验；生产解析规则本轮保持。

早期失败、中间修复及各域原始证据见 [Node](../audits/session-load-lock/node-selection.md)、[Rust 状态](../audits/session-load-lock/rust-history-runtime.md)、[Resume](../audits/session-load-lock/rust-resume-mode.md)、[编辑器](../audits/session-load-lock/rust-editor-handoff.md)。其中父域待接路由及笼统保留模式的交接已由本记录覆盖。

本轮无真实业务窗口／GUI／GPU 验收、SDK 工厂启动、模型／Auth／网络请求、用户资料写入或运行实例交接。源码缺陷及纯回归已复现，用户原事故是否覆盖全部触发条件仍待现场对应；新构件未替换运行中的业务实例。
