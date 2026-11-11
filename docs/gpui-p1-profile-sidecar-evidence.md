# P1 sidecar：G1 证据与后续退出门

## 当前结论

**P1/G1 headless 核心闭环通过**：独立设置域、Agent sidecar、权限执行租约、原 Store/Bridge 与 Git/验证/工作流 owner 已完成源码接线及隔离验证。原生启动器仍运行诊断 sidecar，未自动启动 Agent；GPUI 业务 UI 尚待后续阶段。P2–P7 保持各自退出门，发行还须解决 Node 来源、签名许可及 prepackaged 路径。

## 实现与已检查

- `src/host/profile-sidecar.ts` / `profile-pipe.ts`：私有 stdin/stdout、显式 userData，复用分帧与严格 JSON 协商；offer/selected/ACK 后才打开 profile。白名单仅状态、主题与提问设置，单帧 16 KiB，单输入块两帧预算，递增请求 ID、单请求/单写入背压及真实设置变更事件。
- `connection-owner.ts`：内部连接对象，退休拒新操作/迟到发布，真实 Promise 收口前保槽。输出关闭会主动关闭输入以唤醒空闲读取；不依赖下一条消息才能收尾。
- `profile-service.ts`：复用原主题/提问 Store，提问保存保原发布前 owner 回调；关闭等待公开请求和所有 Store 的实际 shutdown，再释放 lease。公开读取期限不作为底层 FS 收口。
- `profile-writer.ts`：canonical profile、独占 wx/no-follow marker、目录与 FD 身份复查。已有/未知 marker 不抢占；服务/close 失败保守保留标记。unlink 未核验仅报未知。它约束参与同一协议的宿主，非 OS 沙箱或跨版本强制锁。
- `electron.vite.config.ts` 添加内部构建目标；已有 `electron-builder.yml` 的 `out/main/**/*` 解包规则覆盖此路径。完整产品构建及最终包仍待独立验证。

## 早期设置域隔离验证（历史）

此前经单独授权，在无网络、清空环境、项目/依赖只读且 HOME/userData/AgentDIR 隔离的环境执行：

- 定向 12 文件、98 用例通过，覆盖连接退休/真实 drain、profile 同路径和目录别名争用、未知 close/失败隔离、Store 复用、协议白名单、重复 ID、错误 ACK、UTF-8/长度/截断、输出关闭及背压。
- node/web/test 三套 TypeScript 检查通过。首次 test 类型检查发现进程夹具的循环类型推断，显式标注夹具类型后复核通过。
- 进程夹具仅在临时目录用现有 esbuild 打包设置域入口；检查该临时 bundle 无 Electron/SDK 导入。真实 Node child 完成双向握手、主题落盘与事件；同 profile 第二个 child 拒绝并实际关闭，第一实例仍可响应；正常 shutdown 后观察零码进程/stdio close，后续实例可重新取得 lease 并读到保存值。合成 auth 文件保持原样。
- 真实子进程证据仅覆盖本机临时设置域进程；故障收口与 pending 的其余分支使用注入/模拟，不扩大为所有操作系统、文件系统或 Agent 进程树通过。

当时的日志位于 `/tmp/pion-p1-tests.l4NWfpTK/`，该临时目录现已缺失。该阶段未构建完整产品、运行 GUI/真实 Agent、认证、模型、安装或发行；未读取真实用户配置。

## Electron 生命周期补全（前轮）

- `main/index.ts` 在 whenReady 后、领域 load 前取得 `ProfileWriter`；未取得准入便退出时只排空启动，不触发未准入 Store 的初始化/写入。lease 取得期间退休会接管迟到 lease 并等待释放，启动失败不遗漏 admission barrier。
- 所有 typed IPC 注册经过宿主 `ConnectionOwner`，领域 owner/主帧门保持。退出同步退休 Bridge/请求、停止后台采集；分别等 producer、启动与 IPC、Store、账本，最后 release 再 quit。第二遍 quit 不新派发未等待的写入。macOS 窗口关闭和最终服务关闭分开，完整 GUI 尚待验收。
- 验证、工作流、Git、终端、权限、运行账本、认证、插件、能力和提供商显示等补共享 shutdown 与真实 pending。Workflow 的并行 Git 查询全部 settle；命令 error 不再提前释放，取消等 child/stdio 与已启动 taskkill close。Verification 允许关闭期间加入既有取消，防止 Workflow 同时关闭被 admission 门反向阻塞。
- Bridge 永久宿主 stop 使用历史 writer 的实际 SDK stop/exit/stdio 屏障，失败 Promise 保留。未知项按 backend 对象保存；同 cwd 新进程完成只退休自身，旧项保留；ingress drain 后再复查未知收据。工作流权限扩展改为复用 Bridge 的同一 Store。
- RunStore 先 load 后写、坏读保源，关闭等待加载/恢复/定时与最后写入。其他存储在确认 close 且尚未发布的写失败时清理自己的暂存、允许显式后续请求；rename/close/cleanup 未知则保暂存与旧内存，原实例隔离。

