# GPUI 会话首显：Pi 当前上下文先显示

> 本页为 `534bd0b` 所属快照。用户后续要求移除摘要展示，并批准同源轻索引先行；当前行为见[跳转条接续](gpui-early-history-rail.md)，下述旧收据保原范围。

用户已授权 #33：普通交互会话先显示 Pi 当前上下文，完整分支在后台补齐。用户已验收 Oneiron 顶栏白线，保持原 3003 下沿直边窄带 W 调整；本轮无新视觉改动。此前[顶栏与 Pi 对照](gpui-topbar-line-pi-open-comparison.md)的像素失败收据与[大会话切换](gpui-large-history-switch-performance.md)的旧性能收据各守原范围。

## Node 取源与传输

- Bridge 在同一 `SessionManager`、叶子和文件签名下固定 `getBranch()` 与 `buildContextEntries()`，只冻结容器，SDK 条目对象保持原样。`getBranch()` 供后台完整历史使用；首包按 Pi 的 `buildContextEntries()` 顺序，从末尾取单帧能装下的窗口。压缩后的 41 项合成场景通常可一包显示；无压缩的大分支可能只首显尾窗，余下由完整分支补齐。显示沿 SDK 返回的原条目，`context_edit` 算法仍归 SDK；原 SDK 打开、解析及成员扫描保留。
- Context 首包省去全分支指纹、索引与图片、文件差异派生；只在已装入的小尾窗内按真实调用／结果身份派生可用工具组。属于当前上下文的 `compaction`／`branch_summary` 带真实 `summary`，仍受 64 KiB 单字段额度约束，裁剪带回执；更早摘要保轻量标记。`custom_message`、私有 widget、ComputerUse 及原始推理继续沿原显示过滤，私有原字节留在 Node。
- 同一根 `session.history.page` 以冻结的 snapshot 与 source 接续。完整页 `limit:null` 按实际 UTF-8 JSON 编码字节装页，每行只作一次隐私投影与编码，管道复用 Reader 编码；旧 200 条试装和 96 KiB 跨行共享文本裁减退出完整传输。G1 单帧 1 MiB、输出排队 4 MiB、普通 28 槽加 4 个保留槽及单字段、节点、媒体预算保持。真实终块 write callback 成功才准复用基线；同源刷新仍按真实共享前缀复用，来源失配走完整刷新。

主要接线：`src/main/agent/agent-bridge.ts`、`src/host/native/conversation/history-{reader,encoding,transfer}.ts`、`src/host/agent-pipe.ts`。

## GPUI 采用与阅读

- 原 GPUI 后台执行器通过原 guardian 的 `HistoryReadPort` 异步续页，窗口只接一次 Context 和一次 Done（有预览时），续块省去逐次等待 25 ms pump。切换／关闭停止新续块，实际已发页继续等原回执；采用核真实 ticket、epoch、选择、精确来源及 live 归属。原 shutdown 及实际资源 owner 保持。
- 预览摘要按真实 Markdown 显示，仅作上下文摘要，无助手回复权限；当前阅读轮的真实 `userKey` 可筛选预览工具组。可在预览中恢复已有的真实用户锚点，缺失的旧锚点等完整分支；手势退休旧恢复意图。阅读 `source_total` 使用该冻结完整源的条目数，预览转完整时保持同一来源身份，保存仍等完整分支。滚动、定位和回底沿本地显示，省去翻页 RPC。
- 仅根传输最终原子采用完整缓存、索引、图片和未读进度；失败保预览与较新 live，状态抽屉提供明确重试。已有完整缓存时继续保留，刷新期间保持完整显示。有效且完整的 Resume `info` 复用 State 采用逻辑，省去重复 State RPC；已发 State 继续收原回执。首次 producer 绑定可并入当前历史链，真实 append 或实例替换仍刷新。

主要接线：`native/gpui/src/backend_chat/{history_transport,history_live,runtime_state}.rs`、`native/gpui/src/history_browser/complete.rs`、`native/gpui/src/reading_session.rs`。

