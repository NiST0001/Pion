# GPUI：审查、导航与状态抽屉

## 范围

累计工作树已按用户确认提交为 `84f25724`（`feat(gpui): checkpoint native desktop and layered glass workspace`）。以下为该提交之后的工作区补齐，沿既有离线缓存验证；实际业务窗口由用户重启确认。

## 导航与跨项目选择

- 顶栏鼠标、Tab／Shift+Tab、数字快捷键共用 Root 导航提交。设置作为普通内容页，选择其他页签、首页或 Bot 时退出设置，保原 Entity、顺序、横向滚动与草稿。
- 工作区页签轮换限壳层／顶栏焦点；设置入口的 Tab 和页内控件保正常焦点遍历，编辑器、模型控件与终端沿原键位。设置退出及页签切换保已移交的顶栏焦点；真实可见设置字段的 IME 仍阻止离开。
- 跨项目原路径额外依赖短窗的 `restore_focus` 和 journal 首次登记，已改为核真实保留编辑器、空且完成的稿回执与实际在途状态。纯 journal 读取继续占自身请求槽，普通已确认选择可先于该登记接受导航检查；发送、恢复与写入授权沿原门。
- catalog ACK 的结构准入独立于 `request_chat` 暂时关闭的历史输入；同一结构准入也保原来源草稿恢复，恢复的新稿参与 ACK 前的再次核验。owner pump 在收旧 ACK 前核侧栏排队目标，重复点击同一目标保原验证，换目标仅退休旧显示且原槽继续收尾。窗口、模态、picker、拖拽、源修订、实际稿、IME 与 pending 继续逐次检查。错误提示区分真实原因。
- 两处错误阻断已由源码定位；用户实际文件与窗口触发点仍待重启复核，本轮未读取真实会话日志。

## 审查与提交图

- 两页共用暖灰 Base／Raised 有限玻璃与原控件。审查按冲突、未暂存、已暂存分组，目录可折叠；选路径仅改变本地选择，明确读取后才请求差异。
- 差异保真实双侧行号、hunk／line ID、选中回执和原暂存／取消暂存／丢弃／提交动作。保原 120 行／64 KiB 预览门，裁剪及重复键停用局部写入。
- 冲突接通 `readConflict`、`resolveConflict`、`continueOperation`、`abortOperation`，复用原 Git 服务、Bridge mutation lane、策略和明确确认。覆盖／删除借用既有锚定路径接缝，最终写前复核来源；操作快照含实际 `MERGE_AUTOSTASH`。
- index 阶段存在性、模式与可预览正文分开。普通 100644／100755 文件的二进制及超限内容保选边，普通读取错误继续报错；gitlink 160000、符号链接 120000 及未知 stage 模式明确提示并停用选边和手动写入。手动正文仅使用完整非二进制预览，单字段 32 KiB、响应整体 192 KiB，请求守原 G1 门；空字符串和换行保留。
- Native 预览沿锚定父目录及 FD 读取，并核捕获指纹；手动写入回传本次一次性 `reviewReceipt`，绑定 owner、目标、快照和路径。确认冻结正文，已提交请求持槽至真实收口；迟到回执只结算所属请求。
- 手动写入及缺侧删除在最后暂存前核预定正文／删除意图、文件身份、index 和 operation，外部变化保现场并停止暂存。临时条目只按本次创建的正面身份清理，身份不明保留并提示。最终复核与异步路径操作之间仍有 TOCTOU 窗口；选边 `checkout-index` 沿原 Git 流程，无新增锁、沙箱或回滚。
- 已证实并已收口的写操作遇后续状态读取失败，保 `completed-review-unavailable` 与刷新提示；关闭未知继续持槽，无自动重试。
- 提交图绘本地可达拓扑、HEAD、分支／标签和选中详情；父提交、引用及键盘导航仅使用已加载 hash，未加载边界明确显示。同修订分页保图轨道、选择与阅读位置；隐藏保状态并拒迟到发布。无 fetch、SDK 或提供商请求。

## 状态抽屉与玻璃

- 斜杠候选移入既有状态抽屉；结果、确认和模型／思考选择沿原抽屉接管。输入触发展开，删除或 Esc 恢复原手动折展意图，原 Textarea、选区、撤销和 IME 保留。
- 至少有 44 logical px 预算才准入候选；选中行及鼠标目标行完整可见后接受补全，展开及滚动裁剪期间的长按保持原消费语义。完整手工输入的精确命令复用原 Enter 分类与提交门，保 Stop-only、StopAndSend 的独立意图及 IME／pending；无桌面候选的 SDK 资源命令也沿原 Enter。
- 终端独立保留 Tab／Shift+Tab 的 raw-key 入口，沿实际终端上下文屏蔽 Root 焦点遍历，壳层页签焦点范围改变后仍可向原 PTY 提交补全键。
- 状态页头、详情、空白和列表边缘共享实际裁剪内的滚轮边界。先退休旧历史轮滚目标，再允许内部列表处理；溢出与无溢出均保归属。
- 历史导航改作独立窗格兄弟，按完整窗格实测，保持原 60 logical px 横槽；Composer 横向让位，折展和多行仅更新正文末端留白。
- 斜杠独立 `OverlayGlass`、前景面和捕获屏障退出。候选与命令共用 Composer 3000 的实测外框与正文源，原角灯、Frost、一次 lens／resolve、64 描述符及图像预算保持。菜单与二级对话框继续用原前景路径。

## 验证

收据目录：`/tmp/pion-git-nav-status.kC15yk/`。

最终同轮结果：

| 范围 | 收据 | 结果 |
| --- | --- | --- |
| Node 与测试类型检查 | `types.log` | 通过 |
| Native Git／原 CommandRunner 定向回归，7 文件 | `node.log` | 74 通过 |
| 原 GitService 回归，1 文件 | `gitcore.log` | 35 通过 |
| GPUI Rust library／bin | `rust.log` | 291 + 518 = 809 通过，9 项原显式环境用例 ignored |
| Release GPUI + Node 六入口／共享 ESM | `build.log` | `npm run build` 通过 |
| 开发 GPUI 二进制 | `build-debug.log` | offline／locked 通过 |
| 静态差异 | `git diff --check` | 通过 |

最终验证 owner `1630331` 与构件 owner `1637808` 均已正常完成并退出；`complete.json`、`build-complete.json` 保子命令及 hash。构建只余原 `registered_session` dead-code warning。

最终二进制位于 `$HOME/.cache/pion/gpui-migration/rust/target/{debug,release}/pion-native-dev`：

- debug SHA-256：`45b83fbad4926da1b80ceac0113d070eedd2696b7d9a3574834dbc63564d4480`
- release SHA-256：`4750d00d277a465f3caaadd6658ec92de3225bf8e7d5be195d6ff02cc0b8bf9d`

此前编译接线错误和测试 fixture 问题保留在 `round1/` 至 `round3/`；`round4/` 与 `build-round1/` 是进一步边界复核前的已通过中间快照，均由最终收据覆盖。未改断言绕过生产问题；历史 cursor fixture 按原 SHA-256 来源格式修正，键表测试的 Shift+Tab stand-in 改用对应 Outdent。headless 与合成回执覆盖当前输入、布局和状态路径，实际桌面与业务收据继续独立。

实际跨项目窗口、IME、Git 审查写入／冲突及全 R/W 视觉仍待验。本轮无业务窗口重启、真实资料写入、应用认证或业务模型请求、依赖安装、推送或发布；两条此前授权草稿的清理保持原收据。独立反射、依赖、账本及 G4–G7 门沿原任务保留，色散与帧率优化继续暂停。
