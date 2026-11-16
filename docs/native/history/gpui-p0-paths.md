# GPUI P0：数据根与派生进程初查

状态：静态源码盘点，覆盖主要路径，完整路径矩阵与实际启动回执待完成。未读取用户凭据或配置内容；未启动服务、进程或 GUI。SDK 内部行为参考本机已安装 Pion 所附的 pi SDK 1.4.0 源码，版本与项目声明一致；实际迁移构件仍须核对依赖身份。

| 范围 | 当前路径来源与入口 | 迁移核查 |
| --- | --- | --- |
| Electron 领域存储 | `src/main/index.ts` 设置 `PION_USER_DATA_DIR` 对应的 Electron userData；`projects.ts`、`app-settings.ts`、`tool-permissions.ts`、`theme-settings.ts`、`session-organization.ts` 等使用该根。运行记录、账本、工作流和验证等另有各自存储与退出协议。 | 清点直接读取 Electron 的位置，向 Node 服务注入明确根；核对每个实际打开路径、坏读保源和退出收口。账本还有 SDK sessions 补录来源与专属锁。 |
| SDK 会话 | `src/main/agent/runtime-host.ts` 调用 `getAgentDir()`，并以 `SessionManager.create(root)` 创建新会话；`agent-bridge.ts` 也处理会话发现与路径。 | SDK CLI 的会话路径选项和 Pion RuntimeHost 是不同入口；须逐一核对实际 agent 根、cwd 和打开文件。仅隔离 userData 仍需核验其他 writer。 |
| 认证与模型 | `src/main/provider-auth.ts` 创建独立 `ModelRuntime`；`src/main/provider-config.ts` 从 agent 根派生模型和认证文件。会话 runtime 通过 SDK services 创建自己的相关服务。 | 对照实际构件的 SDK 实现，分别核对认证、模型、设置、信任和资源根；原认证源复用或新登录须用户单独选择，refresh 可能写回实际来源。 |
| 插件包管理 | `src/main/plugin-manager.ts` 既有 SDK 包管理分支，也有经 `src/main/pi-runtime.ts` 定位 CLI 的分支；涉及 `getAgentDir()`、home cwd 和继承环境。 | 分别核对 CLI 环境、Agent 根、包配置以及包管理器缓存；真实安装涉及第三方代码，须另获批准。 |
| 工作流 worker | `src/main/workflow/runners.ts` 在角色 worktree 启动 Pi CLI RPC；`src/main/workflow-manager.ts` 管理角色工作树与 userData 内权限配置，同时兼容旧路径。 | 分开核对项目 worktree、userData 配置、worker 的 SDK/CLI 会话、继承环境和实际进程/stdio 收口。 |
| 验证与项目命令 | `src/main/verification.ts`、`src/main/command-runner.ts` 在项目 cwd 启动指定工具并继承环境；工作流 Git 命令亦有各自进程。 | 工具可能访问自身 home、缓存、临时目录与项目文件；按实际 executable 和子进程逐项记录，取消与真实退出分开。 |
| ComputerUse 协调 | `src/main/computer-use/coordination.ts` 根据系统账户 home 定位协调 marker，与 profile 根分别管理。 | marker 保持同账户共享独占；构造/状态读取保持惰性，获准 Start 才 claim，未知状态保留，释放依实际资源收口。 |

## 后续工作

1. 全量追踪 `app.getPath`、`getAgentDir`、home、spawn/RPC、SDK 全局及项目设置、MCP、包管理器缓存和临时目录；记录读取者、writer、初始化时机与关闭凭证。
2. 按领域、SDK runtime、ProviderAuth、CLI 和 worker 分别设计 profile 注入与实际路径回执；保持单写者、账本 capture、逐域导入记录和失败保源。
3. 获准后使用隔离空目录、合成数据和受控替身逐项验证实际打开路径、进程继承及收口。认证、真实插件安装、用户数据导入、共享写入与 ComputerUse 操作分别取得授权。

详细迁移和回退规则见[迁移计划第 9 节](../migration/gpui-migration-plan.md#9-数据与回退)。当前清单只作 P0 起点，尚未证明全部派生路径已隔离。
