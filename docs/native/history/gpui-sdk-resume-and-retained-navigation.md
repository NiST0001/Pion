# SDK 恢复巨行与保留正文导航

接续 `6851d0f7`。用户再次反馈 ComputerUse 大会话需几十秒、上滚失效、跳转条迟到或禁点。本轮补查此前副本 CPU／G1 回放跳过的 SDK 子进程 stdio，并经明确授权重启实际 GPUI 业务窗口复验。当前实现与本记录覆盖分域初稿中的待接事项；此前收据保持各自快照范围。

## 已确认并修复

### 1. 为一个模式传回整棵树

`prepareNativeConversation()` 原先通过 `client.getEntries()` 查找模式 marker，SDK 把全部原始 entries 编为单行 JSON。其 LF reader 每收到一块 stdout 都拼接累计字符串、从头扫描，巨行呈接近平方增长；后方小 State 同受阻塞。此前 G1 分片优化处理另一段链路，未覆盖此处。

真实 SDK RpcClient＋纯合成 peer：244 MiB 响应首次测得完整排空 175.508 秒，两请求在 SDK 原有 30 秒 timer 拒绝；另次基线约 122 秒。生产工厂换增量 reader 后同尺寸约 0.44–0.60 秒，命令与 State 均成功。计时范围限合成 stdio；未将它写成真实会话窗口耗时。

- `src/host/jsonl-reader.ts` 仅扫描新 chunk，完整记录才组装／解码，保 UTF-8、CRLF、LF-only、EOF 与 detach。
- `agent-runtime.ts` 在 SDK 同步安装 reader 时接管该实例 reader port，早于第一次 await／任何半行消费；保原 Child、命令、pending、第四 pipe、stop 与计时器。SDK 安装文件保持原样。
- **模式专用整树 RPC 已删除。** 第一方 compiled Plan factory 在实际 restore／工具应用后，经私有 callback 和既有 FD3 发布窄模式事实；Bridge 采用实际 client pipe、cwd 和 State session ID/path。
- 第一方路径由原组合入口显式注入，只替换本次列出的同一 CLI 实例。无 basename／生成内容回读、额外 capability 目录证明、默认 Build 或新握手。普通 CLI 与未列该实例的 worker 保原行为。
- tree／reload／shutdown 沿原 epoch 更新或退休事实。工具失败保原显式子集，明确重选完成原应用／必要保存后才发布；显示发布失败继续保实际工具操作语义。缺事实保持 unknown，无自动 prompt、模式写或消息重放。

`42742fa5` 已有模式整树观察；本轮未将其归为 103 清理新加入的检查。旧 Electron／更早版本的整窗冷启动尚缺同条件对照。此前 1.77 秒仅为 Node history CPU，遗漏 SDK 传输瓶颈；其范围现已纠正。

### 2. 读取失败进一步禁掉旧正文的本地阅读

源失效退休 `index_ticket()` 后，保留的 index 被强制标为 `SourcePending + busy`；普通 Full 失败释放了真实 pending，却长期留下轨道禁点。

现以 `navigation_index_ticket/index` 复用同一已显示分支的原接受 root，仅供本地导航；读取和持久阅读保存继续使用原来源资格。已显示目标按真实 SDK 用户 ID 定位；缺正文目标保最后明确意图，待实际 Full 采用后按真实用户／root 接续。临时失焦、隐藏或输入暂停保意图，真实 selection／gesture／scope 变化退休；无额外读取、假票据或自动业务重试。

### 3. Full 关联层仍残留 2048 字节门

`history_browser/complete.rs::association_entry` 会丢弃大 `_pionToolOutput`。已移除该长度条件，保原字符串类型和关联语义。86,016 字节回归及三项实际 G1 stdio 保真回归先红后绿。完整输出的复制成本真实承担，未借裁减换速度。

## 实际业务窗口收据

用户分别批准当前窗观察／滚动／跳转、临时浮动以及正常重启至新构件；重启沿原 SDK 配置、扩展／MCP 和已有凭据生命周期，未派发聊天或主动模型调用。

