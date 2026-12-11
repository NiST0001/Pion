# 会话目录流与打开链路收敛

## 范围与接续

任务 #8 继续同一列表／打开目标，以当前工作树源码为准。此前 [SDK 恢复与本地导航](gpui-sdk-resume-and-retained-navigation.md) 的源码及窗口收据保原 snapshot；独立验收 #10／#7／#12／#13 继续保留。本页记录本轮变化、集中离线验证和预览首帧。大会话实窗交互另记，旧窗口时延保原快照。

原权限、trust／policy、实际 SDK mutation、owner／选择归属、IME、完整历史、真实资源收口与 G1 物理单帧 1 MiB 保持。普通错误按当次结束，零自动重发；新增历史回归的先前超时本次未复现，沿原 timer 验证通过，无新增 fallback。

## Discovery 与列表元数据

- `SessionDiscovery` 的 list／stream 共享实际扫描，晚订阅从该次已就绪行回放；调用者退休仅停止结果消费，原扫描和实际文件 close 由 drain 等待。已收口缓存容量仅作淘汰提示，扫描无软件容量拒绝。
- warm 文件以一次路径 stat 命中，变化文件沿普通 open／read／close。选择性 `MetadataLine` 跳过巨工具／图片内容，预览沿原 120 Unicode scalar；巨 text 只 decode 可见 prefix，后续隐藏 content 块直接 skip。巨物理行沿分片线性组装，省去全行 JSON 对象解码。
- 实际扫描仍到 EOF，保后续 `session_info` 名称及清除、全部 message 计数、活动时间。`MetadataTokens` 同次消费 assistant／toolResult／usage／compaction／branch_summary 五类用量，保真实 entry／event 去重及未知；完整 EOF 才采用统计。
- `SessionTokenCache` 及列表二次 Token 补齐 queue 删除，列表与排序直接复用该次扫描元数据；旧四目录／四读取槽及文件 32 MiB／单行 1 MiB／10 万项软件门退出，完整账本独立。
- 部分扫描先发布健康文件和可用旧行，最后向本 branch 报错；list 保健康结果。整次失读保原显示事实及错误，其余来源继续。

## 项目快照、Git 与目录传输

- ProjectStore 每次 list／listGrouped 捕获一次已提交 snapshot，读取独立于尚未发布的写；省去 Git 中途写队列变化后的整表重扫。独立 cwd 直接并行，同 cwd 只共享实际在途查询，固定四 worker 退出；原原子发布、坏读保源和 shutdown 等实际写继续。
- 分组按同次实际 worktree registry，结果随该代 catalog 传递复用，省去第二轮 registry、rev-parse 与重复 preflight。目录仍按真实归属分组后发布项目头。
- `canonicalProjectCwd` 改用 `runGitBuffer`，退出此调用的 legacy 4 MiB 输出门。共享 `git/process` 移除默认 45 秒及 32 MiB 输出门；明确 deadline 仍沿原 signal 请求并等待真实 child／stdio close。此范围限 canonical 调用与共享 process，generic legacy `main/git.runGit` 的其余调用保持各自实现。
- catalog 多来源并行、ready 公平合并，慢源独立；页按实际 G1 JSON 编码字节装载。同步 cached rows 的 3000 行回归由 3002 页收敛为 2 页，属于合成传输收据。
- Node cursor 保末次实际 publication、generation／offset 和 scan next 归属；退休拒新请求，原 next／return／finally 及发现扫描经 drain 实际收口。普通 source 错误只标所属来源，原 Git／FS 未完资源归原服务。
- Rust 删除 512 项／4096 字符与重复 DTO 门，逐页采用并沿 HistoryWake 接续。dirty journal 与 Rc 复用原目录及树投影，仅新 cwd 读取 organizer；读取独立于窗口 active 和固定四次 wake 预算。真实 ticket／generation／offset、目标身份及迟到采用门继续。跨代同 cwd 的工作树改属复用原 branch／session，移动旧新项目索引并发布 reconcile；真实 Reader → G1 → Tree 回归核三代归属往返、折展、稳定 Rc、ID 替换和删除，省去合法新拓扑反复整页失败。

## SDK 快照与打开

- Context 捕获一次 `getEntries()`，沿原 SDK `buildContextEntries()`／`getBranch()` 保同次成员、分支及压缩语义。
- cached→current 沿成功正常 SDK open 后一次 stat 登记复用实际 manager；warm freshness 与真实来源变化继续沿原路径处理。
- 首次 Full 与续包省去预先 raw hash，真正新 baseline 的比较延迟到需要时。仅原最后 written 才准复用基线，正文、工具依赖、轮末时钟、图片隐私及完整历史保持。
- 精确 Row click 直接交原选择流程，省去等待旧 State 或 cached `mode.get`。trust／policy、实际 SDK mutation、owner／选择事务与 IME 保原门，模式仍采用真实 SDK 回执。

