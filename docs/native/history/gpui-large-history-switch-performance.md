# 大会话切换与打开

## 范围

用户反馈：打开超大会话，在读取期间切到另一会话，稍后整个界面失去响应。此快照修整线程阻塞、旧传输收口、跨会话输入／导航、管道预算及关闭路径，并优化普通交互入口的历史准备。原事故缺少现场堆栈；以下实现、隔离回归与合成耗时归此快照。

保留完整分支原子发布、真实 SDK／权限／信任、实际在途请求与资源 owner、草稿／媒体／IME、阅读锚点及原显示预算。此快照保持原顶栏光学；后续用户已验收下沿白线的窄带 W 调整。

## 历史与窗口线程

- 目录预留和普通切换即时退休旧显示／续块，原 wire 请求等自己的真实回包。旧回包及大暂存的最终析构交已有 GPUI 后台执行器。
- 分块投影、终块关联／索引、结构性 live 合并及大对象释放复用同一执行器。输入快照共用冻结数据；完成时核当前 scope、选择修订、磁盘根与 live 版本，当前结果一次采用。并发文本增量只补实际变化行，保真实 render key。
- 窗口前台保已发布正文的独占 Vec，后台结构合并沿独立发布快照，避免文本增量触发整支 COW。过期结构结果退出采用，旧发布数据交后台释放。
- 已加载 A 的完整刷新在 worker 阶段或块间被目录 B 打断时保刷新意图；B 明确未派发后，A 沿原启动链发新历史根并恢复索引。空闲缓存无额外刷新，已调用业务无自动重发。
- 首次历史读取中途遇到 runtime／来源变化时，原冻结传输仍按其归属收口；失败进入原重试路径。完整分支读取保所属根 ticket，子块与后台完成共用阅读位置护栏；纯阅读手势只退休旧定位意图。
- 零后缀重选保正文、完整索引及已解码用户／工具图片。源变化依旧核完整冻结分支，滚动和导航仍使用本地完整索引。
- 管道和 worker 复用原合并历史唤醒通道。既有宿主 pump 的提前轮询预算覆盖 wire／worker 配对，原 25 ms 公平调度保持，无新增线程或 timer。

主要接线：`native/gpui/src/backend_chat.rs`、`backend_chat/history_live.rs`、`history_browser.rs`、`history_browser/complete.rs`、`backend_workspace/history.rs`、`backend_workspace.rs`、`glass_window/startup.rs`、`read_only_owner.rs`。

## 输入与选择

- 普通模型／命令 RPC 和停驻 journal 保各自 owner，退出纯导航的全局选择屏障；真实历史写事务和共享 SDK mutation 沿原生命周期。
- 草稿首读期间可继续打字。恢复仍核原空稿、编辑版本、媒体与实际 IME，冲突保盘上原稿；真实事务冻结仅归所属 route／EditorSlot／Entity，B 沿自己的状态呈现。
- 导航只核当前呈现输入的 preedit，停驻编辑器退出其他会话的输入门。目录待选与后端已采用 route 分开，Root 保原已采用编辑 Entity，避免提前绑定目的地后再退回。
- 侧栏保最后一次实际点击目标。等价刷新和部分失读保行资格，真实删除或身份替换退休；显式只读目录缺少 legacy route 时保当前来源。

## Node 准备与传输

- 原 Bridge／SDK 打开路径保持。已核私有 SDK 成员快照共享条目，省去整树深拷贝；未知注入源仍用防御性 clone。SDK 对象保持原样。
- 分支扫描、轮末时间、工具关联、live 证据和指纹共用派生结果；生成器按批让出事件循环。缩块重试继续复用同一冻结窗口。
- 热读只有一次异步 stat，同路径并发共享当前在途观察和已打开 manager。缓存沿 pre-open 观察：SDK 迁移或另一 runtime 在同步解析期间写文件，下一次正常读取接纳变化，避免把较晚文件戳误记给旧解析结果。SDK 原有同步磁盘解析仍保留。
- 连接／文档／选择 guard 在 SDK 打开前、异步边界及发布时重核；同一选择跨块复用 guard 身份，避免每块累计一个等价发布见证。
- 旧续块先核目标、snapshot、offset 和 revision，A 的迟到续块退出自身请求，B 的传输／基线保持。末块实际 write callback 成功后才准基线复用。
- 逻辑选择、effect 接管及文档关闭释放 Reader 失去来源的 SDK 快照、派生索引、完整基线和传输槽；原 Promise 继续实际收口。等价选择和有效同源基线保持。删除／迁移源文件成功后，Bridge 按路径清 manager、签名、会员快照及迟到 stat 的缓存资格，删除 A 保 B。
- 普通读编码／输出预算失败回同 ID 小失败帧，保连接。单帧 1 MiB、总排队 4 MiB、普通 28／总 32 请求槽和审批保留保持；排队读可原位降级，FIFO 和真实 write callback 结算保持。
- 关闭先封住新解析入口，已解析且仍等失败回执槽的请求加入实际写出屏障，再发 `stopped`；随后等输出 finish。关闭时继续 drain 原始输入，保真实 EOF。

