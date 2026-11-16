# Host 宿主适配

根目录保留 Agent/Profile 组合、私有管道和连接所有权。运行及打包入口固定为 `agent-sidecar.ts`、`profile-sidecar.ts`、`policy-client.ts`、`dev-sidecar.mjs` 和 `native-data-migration-entry.ts`。

原生适配按功能归组：

| 目录 | 职责 |
| --- | --- |
| `native/business/` | 业务 registry、认证、模型、权限、Git、会话、任务、用量、工作流、插件及终端领域。 |
| `native/conversation/` | 对话、草稿、历史、阅读位置、队列与工作区投影。 |
| `native/media/` | 附件、派生预览、图片、文件引用与受控远程资源。 |
| `native/system/` | 剪贴板、显示偏好、Node PTY、通知和系统外链端口。 |
| `native/migration/` | 显式数据迁移及所属用量采集。 |

适配层通过显式宿主端口复用 `src/main/` 的原 services；生命周期、安全所有权、导出符号与协议身份保持。共享传输协议位于 `src/shared/desktop-protocol/`，原生业务 UI 的当前状态见[原生文档索引](../../docs/native/README.md)。