## 本轮集中验证

最终日志目录：`/tmp/pion-list-final.drwKIl`。

- Node：16 files，317 pass、1 原有 skip。
- Rust：64 个独立用例通过。14 runtime、44 catalog、3 mounted 与显式隔离 G1→Tree 用例合计 62；实窗发现焦点重复否决后，再执行 Root post-hit 回归及原隔离 G1 选择／交接夹具，各 1 项通过。后一夹具覆盖 inactive／hidden、显示暂停、实际 Select、最后目标及迟到 ACK；仅私有 Wayland probe 继续待验。
- Node 类型检查、测试类型检查及离线 default build 通过。

Node／测试类型检查、离线 default build、标准开发启动器 Node 构建和预览首帧均已通过。旧报告中的独立数量、耗时和先前窗口数据各归其 snapshot。

首次中央验证曾在新 `/tmp` fixture 执行 Git init／commit／worktree add，existing repo 保持原样；随后 `host-project-catalog` fixture 改为纯 mock，最终 16 files 执行零 Git 写。真实 Git 行为另行验收。

## 实窗发现并修复的焦点重复否决

首个业务预览 PID 441760／Niri 77 已显示真实列表，搜索 ComputerUse 成功。随后点击明确的 Pion → main → ComputerUse；Root 确已收到点击，但下一帧窗口失焦，`request_sidebar_session`／`sidebar_editor` 的重复 exposed／active／visible 判定返回「当前界面暂不可操作，未切换会话。原草稿已保留。」旧两用户正文仍在，SDK 恢复尚未开始。该次 `open-timing.json` 属 UI 拒绝样本，保留为失败依据，未计为历史加载耗时。

Root 现在将原 post-hit 请求按实际结构状态交给 Workspace；显示／光效资格继续独立。Workspace 省去已接纳意图的临时 active／visible 否决，原 pending 在结构遮挡／IME 暂停时继续持有，待原条件清除后接续一次；真正 source／target／选择消失和 owner 退休仍沿原收口。保原权限、trust、真实写入槽与 marked text。并行调用曾被取消，已落盘片段由主代理挂接并修正测试后本地验证，未重复发起远端批次。Root post-hit 与实际隔离 G1 交接两项通过，默认构建再过。

## 当前业务窗口收据

用户再次批准本轮短暂置前测试并结束还原。旧业务预览以正常 WM close 结束，已捕获 launcher／GPUI／两 Node PID 全部退出，约 605 ms，零强杀；其他诊断窗口保持原样。标准开发启动器重新构建 Node 开发构件并启动新窗，沿原 profile／Pi 根与既有 SDK 配置。

- 当前 launcher 548916、GPUI 549005、Niri 84，业务 Node 549543；开发构件 `out/.pion-native-build-lsNTRq/main/agent-sidecar.mjs`。
- 实际二进制 SHA-256：`b04ee803f513a4f00499ecccbef0a34e3302496a559f0c359cd40ff0641ea677`。
- 测试临时浮动为 1200×1000，规避 Niri 边缘／动画期的无效捕获。列表刷新操作后搜索保留唯一 Pion/main ComputerUse 行，单次点击成功打开原大会话。
- 外部单调时钟从 click-call 开始采样：819 ms 尚未观察到历史标记；**1060 ms 已观察到第 663 条标记，2723 ms 已观察到「构建模式（当前）」**，原模型及 max 思考等级保持。采样含 Cua 调用开销；索引可用、模式确认、完整 Full 绘制及 FPS 分账。上轮 1.253 秒及旧版耗时各归原快照，窗口尺寸／条件不同，未作等条件速度比。
- 正文上滚 9 格后内容向前，轨道上滚 24 格显示 603–636；点击当帧已核实的 **613／663** 短条，可访问标签变为第 613 条（当前），正文准确显示该用户文本及关联回复，截图核验通过。
- 操作仅列表刷新／搜索、会话打开、滚动和跳转，未提交聊天、模式／模型设置或新登录；SDK 既有恢复生命周期沿先前授权。阅读位置由应用原逻辑保存。
- 最终还原到原逻辑预览位置：工作区 ID 3、平铺 `[2,1]`、1714×1382，当前非焦点。控制 session 已结束，保用户之后选择的焦点，新业务窗口继续运行。私有截图含历史正文，留本机收据目录，未入仓库或公开附件。

Cua 0.73.0／Niri 曾拒绝隐藏／越界窗口捕获、背景滚轮与一次参数错误；均按实际结果停止对应输入，改用用户批准的前台及有效单窗图。真实失败／成功、旧新实例和工具开销分别记账。当前首轮加载与导航已过，完整 IME、长期切换、真实 Git 与平台矩阵及 #10／#7／#12／#13 保原独立验收。当前修改未提交、未推送。