主要接线：`src/main/agent/agent-bridge.ts`、`src/host/agent-service.ts`、`src/host/agent-pipe.ts`、`src/host/native/conversation/history-{reader,branch,transfer,work,live-evidence,file-changes}.ts`。

## GPU、视频与文件选择器收尾

显式关闭与 GPU 故障在 GPUI 有限 quit 阶段之前，共用原 owner 异步等待 GPU、视频及 picker 原 Future。已知完成未知时省去同步设备等待；普通等待也退出窗口线程。真实未知继续持原 App／窗口／设备和请求，窗口线程的永久 `park()` 退出，无假完成、泄漏式脱主、后台永久 park 或自动重试。一次关闭意图退休窗口输入，实际收口后退出。外部强制终止保持原平台边界，旧未知 GPU owner 的历史记录保持。

## 集中验证与合成耗时

收据：`/tmp/pion-large-switch.zo09Zr/`。`final-complete.json` 的七个最终作业均成功；完整 Rust 另记 `rust-final.log`，复用前已核 Rust 输入未变。历史失败轮次保留于 `round1/`、`round2/`、`pre-review/` 和 `late-review/`，其中最后一次失败是测试 fixture 的私有字段交叉类型，已修复后重验。

- Node／测试类型检查通过；10 个定向 Node 文件 344 项通过。
- Rust library 298 项、bin 579 项通过，普通模式合计忽略 10 项；另显式运行目录切换与状态控件两个合成 stdio 用例，各确认命中 1 项并通过。
- GPUI Release／Node 构建及离线 Debug 构建通过。无 GUI 启动。
- 12,000 条内存 SDK fixture，串行 benchmark，单位 ms：

  | 工序 | 均值 | RME | 样本 |
  | --- | ---: | ---: | ---: |
  | 首块，可信 SDK 成员共享 | 39.1654 | ±1.41% | 13 |
  | 首块，同实现深拷贝对照 | 59.7192 | ±3.43% | 10 |
  | 完整分支投影 | 455.06 | ±2.49% | 10 |
  | 完整预热加 10 次未变刷新 | 454.12 | ±1.77% | 10 |

首块对照仅隔离整树深拷贝成本；两项完整分支工序范围不同，预热项的单次复读延迟另行测量。统计覆盖 Reader 内存投影和预算处理；磁盘／SDK 原始解析、真实 IPC write、Rust 接纳、排版及 GPU 呈现各守实测边界。该收据保合成范围，实际打开耗时待实窗验收。

最终 GPUI 构件 SHA-256：

- Debug：`672e820bc40564a86b431bd31f514d8f5396e8a1c86aab13ca9e09a83c9fefd1`
- Release：`208c70b30fe98b950ffe14447a937adeb8c38e812268f73a69935c85b26562b0`

## 后续 Pi 同文件对照

用户反馈实际会话仍慢后，新增同一合成 JSONL 的 SDK／真 Bridge Reader／实际 G1 父子管道对照。结果确认：上节内存 fixture 只覆盖部分准备；全分支原子首屏、每块 UI 往返及固定 pump、重复显示投影占明显开销。另发现帧共享 96 KiB 文本额度会裁减普通多条正文，完整条目覆盖与原文保真须分开记账。三版 Pi 首屏均使用压缩感知 `buildContextEntries`，与当时 Pion 全分支历史的输入量不同。阶段数据与顶栏像素收据见[同文件对照](gpui-topbar-line-pi-open-comparison.md)。用户随后授权 #33，当前源码采用 [Pi 当前上下文首显、后台补完整分支](gpui-pi-context-first-history.md)，窗口 pump 继续服务其他既有路径。

## 验证边界

只使用现有离线缓存、临时 fixture、合成 stdio 与 headless 回归。真实资料／profile、业务 GUI、原事故进程、认证、模型／费用均未操作。构建和合成数据耗时仅覆盖对应源码与工序，实际窗口打开、切换延迟及原事故验收仍待用户启动。完整 R/W、FPS、IME／平台和发行许可沿原独立验收项。
