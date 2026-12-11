# 额外防御清理：本轮集成收据

## 结论与范围

当前源码的 Node／测试类型检查、定向回归、默认 Rust 开发构建和 Node 开发／生产构件通过。验证全部限隔离夹具、纯状态／mock 与离线缓存；未启动业务窗口、执行真实 SDK／认证／提供商请求、操作用户 profile、系统剪贴板或 PTY，未安装、提交或发布。

103 个审查分组继续按[实账](cleanup-status.md)跟踪：已清 35、部分 44、权限保留 8、接口基础 13、待处理 3。分组数仅为审查组织口径，部分行保留具体残余。本轮验证覆盖已实现部分。

## 实际结果

日志目录：`/tmp/pion-defense-cleanup/`。

| 收据 | 实际结果 |
| --- | --- |
| `types-final.log` | `npm run typecheck`：Node 与测试 tsconfig 通过。 |
| `node-final.log` | 29 文件、675 项通过；涵盖协议／拥塞恢复、Bridge、Stop、队列、存储、会话／历史、插件、Auth 和媒体协议。沿项目原 30 秒超时配置，最大两个 worker。 |
| `permissions-final.log` | `tool-permission-policy`、`permission-runtime`、`subagent-permissions`、`capability-policy` 四文件、236 项通过，保 deny／ask、执行来源、子代理与 ceiling。 |
| `rust-scoped-integrated.log` | 八个有效 filter 合计执行 56 项通过：队列、阅读、Auth、草稿目录、媒体、引用和显示恢复；另一个 filter 命中 0 项。 |
| `rust-queue-final.log` | 队列取回 4 项通过，包含未知取回仅限制原 target/backend/run、真实 pending 仍持槽。与上一行有重叠。 |
| `rust-plugins-final.log` | 正确过滤 `--bin pion-native-dev p5_plugins::tests`，4 项通过，覆盖单次明确意图、原请求回执、隐藏与错来源。此前错误模块过滤的 0 项结果仅计命令／编译。 |
| `rust-integrated.log`、`rust-build-final.log` | Cargo 1.98.1、offline／locked，默认 `pion-native-dev` check 与开发 build 通过；最终 build 无本轮遗留 dead-code warning。 |
| `node-builds.log` | 现有 `buildNativeNode` 实际构建开发三入口和生产六入口／共享 ESM；私有输出分别位于日志记录的 `/tmp/pion-defense-cleanup/node-dev-*`、`node-prod-*`，未运行构件或替换窗口。 |
| `rust-preview-final.log` | 命中 0 项，只有测试目标编译／命令结果；无预览测试或视觉通过主张。 |

## 首轮失败如何收口

- Rust 的旧 `BUSINESS_PARAMS_BYTES` 和 `QueueEdits.blocked()` 引用已修；队列按原 run 收窄，新增独立回归。
- Stop 去 State 前读，集成夹具改核原 target／实际 backend lease，保原历史和索引；已确认写入回包保原目标事实，旧 UI 自行退休。
- 账本先断言普通重扫／重启复用一次解析，再断言明确 archival capture 按原合同强读第二次；未改 `ledger.collect` 实现来迎合旧断言。
- 历史费用断言接纳实际 SDK `usage.cost.total`，其余私有内容过滤与原文件字节保持断言仍在。
- 8 MB 只读历史例在手动 8 秒运行曾超时；独立 20 秒诊断约 10.4 秒完成，最终沿项目原 30 秒配置通过。无超时设置改动；该耗时仍属诊断路径，未推定业务窗口打开性能。
- 混合权限测试内遗留 ComputerUse 专属套件随功能退役；添加普通外部 SDK 工具的 deny 回归，无来源绕过权限。其余模型／工具权限套件通过。

已复核 `AGENTS.md`，最终静态 diff 检查通过。旧视觉／GPU／业务实窗收据保持所属源码；当前实窗交互与完整平台验收单独保留。
