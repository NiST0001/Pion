# E01–E08／F01–F06：启动、独立端口与维护收尾

范围：逐项复核原 inventory 与 cleanup-status；保留本轮前已有成果。只改所属启动／维护模块及隔离回归。共享总表、AGENTS 与功能总文档交父级整合，本报告描述当前源码。

## 逐 ID 结果与保留根由

| ID | 本轮收尾与当前接线 | 保留根由 |
|---|---|---|
| E01 | `dev-native.mjs::checkLocalChatDependencies` 已沿实际所需 SDK 文件启动，未调用精确 patch 检查。`capability-mcp.ts::readCanonicalConfiguration` 删除 SDK 1.4.0 精确版本与 package.json 前读，采用实际 `loadMcpConfig` 导出。 | MCP 仍用已有只读配置 loader，项目 trust、执行权限及第四权限 pipe 保留。`apply-sdk-patches.mjs` 的精确修改模板／hash 仅供明确 SDK 补丁准备及正式 candidate 校验；开发、试跑和试用安装未调用它。此次未执行补丁工具。 |
| E02 | `native-dev-cache.mjs` 删除 stage 的权限／mount 拒门、父目录 FD/inode 多轮证明和依赖链接身份硬拒；`native-dev-runtime.mjs` 删除源码位置／链接额外拒门和 build 后 inode 复核。相同实际依赖链接替换正常完成。`nativeWorktreeRealpath` 使用实际 realpath，外置链接令缓存旁路，正常构建继续。 | mkdtemp 独立 stage、真正入口和导出／引用布局仍供运行。source 内容 key、工具 metadata 失效及 archive digest 只决定命中／重建；缓存 owner／模式／体积检查只影响缓存资格。清理自身 stage 时保其实际目录 inode，避免删替换目录。 |
| E03 | 复核 `dev-native.mjs` 的 Rust／Node 双就绪及唯一 GPUI spawn，未改首帧时序。 | 缺实际入口／构件需报告真实运行错误；GPUI 首帧 present 后业务 pump、第四权限 pipe 与真实 child/stdio owner 保原接线。 |
| E04 | `profile-pipe.ts` 去专属 16 KiB 和双帧 chunk 小门，复用共享 FrameDecoder 的实际帧规格；去整段 5 秒握手期限。JSON 先解析，按当前协议字段投影后复用现有请求校验，hello／ack／request／shutdown 扩展字段可通过。`dev-sidecar.mjs` 去 4 KiB／聚合小门及 5 秒 timer，按 JSON 类型／版本处理。 | `profile-sidecar.ts` 仍要求显式根与继承私有 pipe，未新增网络或 SDK。UTF-8、帧长度、协议类型／版本／families、单调 request id、单次实际写回压及真实 Store Promise 保留。慢 Store 继续原 Promise，无 deadline 替换。 |
| E05 | `profile-writer.ts` 去祖先目录 proof、内容／mtime／nlink 重复证明与已失败实例锁；捕获 wx 新 inode 在写 marker 前，部分写失败仅清自身 inode。release 失败可显式再收尾。迁移已退出任意 lock／tmp 名称扫描。 | `.pion-profile-writer.lock` 是参与式维护互斥，约束同协议维护者；已有／替换 inode 留原样，既有 marker 不读、不删。release 等调用者真实 drain；未 settle Promise 持原 owner。该锁未证明其他日常进程已退出。 |
| E06 | `data-migration.ts` 去读取前后多轮 stamp／inode、目录反复校验及 publication 后的重复身份链；去配置／renderer 人为字节门、capture 前整批重复读取。`migration-usage.ts` 去 capture 中多轮 sessionRoot inode 复核。CLI 去 16 MiB intent 与未知扩展字段拒门。一个 domain 发布失败保其事实并继续其他 domain，零写重放。 | 显式 source／bundle／新 target、精确参数、实际 schema 版本／字段类型、原始 raw 字节和 hash、plan 参数关联及 no-overwrite link 保留。发布后的实际 link／sync／close 与部分成功分别记账。源文件／原 target 和他者锁留原样，真实 IO、capture、lease Promise 归原 owner。 |
| E07 | `native-install.mjs` 去 settled close／unlink 错误的 poisoned 实例位。marker 写前保存 wx inode，partial write 可正确清理；早期 proof 读取失败时保存原 FD供下次明确维护收尾。遗留锁清理仅处理同 prefix，不阻其他 prefix。卸载删除时核一次原文件身份／字节，去全树重复预读和 unlink 后重复证明。 | prefix wx 锁是真正参与式维护互斥；只删除本实例捕获 inode，既有／替换锁保留。真实 pending 继续占原单槽，零自动重做 install／write。卸载仍只处理原 inventory 的程序文件，profile、SDK、旧安装和用户数据保留。 |
| E08 | `native-package.mjs::checkNativeCandidate({runtimeOnly:true})` 使用普通 manifest 读取与真正运行文件，略过正式发行内容证明。`native-install.mjs` 的试用安装沿 runtimeOnly 检查并复制实际文件，记录本次实际安装字节；默认不再调用正式 `prepareNativeCandidate`。`native-launch.mjs` 保 runtimeOnly，完整 close 后非零退出记 failed。 | 正式 candidate 默认完整 schema／SDK patch／逐文件内容、许可和发行 evidence 门原样留；`release:blocked` 保留。本轮未执行正式准备、安装或发行。试用仍核真正平台／入口／布局与明确根，实际 child/stdio 收尾保持。前缀和程序文件路径继续关联用户选定的目标。 |

