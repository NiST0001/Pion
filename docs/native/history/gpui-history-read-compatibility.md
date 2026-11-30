# GPUI 历史读取兼容修复

范围：用户反馈日常会话历史读取失败；历史修复及临时数据验证，未读取用户实际会话，具体实例原始触发点尚未取证。

## 当前源码追加

后续收敛见[日常行为对齐](gpui-daily-behavior-parity.md)。普通交互历史复用原 `AgentBridge.resolveListedSession` / `openCurrentSessionManager`、SDK `SessionManager.open` 及既有缓存；旧 SDK 格式与迁移沿原 SDK，v1 沿此路径读取。Node 私有快照保留原始 SDK 数据；`NativeHistoryReader` 负责 GPUI 历史、索引及私有预览投影。普通交互绕过迁移新增的 procfs、nofollow、bucket/header、整树解析校验及并发拒绝；显式只读／诊断保留 v2/v3 只读适配，SDK open 写盘路径保持关闭。G1 单帧与显示载荷预算保持。

已确认的接线缺陷为 Rust 验证器缺少索引 `cursor` / `limit` 与刷新锚点字段，现已补齐；`sourceInvalidated` 沿 fresh-anchor 刷新处理，无须按缺失 revision 的普通页面解析。此源码结论未诊断用户实际会话文件。

### 用户批准的新方案：完整历史快照

旧 main 默认读取最近 160 条；当前按用户选择改为完整选中分支缓存、可见窗口布局。完整历史通过原 `session.history.page` 方法传输，首次请求 `transfer: {snapshotId: null, offset: 0, baseRevision}`，续传携同一 `{snapshotId, offset, baseRevision}` 和所属 revision。响应 `transfer` 七字段为 `snapshotId`、`baseRevision`、`prefix`、`offset`、`next`、`total`、`done`。Node 通过原 Bridge／SDK 取得并固定一次源快照，后续块复用该快照；原始源数据留在 Node。G1 按实际单帧预算自动分块，Root 沿原 wire ticket、未读与媒体接线自动续传；滚动无历史 RPC。

Rust 暂存续传块，完成后原子接纳完整缓存及全量索引。刷新以旧 revision 和指纹保留公共前缀，只传变化后缀，并回退至受影响用户轮次，一并替换工具组、文件改动卡与轮末凭证。指纹覆盖真实 SDK ID、源内容、工具关联与时间状态，区分时间凭证缺省、`undefined` 与显式 `null`；比较指纹仅供失效判断，SDK 身份与时间沿原源。完整集合无新增条数／总字节截断；实际 G1 单帧、单条显示、隐私投影及预览资源保护继续保留。

界面以实测行高和上下占位虚拟化，复用稳定 `ScrollHandle`、原 Composer Entity 与 IME；跳转、回底和阅读恢复均定位本地完整缓存。普通刷新继续显示已接纳正文与轮次卡片，完成后按真实锚点持位接纳。

本轮仅源码、回归编写与静态 diff 核对，未执行测试、类型检查、构建、实际 UI／GPU／性能、源格式／codec 或平台运行验证。下述 110 项定向回归及 Rust/Node 构件保持原收据，仅覆盖当时历史兼容修复；完整历史新方案与后续十三项日常行为修正各自待运行验收，#128／#130 继续待办。

## 历史兼容修复（冻结快照，读取路径已由上述当前源码分流）

- 合法 SDK 根符号链接解析到实际根，响应仍沿原登记路径。
- 目录复核仅比较身份和类型，正常新建会话造成的目录时间变化保持可读。
- 同一文件读取期间追加数据时最多重新读取三次；普通取消、暂时失读及源变动仅作废当前快照，保留后续读取资格。
- 正常消息与元数据追加造成的 revision 变化返回 typed `sourceInvalidated`。前端保留当前页，按实际测量的 SDK 行取得新分支页面并保持偏移；无可见锚点时单次读取最新页。真实失败或锚点消失结束自动刷新，原页保留。
- 保留未变源解析、时间与工具索引缓存，以及原 owner/pending/实际 FD close 生命周期；无历史文件写入或 SDK open 修复。
- 会话按钮与选中玻璃共用左右边界：从光环左侧少量余量至侧栏右缘内 10 logical px，标题重新包含在点击范围内。

## 历史修复验证（110 项）

当时用户明确授权离线构建及临时目录定向回归；无 GUI、账户、提供商请求或真实配置访问。

- Node `native-history-reader.test.ts`、`native-history-protocol.test.ts`：74 项通过。
- Rust `--lib history_browser::tests`：17 项通过。
- Rust `--bin pion-native-dev backend_chat::tests`：16 项通过。
- Rust `measured_row::tests` 及 `selected_glass::tests`：3 项通过。
- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev` 通过，保留 4 条已有未使用代码警告。
- 原 `buildNativeNode` 三入口构建通过，独立阶段为 `out/.pion-native-build-history-fix-OrV8SU`，未启动构件。
- 编译测试目标时修正 `p4_tasks_tests.rs` 两处旧调用缺失 selection 参数；原生产接口保持。

## 边界

定向回归使用合成文件与模块 fixture，覆盖根符号链接、追加与版本失效、读取取消、恢复、锚点持位和几何边界；尚无用户实际会话或窗口收据。旧全量构件、GPU 与业务验证各守原快照，仅读取批准范围内的源文件与构建缓存。此次未提交或推送。
