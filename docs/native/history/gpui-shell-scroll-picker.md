# 统一顶栏、滚轮隔离与模型选择器

本轮承接[工作区交互](gpui-workspace-interaction-glass-polish.md)及[发送、跟随与模型控件](gpui-send-follow-model-controls.md)。以下为当前源码与限定验证；此前收据保原快照。

## 源码范围

- **一块顶栏**：`glass_window.rs` 的窗口外壳持有同一 `TopbarView`，首页、对话及设置保页签顺序、选择与横向滚动。设置保原导航，设置入口与 Esc 返回；顶栏内 Tab／Shift+Tab 遍历实际 Button，纯移焦保内容，数字、方向键、编辑器及终端各保原职责。Oneiron 按 prepaint 实测复用基础玻璃 3003；Oneiron 的侧栏 3002 及附件 3001 保原登记范围，显式媒体侧栏仍登记 3002。常规配色保真实玻璃边界、键盘焦点及功能分隔。
- **侧栏持稳**：已保存会话恢复省去额外列表扫描与发布；普通点选及等价目录回包复用行布局。跨工作树临时选择保原树序，保展开、滚动与行槽；真实目录及来源变化仍接管。身份、草稿、历史、未读及实际 pending 门保持。
- **真实回底玻璃**：按钮保 44 logical px 命中槽、键盘／强制色彩和原 Composer／斜杠避让，常规配色撤去覆盖底色，沿原实测有限光学表面。箭头亮度沿原宿主时钟，鼠标保持输入框 caret／IME。
- **编辑器独占轮滚**：普通及模型搜索 Textarea 共用实际裁剪命中边界；边缘、无溢出、精准 pixel 和 touch 均隔离历史。历史 Capture 只在实际编辑区持有滚轮时退休旧轮滚目标，历史位移继续在所属 Bubble 路径处理。上层菜单和模型抽屉挡住下层滚轮；真实会话菜单框复用于回归。
- **选择与收起分开**：模型卡片点击、思考滑条释放沿原动作申请应用，成功保面板与搜索词。统一使用 `chat-status-toggle` 的折叠箭头；收起仅隐藏并保已确认选项，搜索框 IME 收口后恢复原稿及焦点意图。精确带参斜杠保原成功清稿路径。Model／Thinking 本地页切换在 Snapshot／Apply pending 期间复用已有数据，实际变更、Plan／YOLO、发送、精确命令及跨所属仍守原门。
- **左右推拉与平滑滚动**：复用宿主帧时钟和 `ScalarTransition`，快速反向从当前姿态续行。旧页只绘制静态副本；位移只在 `prepaint` 设置，`paint` 沿已存绝对坐标与同一裁剪绘制。目标页内的 `wheel_listener_in_bounds` 按实际 canvas／mask 交集处理滚轮，沿原 ScrollHandle 统一写位移；原生轮滚写入退出，范围、裁剪及现成 Scrollbar 保留。离散轮滚平滑，精准／触摸及静态动效门即时处理；边缘、空列表、出场页和两侧留白均隔离下层历史。折叠、隐藏、换页退休旧目标及迟到监听。

无新增依赖、后台线程、timer、光学 pass 或生产读回；色散与性能优化继续暂停。

## 本轮验证

收据：`/tmp/pion-shell-scroll-picker.1K5qzD/`。

| 范围 | 结果／日志 |
| --- | --- |
| TypeScript | `npm run typecheck` 通过；`types.log` |
| Node 定向 | 7 文件、207 项通过；`node.log` |
| GPUI 常规 | library 282、bin 495，共 777 项通过，9 项按原标记 ignored；`rust-final.log` |
| 显式 stdio 集成 | 精确运行 `workspace_status_pages_share_pending_reads_and_keep_writes_single`，实际 1 项通过；`status-peer-final.log`。临时根及合成 Node peer，无 SDK／提供商请求 |
| 构件 | `npm run build` 的 release GPUI 与 Node、额外 offline／locked debug 构建均通过；`build.log`、`build-debug.log`、`delivery-owner.json` |
| 静态 | `git diff --check` 通过 |

headless 回归实际执行推拉的非零帧 `paint`、快速反向与 ScrollEvent 分发，覆盖目标页／旧页／留白、精准与触摸滚轮、静态路径及退场。Div 的物理像素取整与连续逻辑裁剪以一物理像素为界核对。顶栏 fixture 仅在测试构件模拟可见活动输入面；生产沿实际平台可见与活性门。headless 滚轮分发证据和纯数值回归分别记录，实际桌面滚动手感与窗口活性待验。

早期 fixture／编译失败日志保留；最终通过仅对应上述最终日志。构建保留原 `registered_session` 未使用告警。

## 交接与剩余门

- debug SHA-256：`d896086224c89aa714b2e109e3199cbd648aed90c93de4be7b41ecef0d412fc8`。
- release SHA-256：`8fb844c72cc821b1b12401e319292683eea96215d8e4c9f146b8480ceb7c972f`。
- 两者位于 `$HOME/.cache/pion/gpui-migration/rust/target/{debug,release}/pion-native-dev`。限定验证与构建 owner 均已正常退出。
- 本轮未启动或接管业务窗口，未操作真实会话、profile、认证、剪贴板或提供商；此前用户指定两条草稿的清理仍归原独立收据。用户重启开发窗口后确认统一顶栏与玻璃、侧栏持稳、滚轮隔离、选择保持和左右推拉。
- 本轮未重跑 GPU／完整 Coarse R/W、真实 IME、实机阅读性能及其他平台矩阵。缺离线依赖、原 usage-ledger 断言差异及旧 GPU／发行门仍见[此前记录](gpui-workspace-interaction-glass-polish.md#保留的失败与未验项)，任务 #9／#10 保留。