## F：当前活源删除复核

| ID | 静态复核结果 | 其他保留项 |
|---|---|---|
| F01 | `native/computer-use/`、`src/main/computer-use/`、Agent ComputerUse 入口均已删除；运行装配无启用 flag／nonce，无 `optionalCuaMCP`。 | 普通原生 GPUI 与 Node owner。 |
| F02 | ComputerUse service／bridge／shared 捕获控制类型及 Portal 选源链已删除。 | 普通模型／工具 deny、trust、plan、ceiling 与第四 pipe。 |
| F03 | model-gate／bridge 文件及 runtime taint／facade／watch ACK 装配已删除。 | 独立 Codex 生图保持原授权／认证来源，无新替代能力。 |
| F04 | coordination 与 `scripts/computer-use-maintenance.mjs` 已删除。 | 用户 marker、旧资料及维护记录未读写。 |
| F05 | service／wayland-driver／shared 专属预算、帧 fence 和动作协议随功能删除。 | 其他现存协议与资源数学基础。 |
| F06 | Portal／PipeWire／GPU readback／virtual_input helper 源码与专属 worker park／accounting 路径已删除。 | GPUI、媒体和普通子进程的真实未 settle owner。 |

活源搜索覆盖 `src/`、`scripts/`、`native/` 的 ComputerUse／optionalCuaMCP／taint／nonce／facade；唯一文字命中是 `src/shared/release-notes.ts` 的历史发布说明。未改历史说明、许可或用户资料，未新建 Cua 可选替代。

## 实际验证

仅隔离 fixture／内存 mock；所有命令均未构建真实应用，未打开实际 SDK、用户 profile 或 GUI。

- `/tmp/pion-final-launch-unit.log`：4 文件 47 项通过，覆盖 profile 大扩展字段／慢 Store 原 Promise、writer 替换 inode／失败 release、迁移独立 domain 部分失败继续／原字节、纯 mock MCP loader。最终 writer 小改后另有 `/tmp/pion-final-launch-writer-last.log`，4 项通过。
- `/tmp/pion-final-launch-dev-fixture.log`：4 项通过。仅临时 checkout 的假 Cargo／Vite／SDK 文件及记录用二进制，覆盖暖缓存、mount metadata、等价依赖 link 和普通 linked source；没有真实 Rust／Node 构建或 SDK 加载。
- `/tmp/pion-final-launch-command.log`：10 项纯计划／fake child 回归通过。
- `/tmp/pion-final-launch-install-mock.log`：12 项纯 mock 通过，含 partial marker write、settled close failure 后明确维护、真实 pending 和他者锁保留；排除实际 lifecycle 安装测试。
- `/tmp/pion-final-launch-diagnostic-fixture.log`：5 项纯诊断 stdin/stdout fixture 通过，仅运行独立无 SDK 诊断脚本。
- `/tmp/pion-final-launch-package-fixture.log`：1 项临时假运行树读取通过，未运行其中任何二进制或 SDK。
- 所属修改 `git diff --check` 与修改脚本 `node --check` 通过。

初轮两项旧期待（301 分钟固定上限、同 inode marker 内容变化即丧失归属）与本轮目标相悖，已分别改为真实字段类型错误和替换 inode 归属回归后通过。一次纯 launch proposal 回归暴露路径未采用已有 `packagePath`；已复用该 helper 保原目标文件行为并通过。

未执行：完整 types／测试／build、真实 SDK／认证／网络／费用、实际安装／维护／迁移／用户 profile、GUI、发布。完整 `capability-mcp.test.ts` 旧 SDK 解析测试未执行；其旧版本钉死断言已改为实际 loader 缺失断言，新增纯 mock loader 用例已执行。旧验证收据仍归所属快照。
