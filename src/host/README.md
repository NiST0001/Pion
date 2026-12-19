# Host 宿主适配

根目录保留 Agent/Profile 组合、私有管道和连接所有权。运行及打包入口固定为 `agent-sidecar.ts`、`profile-sidecar.ts`、`policy-client.ts`、`dev-sidecar.mjs` 和 `native-data-migration-entry.ts`。

原生适配按功能归组：

| 目录 | 职责 |
| --- | --- |
| `native/business/` | 业务 registry、认证、模型、权限、Git、会话、任务、用量、智能体、[可选创作](native/business/creation.ts)、插件和终端。 |
| `native/conversation/` | 对话、草稿、[历史分页与索引](native/conversation/history-requests.ts)、阅读位置、队列与工作区投影。 |
| `native/media/` | [附件和文件引用请求](native/media/input-requests.ts)、剪贴板导入、图片预览与受控远程资源。 |
| `native/system/` | 剪贴板、显示偏好、Node PTY、通知和系统外链端口。 |
| `native/migration/` | 显式数据迁移及所属用量采集。 |

[agent-service.ts](agent-service.ts) 组合请求处理器，持有连接内的服务及关闭顺序。[agent-service/](agent-service/) 中，`surface` 转发窗口事件，`clipboard` 交接复制请求，`git-workspace` 组合 Git 与工作树操作，`runtime-domains` 接模型和设置，`operations` 分派宿主操作。

[AgentBridge](../main/agent/agent-bridge.ts) 公开宿主调用接口。[runtime.ts](../main/agent/agent-bridge/runtime.ts) 持有单个实例的会话选择、后端池和在途请求，原型方法转交各模块。各模块用 `Pick` 列出所需的状态与操作。`backend-start`、`backend-events`、`backend-stop` 管理后端生命周期；`send`、`dispatch`、`follow-ups` 处理发送、派发和队列；[会话文件事务](../main/agent/agent-bridge/session-files.ts)负责删除和迁移，[生成图交接](../main/agent/agent-bridge/generated-image-handoff.ts)按所属策略管道管理一次性回执。

`src/main/agent-runtime.ts` 是 SDK 子进程入口。`agent-sidecar.ts` 通过私有管道校验请求，由 `ConnectionOwner` 管理准入、发布和收尾，直接调用 `src/main/` 的 Node services。共享传输协议位于 `src/shared/desktop-protocol/`，服务事件沿用 `src/shared/ipc.ts` 的事件名。历史数据转换仍由显式迁移入口处理。原生业务 UI 的当前状态见[原生文档索引](../../docs/native/README.md)。

`project.catalog` 仅供交互工作区拉取旧版形式的项目／工作树／已落盘会话侧栏。每连接保留一个 generation 与一个实际在途页：先交付 `listGrouped` 的项目头，再依次捕获各 Git 登记表及 exact-cwd 会话清单；后续页沿已捕获源顺序续读。普通目录及拓扑失读项目保留自身 cwd 的分支行，局部失读带标记继续。续页只接受上页的 `nextOffset`，终页为 `null`；刷新须用更大 generation 从 0 开始。空闲游标过期不释放真正 pending。会话元数据复用 `SessionDiscovery`，无整表统计补齐或推送；文件夹与归档由 Rust 的独立快照投影。
