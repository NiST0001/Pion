# 原生开发与迁移文档

## 当前入口

- [GPUI 切换台账](gpui-transition-ledger.md)：当前入口、旧桌面功能取舍与验收门。
- [开发说明](../development.md#光追开发窗口linux-wayland)：`./dev.sh` 启动 GPUI 窗口，共享光追 renderer；`npm run build` 只准备原生开发目标及 Node 服务。
- [原生模块导航](../../native/README.md) · [GPUI 源码组织](../../native/gpui/README.md#当前源码组织)
- [光追说明](../../native/raytrace/README.md)：背景光栅、玻璃局部光追及同 surface F12 面板。
- [本地输入框接线](gpui-glass-composer.md)：现成 GPUI 输入组件、可复用光追玻璃底板与同帧合成。
- [背景迭代记录](../gpui-ui-background-reset.md)：图形实现与所属快照收据。
- [结构与复用收敛](history/gpui-structure-reuse-cleanup.md)：目录旧链清理、共享接线、历史布局拆分及定向验证。
- [工作树代码审查](audits/workspace-code-review.md)：优化进展、验证范围及清理前基线。
- [开发约定](../../AGENTS.md)与当前源码给出最新状态。日常启动连接 Node 业务 sidecar；仅显式诊断预览使用本地草稿、保持业务关闭。

## 迁移和验收

- [迁移计划](migration/gpui-migration-plan.md)：P0–P7 阶段历史与计划，界面描述和收据限各自快照。
- [P4 工作台与证据](history/gpui-p4-business-workbench.md)、[G4 固定矩阵](migration/gpui-p4-final-matrix.md)：业务实现与剩余联合验收。
- [P7 交付和 G7](migration/gpui-p7-delivery.md)：交付工具与独立验收门；G4–G7、实际平台及发行各自跟踪。
- [阶段历史与收据](history/)：原阶段事实和验证资格按所属快照保留。
- [许可跟踪](licenses/gpui-license-closure.md)：素材、依赖及发行许可独立于阶段验收；历史许可证据见同目录。

历史记录中的命令、输出与日志路径保留当时事实；当前开发操作以开发说明和源码为准。历史构件及 GUI 收据只覆盖各自源码快照。