## 终审补齐

- 续页本地拒绝及连接代际失配按该页 ticket 收口投影，预览继续保留；来源退休沿已有取消标志传到 guardian，分配 G1 ID 前再核。已提交页仍等实际回执。
- 用户图片、工具调用／结果、差异和摘要共用原遮蔽事实，保重复 ID 的歧义；遮蔽内容沿各回执通道一同省去。
- 动态证据挤占导致整行省略时，该次传输退出基线复用。未写出及普通失败保原基线；当前作用域的有损终块实际写出后退休旧基线资格，下一次明确读取重传正文。
- 同源预览升级保原锚点恢复 token；保存只采匹配完整根、前台修订及实际绘制的布局。Resume 的完整性沿原队列投影校验，缺项回退原 State 读取。

## 验证与同文件对照

收据目录：`/tmp/pion-pi-context.48zp3C/`。离线类型检查、Node 12 文件 371 项、Rust 库 305 项及应用 592 项通过；常规运行另有 14 项 ignored。显式合成 stdio 另通过 6 项：后台续传／取消／失败三项，guardian 私有页、侧栏切换及状态控件各一项；各自核实际匹配及正常退出。Release／Node 和 Debug 构建收据另列在该目录。早期编译及旧断言失败保留于原日志和 `pre-review/`，最终结果单列。

同一份 28,141,912 B、12,000 行 × 2,048 字符的临时 v3 JSONL，Node v26.14.0，每场景 3 次独立进程，文件缓存未清；表内新结果为中位数。压缩版本仅追加一个真实 compaction 条目，SDK 当前上下文为 40 条正文加一条摘要。

| 场景 | Bridge＋Reader 首 Context／完整 ms | G1 父子管道首 Context／完整 ms |
|---|---:|---:|
| 未压缩冷读 | 58.37／235.81 | 59.38／296.30 |
| 未压缩，同文件新选择 | 4.31／157.54 | 4.37／197.15 |
| 压缩冷读 | 47.99／185.61 | 48.15／263.74 |

- 未压缩的首 Context 取 467 行尾窗，1,047,851 B；压缩版本为完整 41 项，90,494 B。随后各以 26 个物理块补完整分支；原方案是 120 块并做 119 次超额试装。每次完整传输逐字核实 12,000 条正文、24,576,000 字符，原跨行预算下仅 5,760 条保全 2,048 字符的结果退出当前实现。
- 未压缩 G1 热读无基线的完整传输为 144.50 ms，已发布基线命中为 0.81 ms；压缩版本分别为 130.36／0.72 ms。末块基线均观察生产管道的实际 write callback，6 个管道子进程均完成 stopped、双 EOF 和零码退出。
- 原同文件冷读完整准备为 498.8–506.6 ms、G1 完整传输为 772.5–790.1 ms。新未压缩 G1 冷读三次范围为首 Context 53.42–62.14 ms、完整 279.15–306.95 ms。旧约 43 ms 和新约 53 ms 均属 SDK 阶段，后者含重复构造上下文的独立观测步骤；这组 SDK 数值未覆盖 Pi TUI。

脚本与固定输入清单：`bench.dEUmm9Ul/run.sh`；最终测量：`bench.dEUmm9Ul/final.RNEFIwdY/{raw.jsonl,summary.json,build-receipt.json}`。范围覆盖 SDK、真实 Bridge／Reader、生产 G1 编解码及 Node 测量端；Rust 合成 stdio 验证异步接续和实际收尾，真实 GPUI 点击到绘制／呈现另验。原 pump 下界和 Node 数据分别记账。

原编辑器、草稿、IME、媒体、权限、私有数据、GPU 和画质保持；业务零自动重发。本轮未启动业务 GUI、读写真实资料或操作认证／模型。实际会话打开、切换、阅读定位、点击到绘制／呈现及原事故仍待实窗验收；GPU、FPS、G4–G7 保原独立验收门。