- 原目标 PID `1978610`、Niri `38`，核 cwd／exe 后仅发正常 WM close。原 launcher、GPUI、Node 和实际子孙进程约 1.71 秒后均结束；未强杀。
- 首次私有 `/tmp` 原始构件缺最近的 `node_modules`，业务 owner 提前结束；该窗口正常关闭后改用已有标准开发启动器。未安装依赖，未将这个阶段计入成功验收。
- 有效新窗：GPUI `2291289`、Niri `40`、业务 sidecar `2291372`，工作树与原 profile／Pi 根保持。实际 Rust 二进制 SHA-256 `90d72fc8c8041a8d01fd87c5bdf1d4a5e85e958f277ccee9025a6e15072c8c98`。
- 在新实例搜索并单次选择原 ComputerUse 会话。外部单调时钟采样：选择调用开始后 1001 ms 的可访问树尚无第 663 条标记，**1253 ms 已观察到完整 663 用户索引的末条标记**。这是 GUI 可访问树的观察区间，含工具开销；全量 Full、精确像素首现和整体 FPS 未用该数代替。
- 新 SDK child `2305423` 已读取约 269.7 MB 字符，累计写出约 290.6 KB；与源码删除整树模式回传相符。原 child 累计写出约 515.1 MB，但两者存活期不同，此处仅作链路佐证。
- 真实窗口显示「构建模式（当前）」及原模型／思考等级。轨道向上滚动 50 格后出现 574–613；明确点击 **608／663** 的真实标记，tooltip 与正文均定位到所属历史用户。正文继续上滚 30 格，已显示更早的历史内容，截图核验通过。
- 完成后恢复平铺、原列位置与 2274×1382 尺寸，结束 GUI 控制 session 并归还原焦点；新窗口继续保留。测试只在搜索框输入文字，阅读位置沿应用原逻辑保存。

Cua 0.73.0／Niri。平铺捕获先因几何归属拒绝；经授权浮动后取有效单窗图，再按图中坐标操作。超时失效的截图上下文与首次参数错误均拒绝输入，重新观察后才操作。一次碰到纯分隔线的点击未计跳转成功。私有截图含历史正文，未加入仓库或公开附件。

这覆盖当前大会话一次新进程加载、模式恢复、轨道与正文阅读；旧现场最初触发包、长期切换／失焦、完整 IME 与平台矩阵仍归任务 #10 的稳定性验收。

## 集中验证

复用已有离线缓存，源码最终快照：

- Node：首批 7 文件 120 项，随后相关 4 文件 92 项，共 11 文件 212 个独立用例通过；先前精确过滤的 FD3 2 项包含在后者内。Node／测试类型检查通过。
- Rust：HistoryBrowser 40、导航 13、真实 Root headless 2、实际 stdio pipeline 3，共 58 项通过。Root 的私有 Wayland probe 1 项保 ignored；首次错用模块名的 0 项筛选未计成功。
- 真实 SDK 1.4 的纯 loader／runner 验证唯一 inline 来源、manager 对象、restore/tree/reload；工具集与 model registry 为 stub。开发／生产 esbuild 生成的 CLI 源独立加载通过。未借这些用例宣称真实 Plan 写入或模型执行验收。
- 三项完整 stdio pipeline 最终 Full 约 814／780／2427 ms，最大前台采用约 0.04 ms；最大用例约 272.3 MB。合成数据与真实窗口分账。
- 生产工厂 `--host 64 244` 再验通过；Rust 默认 offline/locked build、Node 开发构建与实际标准开发启动通过。无新依赖、安装、发布或推送。
- 扩大检查中的六个旧失败在隔离 HEAD `6851d0f7` 和当前副本同样复现。随后将旧帧限／301 分钟／ComputerUse／模型预读／legacy closeUnknown 断言同步到已批准的当前契约，四文件 92 项全过；原 mode fact、deny／epoch、实际 pending 和迟到覆盖保持。详见 `legacy-test-baseline.md`，全仓其余测试保未验。

日志与私有 GUI 收据：`/tmp/pion-history-runtime-final.OJ7VPp/`。分域依据：`docs/native/audits/session-load-lock/` 的 runtime-resume、narrow-mode、retained-rail、large-tool-preview、full-pipeline 及 legacy-test-baseline 记录。旧 Node 副本性能数据见[此前记录](gpui-session-load-performance-recovery.md)。
