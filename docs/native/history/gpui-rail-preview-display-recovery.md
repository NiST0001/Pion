# 跳转预览与显示恢复

## 问题与证据边界

用户截图显示跳转条 hover 详情被正文混层。另有失活现象：顶栏仍可切换、编辑器仍可打字，会话左／右键失效，跳转条消失。

源码已确认：Node 普通显示投影或输出预算失败曾退休整条连接，Rust 进入 Failed 后失去相关交互。这条链与上述症状吻合；原事故触发包及 fault 尚缺现场收据，唯一根因仍待实际核实。

## 当前源码契约

### 跳转详情

- Rail 详情沿独立同帧 `OverlayGlass`，深度 0.62、Popup 源 band 4。
- deferred 自字排在 Root `popupEnd` 与 Composer 锐利前景之后；弹层覆盖、隐藏及换所属即时退休。
- Bubble Base／Raised、60 logical px 导航槽、完整索引与分隔线保持。

### RPC 与事件预算

- 所有 RPC 普通投影失败和普通输出拥塞局部返回 `failedFrame`，保连接。`resume`／`start`／`send` 的 `info.liveState` 使用 metadata-only fallback，保真实 phase、target、nativeControls，同修订后续仍可 hydrate。
- 原 SDK 请求只调用一次，零变更自动重发。
- 可重建事件失效域为：1 当前会话／State，2 permissions cache，4 questions cache，8 auth cache。512 B 提示预留计入原 4 MiB 预算，先准入再分配 sequence；最多保一个在写 hint 及合并后继 dirty。
- 关键不可替代事件优先从尚未写出的普通事件回收预算：在原 sequence 位置替换失效 hint，保 sequence 连续，关键 payload 保留。
- 原生转发移除未消费的 AgentTree／RunCheckpoint／RunTelemetry；Store 和 AgentEvent 完整保留。

### 恢复与归属

State／权限／提问／Auth 各保真实 pending 单槽及 `dirty_again`，沿原 epoch、source、receipt、version 和期限缓存恢复。失败无自忙循环或 SourceReady 长期锁；已有正文及 rail 保留，history 以实测 anchor 刷新持位。

旧全局 Unread／running 等额外 snapshot 提示仅覆盖当前显示恢复；后续正常 push 与原目录读取保持，后台全目录恢复沿原路径。权限、信任、真实 IO、协议及关键不可恢复交付继续由原 owner 守住。

## 验证分层

已收到的限定收据：

- 子任务：Popup 布局 8 项、State／Auth 5 项、Workspace 恢复 13 项通过。
- 父任务：真实 headless preview 绘制顺序测试通过；同设备 GPUI 实际 Popup 重放／guide GPU 组件 1 项通过。范围限相应组件，参考图与实际业务窗口像素仍待验。
- Node 旧 service fixtures 已按正确 `onInvoked` 与只读方法 10 修正，相关 19 项通过；该项归测试夹具修正。

集中收据：Node 四份管道／服务／事件压力回归 110 项及 Node／test 类型检查通过；Rust recovery 批次 13 项、rail 批次 11 项、预览实际绘制顺序、历史 invalidation 批次 5 项及严格提示 schema／序号检查通过。批次有既有回归及交集，各按所属范围记账。默认离线 Rust 开发二进制与 Node 开发／生产两套实际构件通过。日志集中在 `/tmp/pion-rail-owner-{node,types,rust,build,node-build}.log`、`/tmp/pion-rail-wire-hints.log`、`/tmp/pion-rail-popup-{scene,gpu}.log`。

隔离诊断预览已更新，核当前工作树、PID／父进程、实际 executable SHA-256 与 Niri 窗口归属，提交 1714×1382 首帧；临时偏好内容保持。所属记录在 `/tmp/pion-rail-owner-preview-lIDd35/`。此前登记的设置预览进程及窗口已不存在，本轮未关闭其他实例。诊断首帧仅核启动链路，hover 实际观感及业务稳定性仍待实际验收。

静态 diff 检查通过。原业务窗口、真实 profile、真实 SDK 会话／Auth、provider、收费及原始日志均未操作。用户实际验收继续由独立 Task 10 跟踪；源码实现、限定验证与业务实窗验收分别记账。