前轮隔离验证：39 个 unit 文件/1120 用例，以及一份 jsdom 队列集成文件/2 用例，合计 **40 文件、1122 用例通过**；node/web/test 三套类型检查退出码均为 0。日志当时位于 `/tmp/pion-p1-lifecycle.AEbEp5Lp/`。该轮重建临时 HOME/配置/AgentDIR 与配置文件，复用已有只读依赖，未安装依赖。

首轮发现旧夹具的 load 前写入、Git mock 丢失 promisify.custom、共享 load Promise 身份、异步准备时序和旧 rename 清理期望等问题；逐项修复并保留实质断言后通过。主程序装配、SDK/PTY/认证取消和未知资源分支主要使用 mock；临时 Git fixture 使用本地合成仓库，完整产品退出仍待实机验收。未执行 GUI、真实 Agent/模型/认证、真实 PTY、完整构建、安装或发行。

## 本轮 G1 实现与证据

- `agent-sidecar.ts` / `agent-pipe.ts` / `agent-service.ts` 提供显式绝对路径、私有分帧连接及 host 创建的 owner，复用原 Store、AgentBridge、Git、Verification 和 Workflow；请求 schema 白名单覆盖状态、Agent、会话、权限、项目可信、提问、能力、Git、验证和工作流，事件按连接活性发布。`control.status` 与能力目录读取保持只读，避开 SDK 启动和认证。关闭等待真实 producer、服务及 Store 收口后释放 ProfileWriter。
- SDK child 第四条继承管道（FD 3）承载权限和提问设置。generated first-party gate 以 input 身份 WeakMap 与 SHA-256 绑定意图；实际 `tool.execute` wrapper 通过父进程同一 `ToolPermissionStore` 请求批准和执行租约，提交前同步复核 pipe、owner 与 epoch。deny intent 阻止相关新执行并等待相交旧租约真实 end，或 SDK 进程及全部 stdio 的正面退出收据；EOF 退休连接，取消与 EOF 均保留已发租约至真实收口。Question runtime 经同一管道读取父进程 `QuestionSettingsStore`。
- 长期授权先暂存，随后同步 guard、`renameSync`、内存提交；局部更新保留未修改类别的继承 deny。策略变化替换 epoch 并拒绝旧 pending；会话授权绑定完整类别组合，高风险仅单次，YOLO 仍受 deny 与 ComputerUse 独立门约束。
- Node factory 使用显式绝对 Node、SDK capability marker 补丁、`onHostPipe`、`didNotSpawn` 及 preflight 退休屏障；普通 Agent、Workflow 和 Plugin CLI 均有源码接线。`postinstall` 调用 SDK patch 脚本；`beforePack` 校验目标 manifest/hash 后注入 `extraResources`。当前依赖本体保持原样，本轮只在临时副本应用 overlay；生产 Node 二进制尚未 stage。
- 最新集中验证日志 `/tmp/pion-p1-g1.QDx2RB/g1-regression-confirmed.log`：40 文件、907 用例通过。真实 Agent sidecar 和 SDK child 使用离线 faux provider，`read` 沿已有 allow 策略执行，`write` 与 `bash` 各经一次 allow-once 执行；最终消息与 `agent_settled`、会话落盘、实际 Node exit/stdio、profile 重开及合成 auth sentinel 不变均有覆盖。真实 Workflow worker 的 read/write 成功；bash 超出角色显式工具子集，由 SDK 拒绝，角色范围未扩大。真实 `VerificationService` 执行本地 npm→Node 检查命令并关闭。故障协议、迟到和未知收口主要使用 mock，真实子进程证据限于该隔离环境。
- Node artifact 合成检查 `/tmp/pion-p1-g1.QDx2RB/g1-node-artifact-final.log`：4 项通过。最终 node/web/test 类型检查退出码均为 0，日志为 `g1-types-{node,web,test}-final.log`。补丁声明中的只读 capability 字面量与测试模拟缺失 marker 的类型冲突已修正；该 Node fixture 随后单独复核通过，见 `g1-node-fixture-confirmed.log`。
- 验证使用无网 bwrap、只读项目及依赖、临时 HOME/userData/AgentDIR。真实工作树已有 `node_modules`，需同时以只读主依赖覆盖 `/project/node_modules` 和 `/node_modules`，并将临时 RPC patch 的两个文件 overlay 到两处，避免读取旧 SDK；修正后 capability=1 且最终集中验证通过。此前失败日志保留为排障历史。

## 后续退出门

- 完整 GUI 初始化/退出交错、macOS/Windows 与其他平台、真实 provider 及计费、SDK/PTY 全进程树边界继续分别验收。profile marker 约束参与同协议的 Pion userData 宿主，SDK 根及其他程序沿各自生命周期。
- P7 发行仍需实际 stage 生产 Node，核对来源、签名与许可，并验证 prepackaged 路径及目标包。mock artifact 检查只覆盖装配逻辑。
- 本轮未执行 GUI、完整产品 build、install、release 或认证；离线 faux provider 证据只覆盖本地调用路径。
