# GPUI 本地输入框与共享玻璃

## 当前日常行为收敛（仅源码）

完整范围见[日常行为对齐](history/gpui-daily-behavior-parity.md)。普通交互历史复用原 `AgentBridge.resolveListedSession` / `openCurrentSessionManager`、SDK `SessionManager.open` 及既有缓存，旧格式（含 v1）与迁移沿原 SDK。Node 私有快照保原始 SDK 数据在 Node，`NativeHistoryReader` 负责 GPUI 历史、索引及私有预览投影；普通路由绕过迁移新增的 procfs、nofollow、bucket/header、整树解析校验及并发拒绝。显式只读／诊断保留 v2/v3 只读适配及来源契约，SDK open 写盘路径保持关闭。已修正 Rust 验证器遗漏索引 `cursor` / `limit`、刷新锚点字段，并让 `sourceInvalidated` 沿 fresh-anchor 刷新处理，避开缺 revision 的页面解析；用户实际文件原始触发点仍未取证。G1 单帧与显示载荷预算保持。旧验证范围见[读取记录](history/gpui-history-read-compatibility.md)。

按用户批准的新方案，完整选中分支替代旧 main 默认最近 160 条读取。原 Bridge／SDK 源快照固定一次，经原 `session.history.page` 自动分块；请求 `transfer` 为 `{snapshotId, offset, baseRevision}`，响应七字段为 `snapshotId/baseRevision/prefix/offset/next/total/done`。Root 沿原 wire ticket、未读与媒体接线续传，滚动无历史 RPC；Rust 完成后原子接纳完整缓存及全量索引，刷新仅替换公共前缀之后的受影响轮次后缀，按真实 SDK 身份、时间状态和工具内容判断失效。集合无额外总条数／总字节截断，实际帧、单条显示、隐私及预览预算保持。实测行高与上下占位虚拟化复用稳定 ScrollHandle、原 Composer 与 IME；跳转、回底与阅读恢复走本地缓存，普通刷新保持现有正文和轮次卡片。详见[完整历史契约](history/gpui-history-read-compatibility.md#用户批准的新方案完整历史快照)，旧 110 项收据保持原快照。

十三项审查问题的当前实现合并记录于上述日常行为页，均为 **SOURCE ONLY**：队列 DTO 保未知图片 `0×0` 与缺省尺寸、编辑一次点击接管；草稿 stage／bind 按阶段和逐 blob 进度推进，坏读隔离所属源并保留原文件；正常 append 沿所属 SDK 锚点 rebase 阅读位置。Enter／steer／queue 复用实际 Bridge 调用与 acceptance callback，实际 pending 防重复，unknown 保原事实及草稿；accepted 只退休实际发送版本的媒体及仍匹配旧文字，等待期间的新文字、媒体及 IME 归属保持。

Send 无须等待 journal 保存成功。业务工作区一次关闭请求即退休 owner，移除工作区关闭否决、IME 关闭门、关闭 flush 与提示；无额外草稿读取、保存、清理、回执等待或再次点击要求。已接纳文件事务与 Node 操作沿原 owner shutdown 收尾。picker 随一次窗口关闭退休 UI 准入，原实际 Future 留在 App owner 等待完成；未知保原请求，GPU 关闭屏障独立保留。下述历史快照中的窗口 close 否决描述保原快照范围。

模型配置为可选，配置中当前模型 unavailable 时保原选择及状态；模型直接选择、按 G1 预算自适应分页，纯目录读取保持冷态。精确斜杠动作按实际执行回执 apply-once，API-key 认证复用通用遮罩输入。普通文本引用支持文件及父目录符号链接、沿 `File.text()` 解码、正文 NUL 和派生 UTF-8 预算，已有快照 BOM 保原。普通入口接默认 PTY 并复用已有惰性 ABI loader，Linux 通知默认复用 PATH 的 `notify-send`，显式配置仍可覆盖。PNG/JPEG/BMP/GIF/ICO/TIFF/WebP 预览复用锁定 `image` codec，SVG 沿现有 renderer；**#128 AVIF/HEIC 预览**与 **#130 孤立 surrogate 无损表示**继续待办。普通交互 v1／旧格式已复用原 SDK。

本轮仅源码、回归编写及静态 diff 检查，测试未执行；未运行类型检查、构建、实际 UI／GPU／性能、源格式／codec 或平台运行验证，未读取真实用户资料，未执行网络或凭证操作。运行时 Node ABI／PTY、`notify-send` 可用性与投递、Portal 关窗后收尾、GPU、真实 SDK 分别待验，整体功能对齐仍按迁移清单跟踪。下述历史回归、构件、布局及玻璃证据均保原快照范围。

## 当前聊天布局修整（源码）

历史跳转轨道靠近侧栏，标记、节距和命中宽为此前两倍，并复用现有有限玻璃；正文紧邻 60 logical px 导航槽，宽度容器禁止竖向收缩，保真实滚动高度。选中会话的圆角玻璃与实际点击、悬停及菜单命中共用边界，左侧略超出光环、右侧收在侧栏右缘内侧，完整标题仍在同一可点区域；菜单玻璃用独立前景深度，旧圆形光学方案保持退出。聊天行的分叉／撤销按钮移除，历史和既有恢复数据保留。气泡、标题、预览增加描边墨迹余量。点阵 Bloom 收束至局部紧核，未点亮底值压低。普通交互历史复用原 Bridge／SDK 缓存，显式只读历史按实际文件 stamp 与会话身份复用已解析快照；消息区离散轮滚接现有平滑模型，precise/touch、减少动效与强制色彩保持即时。输入框上方的历史重读／状态刷新退出，必要重试归状态抽屉。上述布局与性能改动的原始验证限静态检查；随后历史兼容修复完成临时数据定向回归及 Rust/Node 离线构建，实际窗口、耗时、滚动及视觉仍待验，详见[历史读取兼容修复](history/gpui-history-read-compatibility.md)。

## 当前选中会话标记

按用户最新决定，普通会话选中标记复用悬停同尺寸的单个光环并显示金色，普通悬停保蓝色；同一行合并，亮度/配色沿原宿主帧渐变，稳态停止动画。选中圆玻璃测量/登记、旧28段曲线及专用驱动均退出。会话选择、已有屏外裁剪、Bot/底环、状态金波、附件与顶栏灯保持。强制色彩复用同尺寸静态高对比光环。历史成本与未合入原型守下述快照，当前调整见[标记记录](history/gpui-session-gold-ring-removal.md)。

## 实窗分段开销

先按用户要求暂停新增优化，在隔离副本测量程序化与合成壁纸两阶段。1714×1382、原画质，排除预热及失焦后分别为 154/160 帧；CPU、GPU 和 present 等待独立记账。完整成本表、长尾、测量缺口及退出收据见[分段测量](history/gpui-frame-cost-profile.md)。该次仅新增测量记录，埋点与启动适配留在临时副本。

后续按用户指定方向接入有序光源截点与源不变量，限定重场景光学 p50 降约 6.49%；同窗交错 A/B 的普通布局未显示显著提速。Vulkan 调用级计时将约 97% 的 present 区间定位到 `vkQueuePresentKHR`，锁等待均低于 0.001 ms；产品保原帧队列与关闭门。源码、产品构件、位对照和实窗结果分账见[光学与呈现归因](history/gpui-optics-present-optimization.md)。

继续迭代时，开发构建对 GPUI、组件、应用与布局热路径定向优化，保留开发检查及原渲染实现。同源码顺序实窗各160有效样本，scene 构建 p50 5.896→1.589 ms；场景开始至 present 返回为15.958→12.476 ms。GPU/驱动及失焦无效组保留分账，源码、构件与边界见[开发热路径记录](history/gpui-dev-profile-optimization.md)。

用户反馈项目/分支完全展开后持续掉帧，随后获准的无窗口合成拆分复现：动态28段金环单独约3.507 ms，与36px选中圆玻璃组合约34.111 ms；静态圆玻璃仍命中光学缓存。大列表另有屏外子布局放大，1024会话时22行可见、1003屏外行仍逐行布局，headless稳态draw约24.555 ms。输入范围、缓存门、CPU/GPU与实际收尾分账见[展开持续成本调查](history/gpui-sidebar-expanded-cost.md)。该轮仅诊断，产品实现保原。随后先提交708c6ab3，再接屏外子布局裁剪，大列表headless draw中位数24.555→6.526 ms；GPU存储与六点展开原型均未达到合入门，主要GPU热点继续保留。实现、回归、实际产品构件和未完成项见[首轮优化](history/gpui-sidebar-expanded-optimization.md)。

## 同画质持续帧优化：基线 235e7b32 后续

- 默认 GPUI 离线构建成功；源几何共享、纯灯更新、媒体失效及完整重算的限定 RTX 5090 Vulkan 对照通过。128 槽以内的掩码路径复用裁剪渐变灯源几何，原地回退与共享计算的四平面字节完全一致。最终定向收据：`/tmp/pion-gpui-final.aibIak4Y/`、`/tmp/pion-shared-lamp.gbhmVKYo/`。无业务或诊断窗口启动。
- 程序化雾光照 CPU A/B：Ryzen 9 9950X3D 固定单核，完整 `update_lighting` 三轮各 180 帧的 p50 中位数为 8.283→6.283 ms（−24.1%）；各轮含预热 200 姿态的 f32 场及半精度上传序列逐位一致。只读轴表约 15.3 KiB。证据：`/tmp/pion-volume-cpu.ml7HB8/final-ab.log`。
- 裁剪渐变灯源共享的 GPU A/B：1600×900 原分辨率、四基础玻璃、三聊天泡、挂载圆玻璃和 30 盏灯；28 段源自 GPUI orbit 生成器的渐变灯均有实际裁剪面。交错各 8 样本的 LensOptics p50 为 36.660→34.037 ms（−7.2%），两个 pose 的 RGBA/HDR/guide/R 逐位一致。显卡为共享负载，此为通道耗时；实窗 FPS 与交互延迟另验。证据：`/tmp/pion-graded-r.YEn3mmE6/gpu.log`。
- 仅无灯影响工作组早退的同场景单独收益约 1.85%；单 dispatch 两阶段原型变慢约 3.8%，该原型留在临时目录，产品保原单阶段。分辨率、采样、源功率、色彩、一次输出转换和关闭屏障保持。

## 聊天滚动与几何上传：定向验证

- 默认 GPUI 二进制锁定离线构建成功；聊天快照、live→SDK 归并与实测滚动边界回归通过。渲染侧的四槽上传、灯组边界与 shader 校验通过。RTX 5090 无窗口 Vulkan 对照在 1.25 倍 DPI 下，12 槽分组与等效 2 灯全表的最终图像逐像素一致，含独立附件十字。
- 1600×900 逻辑视口、四块基础玻璃、25,108 条 primitive 的合成场景：沿原整表路径需写 1,205,184 B；现有上传计划在仅背景运动时为 0 B，仅调整输入框高度时为 48 B。该计数只涵盖 primitive 缓冲。GPU 帧时对照因显卡持续繁忙暂缓；未启动业务窗口或采集桌面 FPS。
- 本轮构建与测试日志：`/tmp/pion-gpui-verify.90X9lVdk/`、`/tmp/pion-raytrace-ab.CDUnJB/logs/`。后者的 `synthetic-slot-work.log` 记录 CPU 工作量；显卡空闲时可用同目录上一级的 `gpu.sh ab` 运行冻结的合成计时对照。

## 当前业务接线（首阶段源码）

默认保留诊断预览。仅经内部二进制[显式提供业务路径](../development.md#当前玻璃工作区显式业务入口)接入单一 cwd 的真实会话列表与最新历史，profile 和 SDK 根均由调用者提供。另加 `--interactive` 才开放发送、流式回复、停止及所属会话的权限/提问卡片；列表保持冷态，普通交互阅读沿原 Bridge／SDK SessionManager 打开与缓存，显式只读阅读沿只读适配。工作台、业务设置和高级阅读留待后续。此前聊天基线的锁定离线构建与定向回归、旧预览收据均限各自快照。

交互草稿的附件操作已接源码：原「＋」系统文件选择器加入 PNG/JPEG 附件与支持的项目内文本引用。采用结果时复核发起时捕获的窗口/连接归属、会话选择和完整草稿回执，IME 预编辑期间不采用。既有工作区动作「附件与引用」打开主窗内对话框，可预览图片或移除条目；草稿含正文须明确确认。先从编辑器移除，再等既有草稿 CAS 的精确保存回执，才可尝试释放 Node 私有快照，保留源文件。原字节留 Node，缩略图为独立有界派生预览。切换、隐藏或失去归属时退休意图，已发请求沿原 owner 收口，无自动重试。草稿媒体操作无 SDK 启动、模型调用或认证。本轮未运行构建、测试、类型检查或 UI；行内 `@` 补全留待后续。

## 当前契约：状态与编辑行共用 Composer 玻璃

- 对话页的 Bot 与普通会话均在单块 Composer 玻璃 3000 内，从上到下布置状态页头、可反向折展的详情抽屉和编辑行。102 logical px 单行编辑区加 52/38 px 状态页头时，收起外沿分别为 77/70 px 半圆端帽；抽屉展开或编辑多行沿用初始半径，按实测尺寸收限。宽裕时外壳最大宽随初始总高同比例变化，窄窗保常规 24 px 边距。状态区无独立光追 `ChatGlassSurface`、底色或描边，原外部 4 logical px 间隙撤销。强制色彩下 Composer 只画一圈高对比外轮廓。
- 3000 采用整个 Composer 外框的 prepaint 实测边界，真实编辑区独立实测，保留原 Textarea Entity 与 IME。折展时底部编辑行与附件中心保持锚定，抽屉只借用上方可用空间，普通会话上限 192、Bot 84 logical px。中途反向从当前显示位置续行，页头随外框上沿升降；详情按完整展开尺寸布局，视口下沿锚在编辑行上方，内容动效仅改裁剪与透明度。展开 135ms、收起 85ms，与侧栏树分组及 F12 参数组共用。独立附件玻璃 3001 与聊天玻璃气泡保留。Composer、附件和状态页头随「对话」分区显示；「对话」不可见时完全退出且无占位，再显示时沿用原 Entity 和草稿。

- 诊断预览的普通会话页头显示当前活动；完成后显示「空闲」及最近结果。展开列出本会话的全部记录，最新在前；点击一行查看该次输入/目标、来源、状态和结果。「返回记录」固定在页头，保留原列表位置。列表可用上下方向键、Home/End 和 Enter 浏览。读取、工具、MCP 明确标为静态本地示例；真实附件选择器只将请求状态元数据记入发起路由，业务保持休眠。
- 普通会话在运行中示例下沿绘单站折线，中心尖峰与两侧低谷、肩峰共用同一组实测顶点。Bot 保留三阶段本地回放。真实金/蓝光源与预裁剪发光薄膜沿用原 GGX 反射与直视路径，基准功率保留 2.56/2.32、薄膜 0.065。状态两波相对导线的振幅加倍，紧凑栏按标签净空收限。静止导线仅绘制与实测灯芯像素分离的区段，灯芯与薄膜保原几何。普通会话的选中标记为直径 36 logical px 的实体圆玻璃，28 条金色有限灯贴近其圆周倒角闭合，两段局部细波的径向振幅加倍；蓝色悬停环独立。圆玻璃采用按半径收限的小倒角与薄本体（36 logical px 时至多 0.75 px 倒角、9 px 厚），缩窄会失去光源反射的肩部并减小侧栏投影；灯芯、功率和波形保持。实测灯或玻璃输入变化仍请求全帧光学重算。

- 底环左键或 Ctrl+Tab 切换 Bot 和普通会话；底环在 Bot 发金光、普通模式发蓝光，切换用 360ms 按原帧时钟混色，可从显示色反向。各蓝、金灯分别沿用顶栏蓝和状态金波的基色。Bot 标记和连线按实测滚动区下缘的位置渐隐，末尾保留滚动余量，完全熄灭的标记退出命中和焦点。「旅行手账」的「技能与工具」和「归档」分别打开主窗内的玻璃对话框，保持侧栏行高。工具目录显示静态样本；归档支持独立搜索、打开与恢复。关闭归还入口焦点。预览的新草稿、搜索、收藏和归档仅存内存。
- 诊断预览的对话草稿首行输入 `/` 打开斜杠补全面板，候选沿用共享桌面目录。上下键浏览，Enter、Tab 或单击补全当前命令词，保留其余草稿；Esc 关闭。面板位于实测输入框上方，且裁在当前对话分区内。仅本地补全，发送和命令执行保持关闭。
- 顶栏页签沿用常规字色，无文字下划线；选中项由底部梯形灯标记，键盘焦点用半粗字重。主键按满 0.4 秒可拖动；按下后标题亮度随 0–0.4 秒进度上升，白色亮芯与顶栏蓝亮边在满 0.4 秒时达到峰值并保持；松手从当前显示亮度在 200ms 内渐暗；开始拖动或失去布局归属时立即收光。仅在实测标题范围复用字形 atlas，分区边界保持原样；无倒计时、进度条或额外提示文字；减少动效或强制色彩下改用静态粗体。拖回顶栏预览排序；拖入工作区预览目标分区的四边切分或中心交换（限不同分区）。释放时确认有效落点，取消保原状态。
- 分隔玻璃占用竖向 16 / 横向 14 logical px 的实际布局空间，按分区边界裁剪。拖动非按钮区域或聚焦后按对应方向键，调整相邻分区尺寸。分隔玻璃、选中会话圆玻璃与聊天气泡等共用现有裁剪临时光学表面列表，每帧合计至多 64 个描述符，沿用已支持的光学通道，无纯色填充或新增 pass；强制色彩下改用静态高对比分隔条。
- 关闭按钮沿可见分隔条的中线居中成对排列，竖条上方为 ‹、下方为 ›，横条沿长度左右排且箭头分别指向上、下分区；仅一个按钮时位于中点。箭头加约 1 logical px 的黑色外描边，中心留出实际灯芯；强制色彩保高对比白箭头。指针移入后红光 160ms 渐亮，移出后 220ms 渐暗，反向从当前显示亮度接续；激活只关闭本区，原页签仍可在剩余分区选择，草稿保留。窗口过窄时暂显当前页签的单区，保留分区尺寸与偏好，空间恢复后还原分区。明确提交关闭分区时保存布局；兼容顺序和布局在明确提交并成功写入后跨启动恢复。

## 前版快照：工作区 2 / 预览窗口 65

顶栏标题亮度直接显示长按的 0–1 秒进度，到达峰值后保持，起拖、松手或取消即恢复。14 项定向回归通过。工作区 2 / DP-1 的预览 **65** 已提交 **1714×1382** 共享首帧；旧预览在本次启动前已独立退出。收据：`/tmp/pion-panel-dock-kwWTZ3hn/delivery/handoff-title-hold-brightness-progress.76r7nbeq/complete.json`。

## 前版快照：工作区 2 / 预览窗口 62

顶栏长按反馈改为字形亮芯和蓝边：满 1 秒即亮，仍按住时以 2 秒为周期脉动；按住拖动、释放或取消时退出。20 项 GPUI 定向回归及字形 ABI 回归通过，实际 Vulkan 读回覆盖四种目标格式的合成字形亮芯、蓝边、暗外沿、裁剪和 SVG 旁路。工作区 2 / DP-1 的预览 **62** 已提交 **1714×1382** 共享首帧。启动期间前台切换，保留旧窗 52，未发送关闭指令。收据：`/tmp/pion-panel-dock-kwWTZ3hn/delivery/handoff-held-title-atlas-glow.nyw78itl/complete.json`。

## 前版快照：工作区 2 / 预览窗口 50 → 52

底环变色与 Bot 轨道位置渐隐通过 16 项定向回归，含下缘熄灭、末项可滚至清晰区及焦点退休。工作区 2 / DP-1 的预览 **52** 已提交 **1714×1382** 共享首帧。旧预览 50 在交接期间独立退出，已核对原进程链与诊断收尾；未发送关闭指令。收据：`/tmp/pion-panel-dock-kwWTZ3hn/delivery/handoff-bot-rail-spatial-fade-ready.wcamgz_8/complete.json`。

## 前版快照：工作区 2 / 预览窗口 47 → 50

折展时长及导线避让通过 46 项定向回归，覆盖状态轨道与抽屉、实测 Composer、侧栏树、共享折展模型和 F12 分组。工作区 2 / DP-1 的预览 **50** 已提交 **1714×1382** 共享首帧。启动中前台切换，交接停止于关闭前；之后核对到旧预览 47 独立退出及诊断收尾，未发送关闭指令。收据：`/tmp/pion-panel-dock-kwWTZ3hn/delivery/handoff-quick-fold-clear-guide.uxzw_0ln/complete.json`。

## 前版快照：工作区 2 / 预览窗口 37 → 47

分隔玻璃、统一灯色与加倍波幅通过 54 项 GPUI 定向离线回归，另通过活动着色器校验、两项描述符回归及圆玻璃叠层的实际 Vulkan 读回。旧聊天玻璃 GPU 对照未在时限内完成。新版预览 **47** 在工作区 2 / DP-1 提交了 **1714×1382** 共享首帧，旧预览 37 已正常关闭，核对了原进程链与诊断关闭回执。原壁纸与现场偏好保留。实窗交互和呈现帧率另行验收。收据：`/tmp/pion-panel-dock-kwWTZ3hn/delivery/handoff-colored-rings.6g28u483/complete.json`。

## 前版快照：工作区 2 / 预览窗口 37

二级对话框和斜杠补全已通过 13 项定向离线回归。工作区 2 / DP-1 的预览 **37** 提交了 1714×1382 共享首帧，随后经核验聚焦。旧预览 36 在交接暂停期间独立退出，已核对诊断收尾日志与旧进程链离场。窗口交互与呈现帧率另行验收。

## 前版快照：工作区 2 / 预览窗口 25 → 36

工作区 2 / DP-1 的窗口 **36** 对应前次长按和分区玻璃更新。离线定向回归覆盖长按与慢闪、分区关闭、玻璃条实测边界及移动/撤除、输入框与兼容偏好；共 26 项通过。新版提交 1714×1382 共享首帧后，旧预览 25 已正常关闭。实窗观感与呈现帧率留作独立验收。

## 前版快照：工作区 2 / 预览窗口 21 → 25

DP-1 的预览窗口 **25** 仅对应前版分栏拖动和页签字色。离线重建后通过 16 项顶栏、分栏和快捷键定向回归；此前工具区与分栏版本通过 89 项定向回归。该版提交 1714×1382 共享首帧后，旧预览 21 已正常关闭。拖放手感留给实窗体验；该次未采集呈现帧率。以下窗口、receiver fixture 与测量记录均归各自历史快照。

## 历史快照：工作区 2 / 窗口 21，Composer 胶囊与局部细波

该版胶囊与局部细波预览在工作区 2 / DP-1 的窗口 21 提交了 1714×1382 共享帧，沿用原壁纸与现场偏好。核对新窗口、提交尺寸及诊断进程后，旧预览 15 已正常关闭。定向回归覆盖宽窗胶囊、窄窗边距、反向折叠、多行草稿、隐藏页签切回和局部细波。实窗观感待验，本轮未测呈现帧率。

前版单块玻璃首次交付时仅核对了窗口 15 与当时保留的 14，未观察到 14 的关闭回执。

## 历史快照：工作区 2 / 窗口 14，普通会话活动记录

该版预览在工作区 2 的窗口 14（DP-1）提交了 1714×1382 共享帧，沿用原壁纸与现场偏好；启动核验含诊断 sidecar 与业务休眠标记。无窗口布局回归覆盖列表、单条详情、键盘返回、短窗与固定输入框。该次未采集合成器呈现间隔，60 FPS 与实窗观感继续单独验收。

## 历史快照：工作区 2 / 窗口 18，独立状态玻璃与输入框上沿 receiver

已用原 2880² 壁纸和现场偏好提交 1714×1382 共享帧。恢复时未见旧原生窗口；保留断电前的缓存构件，窗口 18 从独立离线构件启动。普通会话保留「旅行手账」项目、紧凑行距、整周金色波纹环和渐隐蓝环；树、详情和 F12 分组使用 180/110 ms 双向折展。侧栏标记与下表的状态光源独立。

该版普通会话的 receiver fixture 使用当时的独立状态玻璃，和输入框相隔 4 px；输入框距金色灯面最近处收起约 11 px、展开约 95 px。输入框上倒角的镜面峰能落在单个像素的一小段内，旧中点积分漏掉了这部分反射。该版只细分上方线灯在倒角覆盖区间的贡献，逐点核对法线与遮挡；金/蓝功率 2.56/2.32、薄膜 0.065、顶栏 1.87、玻璃设置及直视灯芯保持。

| 状态详情 | 上沿线性反射增量之和（旧版 → 窗口 18 快照；密采参考） | 最大 8 位通道抬升（旧版 → 窗口 18 快照） | 抬升至少 5 级的像素 |
|---|---:|---:|---:|
| 收起 | 41.39 → 74.19；74.19 | 69 → 104 | 751 → 852 |
| 展开 | 1.80 → 18.87；18.88 | 12 → 60 | 147 → 349 |

每行来自同一活动阶段、已准入蓝色悬停、固定薄膜的 Vulkan 开/关灯对照（2,592 个真实上沿像素），仅计灯芯以外。移除聊天玻璃和两块栏板后的曲线增量在该区域逐像素一致；关曲线时保留薄膜的基准也与旧实现一致。启动时另测首阶段金波及真实附件，移除附件后上沿峰值和 ≥5 级面积保持。展开时输入框平面的最大抬升仍仅 1 级。

RTX 5090 的同场景脏帧光学通道中位数：收起 11.76 → 19.17 ms，展开 15.36 → 22.96 ms，各 8 样本。独立桌面采样在 24 帧预热后得到 55/120 个 `present` 返回间隔，p50 49.08 ms；显示反馈和交互观感留在 #3。断电前的窗口 943 与这次新窗口分别记账。构件、测量和身份收据：`/tmp/pion-before-status-receiver-7TZrA3x1/RECEIPT.md`。

## 902 快照：聊天玻璃、Bot 导航与顶栏下沿

**预览：工作区 2 / 窗口 902**，沿用现场偏好与原壁纸，已提交 1714×1382 共享首帧。849 已正常退出。本节的数值来自独立 GPU 读回；实窗观感、拖放手感、输入法与持续帧率留给实际使用确认。

- **顶栏倒角。** 原梯形灯在玻璃刚开始弯曲时，投影高光就越过了 2px 高的灯面，平面与外沿之间留下一道暗缝。现在在原有倒角宽度内连续混合平面和倾斜面的有限灯反射，并在外缘按可见角度衰减。原壁纸、现场反射强度 1 的回放，灯下 x171/y85→86 的线性蓝色灯反射从 **0.388→0.006** 变为 **0.352→0.360**；外侧 y91 的灯反射仍为零。灯芯和实际几何边界各自保留。
- **侧栏反射。** 侧栏倒角真实撞到透明顶栏或输入框时，沿一次有限玻璃内射段处理折射、吸收、涂层和剩余遮挡。侧栏压住顶栏、顶栏接合侧平切；不透明遮挡和落空保持暗部。动态源的粗糙反射增强局部亮峰，移动点/条在粗糙度 0.1 的五帧峰值和分别比 849 高约 45%/56%，常量场保持原值。
- **导航。** 32 个本地 Bot 在底环上方独立滚动；选中环外径 48、线宽 1.75，前两点中心距 192、随后 96 logical px。滚动窗口同时裁剪光源、倒影和命中。顶栏 Ctrl+1…9 选当前顺序的已有项，Tab 顺序循环，Shift+Tab 保留焦点遍历。主键按满 3 秒后拖排，有效落点提交后保存顺序；取消保原序。输入法、选择器、设置和 F12 各有输入优先级。
- **聊天。** 对话页使用实测、按滚动区裁剪的玻璃气泡（用户左 / AI 右，均有头像框）。输入框上方状态条向上展开为同一块玻璃的页头：Bot 为感知 / 决策 / 行动，普通会话为可滚动的过程记录。文字与思考、工具示例来自本地样本；当前附件进度按实际请求及发起会话显示。业务调用、上传和发送继续关闭。多行输入框沿单行 51px 圆角向上长出直边，原编辑实体保留。

离线构建、真实键位优先级、GPU 分层读回与两个窗口的交接记录见 `/tmp/pion-before-chat-rail-DlcwIbjf/RECEIPT.md`。

## 前版快照：反光明暗、侧栏压接与梯形页签灯

侧栏（3002）压在顶栏（3003）前面。实测两栏接触时，顶栏左边以直切面伸入侧栏倒角下方，顶、右、下三侧保留倒角。重叠处的背景每个采样只透射一次；跨接缝的像素按两侧实际可见宽度混合透射和各自的涂层。拆开两栏或停用其一，恢复各自独立的几何和拾取。

页签灯（9000）改为上窄下宽的凸梯形：常规上底 48、下底 80、高 2 logical px，窄槽按实测空间收拢。基准源功率 0.90 → 2.70；同一块发光面生成清晰灯芯与顶栏下倒角上的反光。原壁纸完整布局回放中，开灯后灯芯外的下倒角点 (171, 90) 蓝通道从 61 升到 138（8 位）。

倒角背景反射保留较窄的亮峰，只在粗糙反射的小范围内沿边柔化。左下输入框部分遮住侧栏直边时，按有限反射线进入、离开凸遮挡的位置细分可见份额；完全挡住的壁纸反射为零。原壁纸侧栏单独读回（1714×1382，粗糙度 0.1、反射强度 0.4）中，5 对 25 像素均值差的 RMS 从 0.85 升到 1.17 显示色阶，平均反光变化小于 1%。完整布局左下 x117 的部分遮挡区，最大相邻行反光亮度差从 0.00344 降至 0.00089（线性）。两项量的是不同区域；透射磨砂与显示曝光沿用原设置。

**该版预览：工作区 2 / 窗口 849**，已提交 1714×1382 共享首帧；827 正常退出。构建、Vulkan 定向数值读回、分层对照及启动收据见 `/tmp/pion-before-trapezoid-seam-dsOkPNcB/RECEIPT.md`。实窗观感与持续帧率另验。

## 前版快照：沿倒角柔化反光

窄粗糙倒影沿轮廓做局部低通，保原倒角宽度、镜面极限、平面透射和前景灯芯。滤波发生在真实后向可见交点上，直边沿切线、圆角和椭圆沿局部弧长取样，已有较宽粗糙足迹时跳过追加滤波。显示阶段用 HDR 空余 alpha 区分倒角、平面和外部；AA/锐化的额外采样只在同一区域内进行。缩放时基础重建仍为双线性，涂层与 HDR 的反射使用相同的重建坐标。

在原 2880×2880 壁纸、1714×1382 布局、粗糙度 0.1 的侧栏复现场景中，边外一列 1248 个像素里，原有 1118 个会随反射开关变色，修正后为 0。另在 0.768px 细边合成场景中，3px 暗缝最低反射红从 0.0222 升到 0.0437（线性、无涂层/显示 AA 关闭），15px 暗区中心仍接近黑。基于 GPU 数值读回，实窗观感与持续性能另验。离线定向回归和构件见 `/tmp/pion-before-contour-blur-QsACEI1S/RECEIPT.md`。

该版预览为**工作区 2 / 窗口 827**，共享 1714×1382 首帧已提交。窗口 805 核实双方身份后正常退出。

## 前版快照：固定底环、极细倒角与滚动

左下设置环（400）与附件按钮**只在单行初始布局等高**。侧栏用输入框下边距 24 + 单行高度 102 的一半，常规窗口环心距底 75 logical px；短窗为各行保留空间。光环、强制色彩标记、键鼠命中区共用同一位置。输入框加行、附件旋转和设置页滑动均保持底环原位，附件实测几何仅驱动自身。上方选中 Bot 环的名义外径由 12 增至 24 logical px；只有 ID 250 的自由线尾渐隐，直视与倒影共用这一光源分布。附件保留悬停及选择器旋转，点击压扁已移除。

侧栏会话与设置、溢出编辑区及 F12/Ramp 的离散滚轮沿既有帧平滑趋近目标，精准滚动保平台行为。编辑区复用 Base 滚动句柄，光标定位、IME 或滚动范围改变时让出控制。玻璃倒角的背景反射按渲染像素内实际覆盖和有限后向交点积分；实际 UI 灯在斜面上使用局部有界的方向性近似，光源功率、颜色、遮挡仍起作用。两项仅针对反射，保留原倒角宽度、平面毛玻璃透射和最终分辨率的前景灯芯。

**验证与预览。** 离线定向构建、布局/滚动测试及 RTX 5090 合成读回见 `/tmp/pion-before-bevel-scroll-eDLxwr21/{f3.exit,RECEIPT.md}`。顶栏近边灯的离芯接收点读回蓝色 38/255；0.256 渲染像素倒角的灯光反射在九个亚像素位置上保持连续，积分能量变化约 2.2%。窗口 761 在新窗已提交共享帧并核实双方身份后正常退出。该版预览：**工作区 2 / 窗口 805**，1714×1382，实窗手感、外观与持续帧率仍待确认。

## 前版快照：倒角反射与本地软件设置

壁纸和视频保持在有限 Z=0 平面。最近玻璃先按折射落点求毛玻璃透射，再沿 `reflect(-view, normal)` 测试倒角镜向射线：方向须朝后，交点须位于视口内，且中途无遮挡。仅在这些可见落点采样背景。平坦玻璃仍只有透射和前方 UI 灯的倒影。粗糙背景反射复用原线性金字塔近似投影足迹，镜面取实际落点；本次未增加纹理或通道。直接可见的界面灯芯仍在目标像素合成。几何判定限最近表面和中心射线；没有离屏背景或多次反射。

Bot 100–103 各用一个光点（常态半径 3，选中外/内半径 6/4.3 logical px），连线含圆端沿外缘裁短。顶栏去掉右上点和最小化按钮。9000 单条灯从 0.45 调至 0.90 名义源功率，切页签约 240ms 滑过各实测槽位，重定向从当前显示位置起步。原 300–303、9001 在偏好文件中按未知对象保留；10 个普通光源与四玻璃仍支持逐项调节。

左下环沿静止聊天输入框实测的附件中心对齐；左键保留 Bot/会话切换，右键或聚焦后 Shift+F10 打开本地设置。侧栏复用已有 0.94s 飞行动效，分区为通用、外观、关于；主区保留空白，显示分区标题。输入框沿实际子树下移约 260ms 后撤销绘制和命中，编辑实体、草稿、光标保留。底环或 Esc 返回聊天与先前侧栏。设置导航不写偏好，不启动业务；F12 是独立渲染面板。选择器忙或编辑区有标记文字时拒绝进入；Wayland 平台可能先结束预编辑，同一次手势沿已有及当前标记作保守检查。

**验证与预览。** RTX 5090/Vulkan 的 128×64 合成场景在接收像素 (63,32) 验证了已知镜向落点 (109.477,32) 对相邻红/绿标记的取样和增益；平面、未命中与遮挡处读回背景 R=0。设置/聊天读回验证撤去输入框及十字后，壁纸、两栏玻璃和侧栏灯保留；同一聊天布局首帧恢复原字节。毛玻璃 PSF、灯芯、奇数视口、页签/侧栏模型、偏好临时文件和离线锁定双入口构件见 `/tmp/pion-before-settings-flight-cyKyqkRq/{s4.exit,s4-*.log,RECEIPT.md}`。

该版预览为**工作区 2 / window 761**，原生 PID 2493657、launcher 2493649、wrapper 2493645。共享 1714×1382 首帧见 `/tmp/pion-settings-flight-preview-3Y1XBQmy/frame.log`；启动及首帧核验使用当时的偏好 `c9759048782409b9ee10aa78d606738b8d6fe91bd7dd8022cef5ecdc97b473a3`，exe `c29d9f75c7ef7b0acdc7721a8b2a2ce64bf1560b82b648881934eac9d14c4e62`。680 已在核实双窗后正常关闭（launcher.exit=0）。实际右击/返回手感、中文输入及外观待手动确认。

## 前版快照：壁纸在后、玻璃居中、界面灯芯在前

壁纸、视频和光栅背景只提供透射。一个线性低通金字塔保存背景；玻璃按折射落点、模糊半径与采样相位作正权重的近高斯重建，零模糊保原图读取。旧的壁纸亮部提取、偏移“虚拟环境”、第二条金字塔已移除。平面和倒角沿实测几何，同一曝光与目标编码。三层独立：HDR 只存透射 T + 玻璃对界面灯的反射 R；次纹理只存 R；最后在 surface 的实际像素求点、线、环、附件十字覆盖并叠一次灯芯。显示 AA/锐化只处理玻璃，涂层保护 R 与灯芯，GPUI 内容及 F12 仍在其后。实际灯平面 Z=.495 位于玻璃前面 .295/.475 之上；正交视角下平坦面的镜像可与灯芯同 XY，弯面沿法线改变倒影方向。

**定向独显 A/B。** 使用反馈时的毛玻璃 .72（σ=16.59px）、反射粗糙 .1、强度 2.01。不注册界面灯时，对合成细亮纹的玻璃 R 从旧版 133131 个有值像素（峰值 1.833）变为全零；纹理仍在 T 中。四个平移位置的孤立红点与独立二维高斯对照 nRMSE 从 27–31% 降至 0.82–0.87%，整像素平移 (5,3) 的 RGB 差异从 11.17% 降至 .15%。真机测试还覆盖已注册灯的最终显示、涂层/饱和背景、粗糙倒影、媒体替换、尺寸/比例、光源缓冲扩容、强制色彩恢复以及四种 surface 格式。1 GiB 帧图像门保留，4K 单金字塔为 22,112,160 B。实机证据与离线锁定双入口构件见 `/tmp/pion-before-frost-layers-L40CPQpW/{RECEIPT.md,baseline-gpu.log,layers2-*.log,replacement.log}`。实际窗口审美与帧时仍分开验收。

**预览：工作区 2 / window 680 / PID 2332161**，launcher 2332153 / wrapper 2332150，`/tmp/pion-glass-layers-preview-DqoXdUrN/frame.log` 确认 1714×1382 共享提交；exe `184e7c01418c662724de3ebe525993d9c7dc1e511d309cece941eb4a217b9496`。启动及首帧复核偏好 `73010a0e0d09c42af8115c47dd4bbb45f3272caab4e8eab9cd0ed23cb95676cd`，随后另见 `4155364ab7e9263db7d9c566460e1c4340f53546ae3211e6810885d7b5238357`，原样保留。核对双窗后正常关闭 650，launcher.exit=0，sidecar 和输出已关闭；680 随后由 761 接替。

## 上一版快照：点光柔和衰减与连续毛玻璃

GPUI 与独立 bin 共用一条确定性管线。逐像素计算实测玻璃的折射；`lens_frost.wgsl` 分别对线性背景和预先提取的亮部做连续低通，毛玻璃为零时直接读取原图。奇数尺寸按相位计算正权重。媒体缩小到每显示像素覆盖 ≤32 个源像素/轴时完整积分，极端缩小每轴最多 33 项，细亮纹可能混叠。`lens_lights.wgsl` 在有限灯的实际轮廓上积分随距离衰减的投影 GGX 镜面瓣。圆环保开孔，长线有端帽，十字沿自身姿态变形。直视灯芯只加一次；柔和倒影仅在玻璃表面出现。最前表面、掠射投影和代表点可见性仍为近似。

原 MC 光路、ReSTIR、区域/时域重建、降噪、历史图与采样预算已经移除，同时清理测试入口、F12 控件和独立 CLI 选项。GPU 帧资源为 40 B/全渲染像素加双金字塔，1 GiB 图像门不变；固定资源、驱动与在途资源另计。曝光、涂层、显示 AA 等可复用已提交玻璃结果。偏好启动只读；下次确认保存仅清理已知旧键，保留外观、稀疏覆盖及未知字段，候选超过读写上限时保留原文件。没有迁移实际用户预设。

**同场景独显对照。** 冻结的 621 版本中小灯反射距中心 2/4/6px 的相对亮度为 .996/0/0；修正后为 .536/.158/.050（四轴一致）。两像素宽的亮线在 σ=5 时，原来离开中心 1–3px 全黑，到 6px 又出现约 .60 的副峰；现在得到一个连通的衰减轮廓，三色通道能量检查通过。0 模糊恢复清晰，粗糙圆环保留暗孔和原灯芯。129×65 奇数视口及 4:1 媒体缩小下，偏离双线性中心的单个白色源像素仍给出积分 R=.06385。定向 Vulkan 读回、四种输出格式、显示缓存、F12/偏好迁移、离线锁定双入口构建证据见 `/tmp/pion-before-lens-frost-YzZtxYpf/{oldprobe/corrected.log,v4-*.log,closure-*.log,replacement.log}`。这些读回验证指定图形特征，实际视觉及窗口帧耗时仍待验。

**预览：工作区 2 / window 650 / PID 2280764**，launcher 2280752、wrapper 2280750。日志 `/tmp/pion-lens-frost-preview-Tze6dZum/frame.log` 确认 1714×1382 共享首帧；exe `01887f39f0a86a412e7f5f290f1742176cd60a9253d217d4f402ec3f1dd7a9f0`，启动前后偏好 `242aab0bd15f073f148337ab9b86740f436b1105c7c8639c708460b8e8f53659`。用户期间调整的参数原样保留。双窗核验后正常关闭旧 621，launcher.exit=0，sidecar/输出关闭。650 在 680 提交首帧后正常退出。#21 的历史未知 owner 未干预。

## 历史接线与收据

以下内容按各自冻结版本阅读；其中旧算法、控件、预算与预览编号供追溯。621/PID 2179851 等权重圆盘及五点模糊的首次确定性预览，沿 `/tmp/pion-before-deterministic-glass-8StH0Ddx/` 保存。当时 596 在新窗提交后正常关闭；621 现已被 650 接替。

### 已移除：实时优先 ReSTIR 与光追收据

用户明确选择完全实时并接受近似 PT 质量，原累积模式和参数保留。全局 F12 `realtime` 默认 true，`realtime_paths` 默认 2、整数 2–512；累积模式的 `aa_samples` 步进为 1–128、默认 8。旧配置缺键仅取内存默认，启动不写回，已保存的 `glass_samples`（如 284）等值保持。实时默认每 site 每帧 2 paths，primary UI R/T 各以 0.5 概率采样并以 2F/2(1−F) 补权，物理吞吐和艺术增益分离；secondary UI 采用 dominant Snell/Beer 与 TIR 续射，最多 6 bounce，RR 暂旁路。累积模式恢复原路径、预算、RR、adaptive。实时有效 MC 网格取 `max(trace_grid,4)`，F12/偏好保原精度供累积对照；静态实时场景 16 个 warm frame 后 idle，光源、几何或媒体变化唤醒，无新增 timer/thread/poll。静态 raw T/R/N/M2 仍 F32，N 为每像素实际路径数，动态原 EMA 仍为有界重建，reservoir M 独立且上限 64。

原创 WGSL ReSTIR DI 在每个 4px 站点取 4 个按真实形状面积分层的灯样本和 4 个分层 GGX VNDF 样本。灯按面积×最大发光分量选 ID；Disc、Annulus、Capsule、旋转后缩放的 Cross 在各自发光面上均匀取点。世界 AABB UV 只作 reservoir 坐标，混合 PDF 统一到该测度，重叠光源明确分配方向分支的 ID 概率。8×8 工作组共享 64 个常规灯加 Cross 的面积与 CDF，超出时完整遍历。时域/四邻 donor 各限 8 count、target 比须在 [0.25,4]，最终选中连接重求当前可见性。RGB history 最长 8 帧。4×4px site 配双 reservoir A/B、estimate 和独立 RGB 历史；phase 仅 submit、validation 和既有 poll 成功后 commit。实时光源表保留存活 ID 的 GPU 槽；未知映射/几何及 full reset 清历史。源移动、颜色或功率变化只在脏区禁旧 RGB，当前 target/visibility 重评。center/extent 局部重投影及 normal/depth/source 校验属有界近似。

首次粗糙 UI 的单段 core 由 DI 接管并去重；delta≤0.001、无兼容 site 的 thin/bevel 及遇另一玻璃或透明 sheet 后的 UI 发光保原 MC。DI 直线连接将全部玻璃与 sheet 作为遮挡；resolve 每个 fragment 对每个兼容邻站在当前像素取一次物理 GGX，中心亮度复用已选可见样本的 instant，history ratio 上限 8。四个邻站材质匹配、当帧选中同一发光 ID 且都有可见信号时，沿现有 Firefly 强度限制孤立外推；强度 0 旁路此项。缩放或 AA 切线保持双线性，在确认 1:1 映射的实时像素，中心与四邻直接整数取样。整格共享 guide 须覆盖采样足迹与法线余量。实时媒体平面的透射按实际像素足迹读取原图，仅共享已证明相同、按深度分离的平行玻璃层；下层倒角、相交或未知走像素内光路。程序化背景保原路径。低预算归约只省略空 lane 合并，实际路径 N/M2 与累积模式保持。程序化场景选中连接补 camera/segment 雾透射，雾发光留原路径；coating 保护 R/前景 core，tone 与输出各编码一次。无完整 GI、真实 reflection hit-distance、motion vectors、NRD 或 RTXDI/NRD/DLSS SDK，无新依赖。

实际 adapter/device 显式准入 7 compute storage。ReSTIR 128 B header 加 128 B/site，site 数为 `ceil(w/4)*ceil(h/4)`，4K 占 66,355,328 B。cachedDisplay 由 RGBA32F 降为 RGBA16F 且 wide 输出 shader 匹配，raw T/R/guide 保 F32。全分辨率图像 112 B/像素、半分辨率 16 B/像素，加 adaptive、依赖 38,526,016 B、INDIRECT 48 B 和 ReSTIR，4K 共 1,067,550,196 B，低于 1 GiB；新增 2,106,240 B 为两张位图与紧凑块列表。CPU 掩码历史、driver、固定资源与在途资源另计。局部活动队列、全屏 resolve 与 GPUI surface 保原契约。

### 逐灯局部采样：实现与实测

实时有限 UI 光源从发光轮廓量距离：224 逻辑 px 内保持原贡献，最后 32px 用 smoothstep 衰减，256px 起为零。圆盘、圆环内外缘、圆端线和先旋转后 XY 缩放的十字各沿自身形状计算。直视 core、背景与累积模式的远距光路保持；实时透射/反射续射按相机采样所属像素中心限距。显示滤波仍可读相邻像素。

稳定光源 ID 在实时 GPU 表中保槽，删除留空、插入复用空槽，Cross 的打包 ID 固定为 `0x00fffffe`。仅变色或改变功率更新本灯范围；移动取旧新形状并集，删除仍更新旧位置。每次变化的范围独立续采 16 个接纳帧，当前脏区、近期活动区各用一张逐像素位图。相交范围只调度一次；DI 两 pass 直接派发非空的 32×32 物理块，块内 DI 站点和 MC 实际样本再按中心筛选。选中光源匹配后才沿用 RGB 历史，局部提交的两个 RGB bank 同步；未采站点保原记录。全局移动、几何变化、尺寸/模式切换与未知身份走保守路径。最终显示合成仍为全屏。

**单灯移动 A/B**：冻结上版/本版同一硬件，2057×1382、15 灯加 Cross，一盏移动 1px/帧；每档先静止 16 帧，再移动预热 4 帧并实测 24 帧。顺序旧/新/新/旧，均值取两轮平均，P95 分列两轮范围。墙钟自 `render_into` 至已提交 GPU 工作完成，含 CPU+GPU+等待，另计灯输入更新和实际 GPUI 合成/呈现。

| 路径 / 粗糙度 / 足迹 | 旧 → 新均值 ms | 旧 → 新 P95 ms | 本版最后一帧 DI 块 / 全屏 |
|---|---:|---:|---:|
| 2 / .09 / 2px | 11.77 → 5.83 | 12.45–12.76 → 6.70–6.74 | 141 / 2860 |
| 8 / .14 / 1px | 12.74 → 5.93 | 12.92–14.22 → 6.43–6.68 | 134 / 2860 |

**检验边界**：1792×512 实际 GPU 读回覆盖移动、跨块、关灯、变色、删除/重插及重排。无关蓝灯与中间空隙的探针保相同 T/R/N/M2、reservoir A、estimate、双 RGB bank 与显示字节。新位置恢复独立样本，旧位置的 DI 归零。2× 缩放下四类光源在距轮廓 224/232/240/248/256px 返回 1/.84375/.5/.15625/0，累积和直视 core 保原。2 路近光源 ROI 的 RMSE .007958、相邻帧变化 .001121，限该近场合成 fixture；远距斜边高光本轮有意截去。真实动效和整窗帧间隔留 #3 目视。

备份与收据：`/tmp/pion-before-light-local-B1JC3xiO/`。 `v3-local`、`v3-regression`（Vulkan RGBA/BGRA × Unorm/sRGB）、`v3-{old1,new1,new2,old2}` 及双入口 offline/locked `{gpui,raytrace}-build` 均有 exit 0。定向 shape/slots/sampling/dependencies/ReSTIR owner/math/material/Naga 分别 6/1/8/3/2/6/3/21。初轮 `v1-local` 的单码差来自中性媒体经过有色玻璃；显示中性容许 2 码，零 DI 与远区逐字节断言保持。

上一版预览启动于工作区 **5**，PID **1867849** / window **530**（wrapper 1867840 / launcher 1867841），exe SHA-256 `558062cf89f3c6481b27ccee5a29e05f4e49249c21b4d6a47ad5543f02cd95f3`。`/tmp/pion-light-local-preview-Cclt9up8/frame.log` 已确认 1714×1382 共享提交和业务关闭。新窗启动前后偏好 SHA-256 同为 `18b582458593d558c3c85cda673b0f9b7e4b96f5be6cb789c3c1715ebdb0a41e`（8 路、粗糙度 .11、保存网格 1、足迹 1、累积 512）；沿用现场状态。提交后复核两窗 PID/cwd/exe/hash/window 并仅正常关闭前任 1754167/522，`/tmp/pion-glass-refine-preview-VTKwFOAN/launcher.exit=0` 和 sidecar/输出关闭已核。该窗已在下面的继任预览确认提交后正常关闭。

### Bot 切换：保留附件玻璃细节

四个 Bot 的 0.24s 选择过渡同时改变上方点/接头和底部环 400 的颜色。窄轨、24px 边距、1714px 宽时，底环与附件中心相距约 141 逻辑 px；2057px 宽且输入框达到 1710px 上限时约 230px。两种布局的附件都在底环支持范围内。旧版每个变色帧一并丢弃范围内 raw MC 和 DI 历史，使已收敛的附件斜边回到单帧预算。

实时单灯范围、直接反光和前景 core 保原。raw 历史单列 MC 承担的次级源面交点，DI 已接管的一段排除；通过另一层玻璃、sheet 以及 thin/delta 路径继续记录。形状/位置/启停/增删及 Cross 保守检查旧新交点（含 miss）。有正功率且固定形状的常规灯仅变色/调功率时，接触证据含黑色灯本体；每 16px receiver 复用 flag 的两 byte，记录 4×8 子区的 MC 接触和本帧只读快照。脏光源本体所在的 32px bin 及未知记录保守退休，几何未变时借用第二张变更 bin mask 表示需要检查 miss 的灯。触发范围外或光学历史与该变化无关时保留 T/R/N/M2；无额外 GPU 分配。子区及 bins 的保守范围仍可能刷新少量邻点。

限定独显复测：2057×1382 条纹媒体、四块玻璃、闲置附件、实时 8 路/.11、足迹 1、有效网格 4、边宽 .015。按 Bot 1→2→3→0 四次选择，每次取四个过渡检查点及稳定帧。旧版过渡帧外圈 1018 个独立采样点均从 128 回到 8，修正后 **1018/1018** 保留原 T/N；内部 12 个探针 T/R/N/M2 相同。外圈显示与切换前相比的平均 RGB 码差从 30.05–30.09 降至 .001–.023（8 位，含真实反光变化）；环的直接本体换色，DI 历史与当前色相匹配。上述为合成输入与读回，实际窗口点击和帧间隔留 #3。此前局部调度计时表属前一版本。

备份、旧新 GPU 读回和定向构建收据：`/tmp/pion-before-bot-selection-S4MX4nqK/`（`rb` / `final`，四格式与局部移动回归、双入口 offline/locked）。新预览**工作区 2 / window 575 / PID 1963950**，wrapper 1963941、launcher 1963942；`/tmp/pion-bot-selection-preview-OFAx9DAe/frame.log` 确认 1714×1382 共享首帧，exe SHA-256 `9f317a06a73a8778910eb763addc26af310c0ea08c3c20ba8ca26aa4b1444cd5`。启动前后现场偏好同为 `e72473aae32ba72f08b3f398615ef5ec9cb5a7bbd3699da98d9455304b08a74b`；与合成档位分别记账。双窗身份复核后正常关闭 530，`/tmp/pion-light-local-preview-Cclt9up8/launcher.exit=0`，sidecar 退出及输出已关闭。575 在下次替换时正常退出，#21 保持原 owner。

### 上一轮 F12 采样上限与预览

当时实时路径/帧 2–64（默认 2），玻璃累积步进 1–128（默认 8）；两者均沿原整数滑条、快照与确认保存。16 帧实时上限、8 个 DI 新候选、网格与玻璃截面保持。四格式 Vulkan 读回覆盖 33/64 路的首帧原始 N；64 路静态锚点 16 帧达 N=1024。累积模式 fixture 的名义目标与步进均为 128 时，一帧达到目标，独立路径仍按已设预算 284。范围、临时文件存取、双入口离线锁定构建及 GPU 回归见 `/tmp/pion-before-sampling-limits-MXZWBVNQ/`。高档实窗耗时与用户报告的实时明暗分界另行验收。

上一版预览启动于**工作区 1 / window 590 / PID 2001153**（launcher 2001144、wrapper 2001143），`/tmp/pion-sampling-limits-preview-JtyPPrtY/frame.log` 已提交 1714×1382 首帧。启动前后偏好 SHA-256 同为 `e209157f9582e107fc9972fca8ff3fd96827947fbb8e6ca1f12b97f800358004`，现场 8 路/步进 16；exe `be4e9a3aa7cd414689316e38a899f3c26b61379db74139152c215fc3f16146f2`。核实双窗身份后正常关闭 575，前任 launcher.exit 0 / sidecar 与输出关闭已确认。590 在下次替换时正常退出。

### 实时媒体中心清晰度与 512 路上限

冻结前版可复现平面与倒角的清晰度跳变：anchor 在整格取样，显示端再插值相邻 anchor 的透射，细纹因此被空间平均。`shaders/planar_media.wgsl` 与 trace、reconstruction 共用几何证明：沿一个像素或整格足迹检查每个启用玻璃的 XY 轮廓、法线余量、前后面与深度次序。穿过一至两层分离平面时，透射按当前像素足迹四点读原始 sRGB 媒体；每层保两次物理 `(1−F0)`、入射偏置后的 Beer 距离及一次实例透射增益。相交、下层弯面、穿出有限平面或深度预算不足时使用本像素真实路径。反射在相同平面层间重建；前景光、曝光与主动背景模糊沿原顺序，带模糊时降噪参考保留已模糊的透射。实际 N/M2、DI 候选、程序化场景及累积模式保持。全量及区域重建绑定现有纹理和缓冲，无新增帧图像或 pass。

独显 Vulkan、128×64 条纹媒体，相同 8 路/帧、16 帧、足迹 1，以累积 grid 1 为参考：清晰材质下平面条纹对比度保留率，实时 grid 4 从 2.76% 到 99.70%，grid 8 从约 0% 到 99.70%；grid 4 显示线性 RGB RMSE 从 .11858 降到 .00405。粗糙度 .14 时为 99.23%；内倒角的 96 个点仍全部独立采样。单层、双层实例增益，遮住下层倒角的平面、曝光、主动模糊以及开启 Denoise/Firefly 的小足迹均有定向读回。限定条纹对照测透射细节，真实窗口外观与帧耗时留 #3。

F12「实时路径/帧」上限 64 → **512**，默认 2，旧值保持；累积步进仍为 1–128。独立 GPU 读回涵盖 65 路跨 lane 批次及 512 路×16 帧的真实 N=8192、有限非负 M2。四格式回归、Bot 切换、光源局部更新、临时偏好存取与双入口 offline/locked 构建通过。冻结对照 `calibrated.log` 与本版 `v3-*.log` / exit 在 `/tmp/pion-before-realtime-detail-7YpgXEZG/`。

预览 **工作区 3 / window 596 / PID 2110271**（launcher 2110263 / wrapper 2110262），`/tmp/pion-realtime-detail-preview-a1DxWBsq/frame.log` 有 1714×1382 共享首帧。exe SHA-256 `f3df9fa1c8145ad3807b29170281b31450ec7ee18352fa4142641fd3f61fbcf8`，启动前后偏好同为 `dd1c9b54af6844f6bab1f326fdfa7f376bb0068a1e9615558a5be9c3e22a6198`，现场 64 路、步进 128。首帧与双窗身份复核后仅正常关闭 590；`/tmp/pion-sampling-limits-preview-JtyPPrtY/launcher.exit=0` 且 sidecar/输出已关闭。596 在确定性材质预览接替后正常退出。

### 历史：同预算反射优化的 A/B

冻结上版与本版在相同非 CPU Vulkan 设备、fixture 和预算上交叉运行。成本场景为 2057×1382、4 块玻璃、15 灯加 Cross；一盏灯每帧移动 1px。每档预热 4 帧、取 24 帧，按旧/新/新/旧顺序重复。下表为两轮均值的平均和各轮 P95 范围；计时从 `render_into` 到已提交 GPU 完成，排除宿主布局、GPUI 合成、present 和源更新调用。两档的足迹、粗糙度不同，只比较同档新旧。

| 每站实际路径 / 粗糙度 / 足迹 | 旧 → 新均值 ms | 旧 → 新各轮 P95 ms |
|---|---:|---:|
| 2 / .09 / 2px，grid 4 | 17.19 → 14.73 | 21.47–21.83 → 18.15–18.34 |
| 8 / .14 / 1px，保存 grid 1、有效 4 | 17.64 → 15.31 | 21.87–22.08 → 18.89–19.20 |

质量另测：192×128、黑底平玻璃、彩色小圆盘/细环/斜圆端线，粗糙度 .09/.14。CPU f64 发光面积积分作参考（16×16 面元，2×2 像素足迹），读取解码到线性域的最终画面；只取距光源边缘 0.8–6px 的反射，排除直视核心。汇总第 1/4/8/16 帧，RMSE 按像素加权；相邻帧绝对变化仅用有前一帧的 4/8/16 帧；亮度项是各用例 ROI 的 `|实测总能量 / 参考总能量 − 1|` 均值。

| 布局 / 路径 | 反射 RMSE | 相邻帧变化 | 总能量相对误差 |
|---|---:|---:|---:|
| 原布局 / 2 | .013586 → .007958 | .003647 → .001121 | .332 → .403 |
| 整组平移 (1.75, 2.25)px / 8 | .015761 → .007881 | .003099 → .001348 | .196 → .400 |

误差与闪动整体下降，能量精度有代价：平移布局下 .09 细环第 16 帧边缘能量从参考的 78% 变为 34%。保留前景光源核心、透射和累积高精度对照；实际窗口的小高光亮度和帧间隔继续由用户判断。试过放宽邻站置信权重，能量误差仍约 .373，未采用，也未通过抬高反射强度调整读数。

源码备份及收据：`/tmp/pion-before-restir-refine-FHRRTLvJ/`。 `baseline-verified` / `verified` 为四格式硬件回归，`abba-{a1,b1,b2,a2}` 为独立成本，`held-{before,after}` 为第二布局，均有 exit 0；`cand-a` 至 `cand-g` 与 `trust-compare` 仅属探索。软件定向 Naga/AA/ReSTIR 数学 21/6/6；硬件另覆盖 66 个重叠灯 ID 的末尾绿/蓝发光、7/32px 平格内的小附件/足迹边缘和 3/5 路实际 N。两入口沿现有缓存 offline/locked 构建，`preview-build.exit=0`。

该阶段预览在工作区 **2**，PID **1754167** / window **522**（wrapper 1754158 / launcher 1754159），cwd 为本工作树，exe SHA-256 `e2964e607b5a707b5049314c6b5e50cb7817bb995f691c529bd234037a72b39e`。`/tmp/pion-glass-refine-preview-VTKwFOAN/frame.log` 确认 1714×1382 共享帧已提交、2880×2880 有限媒体、业务关闭。偏好启动前/首帧后 SHA-256 同为 `f77f501a7bf65b202a30664349bdc6c4404ccbb3dd77805cb5f4a08edee03fbe`：保存 8 路、grid 1、足迹 1、粗糙度 .14、累积预算 512。旧 2251049/2234 启动前均无活动身份，本轮未发关闭动作；其退出原因与收据仍独立。该窗口随后在逐灯局部采样预览提交后正常退出，见上文收据。

### 初版实时 ReSTIR 的限定 GPU 与成本快照（历史）

`/tmp/pion-restir-gpu.log` 及其 exit 0 为初轮，运行 32.24s；`/tmp/pion-restir-gpu-2.log` 及其 exit 0 为 37.10s 的非 CPU Vulkan RGBA/BGRA × Unorm/sRGB 四格式收据。旧累积 fixture 显式设 Realtime=0；新检查覆盖 2 paths 下 N≤32、M2 finite、M 有界、header、仅 UI 重绘时 raw 与 phase 保持，彩色微小 Disc/Ring（.09/.14）、光源移动与关停、另一玻璃遮挡及揭开、self Cross、模式 0↔1 保 284/reset N、raw 只读及 delta 保 T。`/tmp/pion-restir-gpu-final.log`/`.exit=0`（24.71s）及 `/tmp/pion-restir-gpu-closure.log`/`.exit=0`（25.90s）补齐 2px thin receiver 无 site 时保留原光学反射；正常/未知测试收尾分离。初轮 Naga 曾因 WGSL 保留字 meta 失败，见 `pion-restir-shaders.log`，修复后所属 focused 收据通过。

成本 fixture 为 2057×1382、2 warm + 10 个移动光源帧、4 玻璃、15 光源及 Cross、checker256、grid4、footprint2、roughness .09、blur .15、denoise off、firefly 1。CPU `render_into` mean 1.789 / p95 max 2.616 ms；CPU+GPU+wait wall mean 11.117 / p95 max 16.192 / min 9.901 ms。此为合成 fixture 成本，GPU timestamp、FPS 与实际窗口数据另计；60 Hz、实际外观和性能待真实 GPUI 用户验收。先行 grid2 未设实时下限的成本在 `pion-restir-gpu-closure.log` 为 22.605 ms（p95/max 23.913），因此实时引入 4px 有效 MC 下限，原配置精度保持供累积对照。`pion-realtime-grid-gpu.log` 初轮因旧测试仍读取已变共享像素的负 owner marker 而失败；改读真实 canonical anchor 并保 N/M2 断言。最终 `pion-realtime-grid-gpu-final.log`/`.exit=0`（25.74s）四格式通过；saved grid4/active4 的 CPU+GPU+wait mean 13.835、p95/max 14.529 ms；saved grid2/active4 为 mean 13.880、p95/max 15.523、min 12.413 ms，CPU return mean 2.277 ms。两组各 2 warm + 10 动态帧，持续 source 变更实际推进 phase，原精度与 284 累积预算保持。此为合成 render+wait 成本，实际 GPUI 合成和呈现未包含。所属 offline locked 构件见 `pion-realtime-grid-{build,standalone}.log`/`.exit=0`，定向 quality/panel/shader 见同前缀 3/18/21；早先 math/owner/appearance/Store 的 4/2/2/7 见 `pion-restir-*-final.log`、`pion-restir-preferences.log`。历史收据均守所属快照。

先行预览 PID2229884/window2233（workspace3），wrapper2229869/launcher2229870，exe hash `daba2cc980be6ada8e8576e0725c4418c0450392a3e3d810f5e6b8616d7bfce8`，见 `/tmp/pion-restir-preview-1794940551.log`；1714×1382 shared submission、2880×2880 有限媒体、EV0、Agent/business disabled 已核。仅在该新帧提交后重核前任2036355/window2213、cwd/exe/hash f400559c…并正常关闭，`/tmp/pion-active-preview-1794935342.exit=0` 和 sidecar exit/stdout close 已核。该阶段的最小4px优化预览 PID2251049/window2234（workspace3）、wrapper2251040/launcher2251041，实际 cwd 本工作树，cache exe SHA-256 `d78fba3a2fea2dc941f6e88b1e8e4bd1bf1893c14d692262b4c910f38d9a9a83`；`/tmp/pion-realtime-preview-1794941091.log` 已核 1714×1382 shared submission、DiscreteGpu、同2880媒体/EV0与业务关闭。启动及首帧后偏好 hash 均 `9792712fb0f26f94a806d5f2cfae3ca5090e0c3c1876c181fa1c37c84a866890`；原 saved grid2 / glass_samples512 保持，缺 realtime/path 键只取 true/2 内存默认，有效MCgrid4。新帧提交后重核前任2229884/window2233、cwd/exe/hash daba2cc…并仅请求该实例正常关闭，其 `/tmp/pion-restir-preview-1794940551.exit=0`、所属进程退出及 sidecar process-exit/stdout-close 已核。该实例最终退出缺 `/tmp/pion-realtime-preview-1794941091.exit` 收据；#3完整实机外观/交互及#21旧未知287205保原。

## 历史：实际区域 GPU 管线（实现与限定验证）

用户明确继续实际区域 GPU 工作。32px source bitset 记录实际 UI 平面交点（含 miss），source overflow 独立；每个 16px receiver 以四个 u32 保存裁剪后的几何查询 bbox，另守 overflow/unknown，长几何射线保留几何依赖且独立于 source mask。CPU `geometry_dirty` 独立投影旧新范围。bbox 跨区依赖可保守扩大；历史依赖覆盖已采路径，未来路径沿有界探索、Resample 和未知 fallback，局部 change 帧暂停无关探索。

依赖 storage 为 32 B header、2 word 前缀 mask、receiver stride `words+5`、control `24+4 queues+postmarks`（`5*cap`）；binding 19 与六个 compute storage、主/UI/light/private 176/48/64/288 B 保持。4K 依赖 36,419,776 B，另有独立 48 B INDIRECT buffer；storage COPY_SRC 复制派发参数。全分辨率 120 B/像素、半分辨率 16 B/半像素，加 adaptive 状态及上述资源合计 1,065,443,828 B，低于 1 GiB；driver、在途等另计。production 无新增读回、线程、timer 或 poll。

队列 0 按 8×8 相机 cells 压缩，仅对真实活动 block 间接派发，每 block 64 组；整数 grid 1–32 均支持，二维 dispatch 守 65535 单维上限。队列 1 display、2 composite、3 broad 使用物理 8px tile 和各自 halo，零 count 无执行。实际 sample 写入、source core 新旧范围与 geometry 直视范围标记 displayDirty；非 adaptive 沿原 status mark 仅更新活动项，无额外 summary/readback。

重建、downsample/H/V、composite、optical guide/ref、small/wide、R restore 均分区间接派发；最终 resolve 与 GPUI surface 保全屏。三个 apron 覆盖 coarse 9 anchor/Firefly grid 邻域、最大 48 half-pixel blur、双向滤波与插值；blur scratch 跨材质逐次重算。单持久 F32 guide；旧第二张 16 B/像素 guide 额度复用为 F32 cachedDisplay，总额仍为 120 B/像素。C 保存未滤波结果，small 用 f0，wide 写 cachedDisplay，coarse 末执行 R restore，T+F reference 用 f1；retained 查询依赖证明替代 oldGuide 比较，动态 EMA 保持，未知走保守路径。

媒体 trace 直接采现有 RGBA8 sRGB 源并 cover，硬件解码一次并沿用 alpha，无额外 image；非媒体场景仍全屏 raster。原图直接子像素采样与旧先栅格后双线性有近似变化，实际画质待验。缓存仅 GPU 验证 accept 后生效；显示参数、媒体、resize、强制色彩恢复或未知情况触发 full post，静态光源/几何变化走局部；Denoise 与 Firefly 开关即使 raw 未变也触发全 post 刷新。实际外观、性能、picker 及旧 287205 unknown 保 #3/#21；参数、许可和业务休眠保持。定向离线、实际区域派发与所属窗口收据如下，实际外观和性能继续待验；以下历史章节和收据守所属快照。纯UI重绘复用验证后的显示缓存，raw未变时省去seed和四个光追/后处理工作队列；光学导向也沿同一owner登记实际射线依赖。

### 当前活动区域限定收据

修改前恢复点`/tmp/pion-before-active-tiles-1794932418`；保既有工作树改动和用户参数。`pion-active-shader_tests-final.log`21项、`post_region__-final.log`1项、`sampling__-final.log`8项、`dependencies__-final.log`3项、`adaptive_status__-final.log`1项通过，路径均在`/tmp/`。两入口offline/locked构件为`pion-active-build-final.log`、`pion-active-standalone-final.log`，汇总`pion-active-build-final.exit=0`。未执行全仓/广域类型检查。

`/tmp/pion-active-gpu-verified.log`及`.exit=0`为当前实际非CPU Vulkan RGBA/BGRA×Unorm/sRGB四格式收据。512×512、grid4、真实反射强度0.4，粗糙度0.09无blur时，trace队列7/全场256个8×8-cell block，display/composite/broad为208/239/272（全场4096物理tile）；粗糙度0.14、blur0.25且Denoise/Firefly均开时为12及485/564/740。间接参数与列表由实际GPU buffer读取核实，底环和附件block未入trace队列，其真实anchor RGB/N及R/M2逐字节保留。局部与强制full post目标字节完全一致，raw历史同样不变；混合附件几何+远方源更新的局部/full对比亦一致。纯UI重绘四队列计数全0且画面保持。新counts限定该合成场景，未换算完整FPS或实际窗收益。

同入口保完整GGX/Snell/TIR/RR、有限媒体、艺术增益、独立统计、自适应idle/rearm、source容量增长、粗格map与bevel、实例、火花及光学残差矩阵；新增dense首射线miss处FG光源新增/移除核raw R及时更新，geometry长段遇source-only变更保留、geometry变更才退休，overlay source范围另标显示dirty。光学guide实际查询与统计查询共记依赖，未知保守。先行`pion-active-gpu-3`、`gpu-final`、`gpu-closure`各有所属成功收据；初轮`gpu`为dense候选halo过宽令旧sidebar位置额外采样，已沿真实footprint收紧；`gpu-2`揭示Denoise开关未使显示缓存失效，已补显示参数明确刷新，后续验证通过。早期`pion-active-compile`为测试helper遗漏新增geometry参数，编译接线后收口。上述运行时长仅回归用时，非实时帧率。

当前自有预览PID2036355/window2213（workspace2），wrapper2036346/launcher2036347，实际cwd本工作树、cache内`pion-native-dev` SHA-256=`f400559c56ea3ed971273d3979d181b2e4fe276b4dc7a3daa52f81ebbabb7a0f`。`/tmp/pion-active-preview-1794935342.log`确认1714×1382共享首帧，后续实测2057×1382、Vulkan DiscreteGpu、2880×2880有限媒体，Agent/business关闭。显式参数hash启动前/首帧后均`a7cabbe281d63b471f5c91a3952c9f8c2c944e9db8b45427e35c6daeb2f96115`，未改原设置。先核新帧与双方PID/cwd/exe/hash/window，再仅对前任1892499/window2197发送正常close；其`pion-partition-preview-1794931835.exit=0`及实际sidecar exit/stdout close已收口。当前最终退出独立等待`pion-active-preview-1794935342.exit`。旧GPU287205及#21保原owner，未干预。

全程无截图/系统输入/剪贴板、业务、联网安装/新依赖、提交或推送。实际背景、快速hover/形变/选择期、不同窗口与真实帧代价继续#3；最终resolve/GPUI全屏与已采依赖的保守跨区更新均保原范围。

## 历史：局部分区与粗格重建

canonical anchor 与共享像素统一保边插值，fine/bevel 直显，raw N/M2 只读；光源 storage grow 同时重绑 trace 与 reconstruction。旧 anchor 直显断层与 grow 绑定遗漏涉及单像素黑点，截图的实际成因待实机确认。

binding 19 复用为依赖 storage，旧 LUT 身份保持退休；32px 源平面 bins、16px receiver bitset 记录实际 UI 交点含 miss 与 Z=0..0.5 查询段 XY 覆盖，屏外交点用 overflow，超过 64 bins 的长段用 wildcard。CPU 分别投影光源与几何旧新 bounds，任意变更命中 wildcard 退休对应历史；dirty 和四个 8px 活动子位驱动 prepare/status，仅标实际 N，保留已收敛无关 tile。光源颜色、功率、姿态变化仅唤醒；global reset、谱变化、媒体、viewport、材质未知保守处理。关系覆盖已采历史，未来路径继续依赖探索、Resample 和未知 fallback。

实际 device/adapter 准入六个 compute storage buffer，宿主请求六个；privateStyle 288 B、主/UI/light 176/48/64 B 保持。4K 依赖 buffer 33,308,256 B，与图像 1,029,024,004 B 合计 1,062,332,260 B，低于 1 GiB；fixed、driver 和在途另计。无新增线程、timer、device.poll 或额外 readback；prepare 成本未测，13 timing 槽保持。原始历史与活动掩码已有定向GPU收据，实际视觉、局部性能、OS picker 及旧 287205 unknown 沿 #3/#21 独立验收；以下收据各守历史快照。

重建格式有一项边界：独立的平坦 fine 样本若恰在 canonical anchor 坐标，会与共享 anchor 一同插值；其 raw N/M2 保留。几何跨出固定 Z 栈走全局保守重置。修改 adaptive 开关/阈值/最低路径时重激活子块，保留 raw 统计；正常帧保原每8帧有界探索，局部变更帧仅唤醒依赖。全屏 GPUI/最终合成仍沿原 surface，分区目标为光追历史与投样。

### 本轮限定收据

修改前恢复点 `/tmp/pion-before-partition-fix-1794929160/`；保留既有改动、显式参数和未知owner。`/tmp/pion-partition-shader_tests-final.log`21项、`sampling__-final.log`7项、`dependencies__-final.log`2项、`adaptive_status__-final.log`1项通过；生产WGSL、固定Z越界回退、独立旧新mask及GPU状态源码均在所属范围。两入口offline/locked构件为`/tmp/pion-partition-build-final.log`/`.exit=0`和`pion-partition-standalone.log`/`.exit=0`。

`/tmp/pion-partition-gpu-5.log`及`.exit=0`为实际非CPU Vulkan RGBA/BGRA×Unorm/sRGB四格式收据，9.35秒为该回归运行时长。256×256 fixture在grid1/8下，顶部源功率/颜色改变使实际N128→16；底环与附件保持N128，raw RGB/N/M2逐字节一致。源移动旧新区域、移除/新增的先前miss、稳定ID重排、post-only EV、单源扩容后新增非anchor core均通过。生产dependency probe核屏外overflow、长段wildcard、有限bin与旧新miss隔离；粗格重建probe核暗anchor连续、全黑保黑、ID/法线/深度边界、奇数尺寸、真实core及raw只读。adaptive单独校准用reflection gain0隔离高亮MC方差，核提前idle、局部源改动保无关统计、最低路径/误差重激活及关闭adaptive首帧继续投样；真实反射gain0.4的局部源变化由前述独立fixture覆盖。原完整光路/实例/四玻璃/bevel/降噪/火花矩阵同时通过；本轮probe未覆盖极端接近f32上限的HDR加权输入，实际画质与性能保持待验。

初轮`pion-partition-shaders`/`shaders-2`为新增测试调用参数缺失，`shaders-3`为旧source拼接断言及WGSL保留词active；修正后final通过。GPU初轮为storage struct最小绑定36低于WGSL对齐48，已用48并使分配按16字节对齐；`gpu-2`旧全局重置断言、`gpu-3`源边界恰碰32px bin的误判、`gpu-4`高亮adaptive校准64帧未idle均保失败收据。后续只调整对应新契约/校准fixture，生产反射默认值与原参数文件保持，最终`gpu-5`成功。

新自有预览PID1892499/window2197（workspace2），wrapper1892490/launcher1892491；核实cwd为本工作树、实际exe为cache内`pion-native-dev`，SHA-256=`74a9a280ab08e44343067486737f426b397e490642986a959ce0733f1a008575`。`/tmp/pion-partition-preview-1794931835.log`确认1714×1382首个共享提交，后续窗口实测2057×1382；Vulkan DiscreteGpu、2880×2880有限媒体及Agent/business关闭。启动前/首帧后显式参数hash均`f502a5e4c17b5b50e4bf29dad8813199531247c65f0b4972d657cfb68eb32217`，保原值且启动未写。最终退出等所属`/tmp/pion-partition-preview-1794931835.exit`。前任1719032/window2189在替换guard时已退出，未发关闭动作；其`pion-coarse-firefly-preview-1794927160.exit=0`和sidecar实际exit/stdout close独立收口。旧GPU287205保持原unknown，未干预。

本轮无截图、桌面输入/剪贴板、业务、新依赖/联网安装、全仓检查、提交或推送。实际背景黑点、动效/交叠、局部代价及picker/IME待#3；全屏surface合成与真实光路依赖的跨区变化继续按其范围处理。

## 历史：粗网格与亮点抑制

F12 全局 `trace_grid`（TraceGrid）为 1–32 整数物理像素，默认 8；`sample_footprint` 改名为相机采样足迹，范围 0.25–2、默认 1，控制相机抖动覆盖。全局 `firefly_suppression`（FireflySuppression）0–1、默认 1，独立于原 Denoise；RR 的存活保护调节路径概率终止和存活后 1/p 补权，亮点抑制独立执行。

粗网格保实际 GGX/Snell/TIR/RR：GPU 以 ceil(w/grid)×ceil(h/grid) cell、每 cell 64 lane 派发；每格 anchor 与四玻璃薄 bevel、不同 ID、footprint 边界细采样，平坦区共享 anchor。帧内 wide 射线按真实 N/epoch 轮换位置，跨几何回 anchor 细采样。raw `base.a=0` 标记共享未追踪，`reflection.a=-(anchorLinearIndex+1)` 保存显示引用；实际 anchor/fine 的 N>0 与 M2 保持，自适应仅读实际样本，绝不复制 N。grid=1 保原 dense 模式；grid 变化时全清，几何及 UI 光源变化按已采依赖局部退休，post-only 保 raw map/history，媒体及动态未知保守处理。

显示残差使用 median/MAD 和 uncertainty 抑制正向离群亮点，稳定 N≥128 且低误差的高光与 reference 真实 core 受保护；raw F32 T/R/N/M2 保持未裁剪。Denoise 关闭而抑制强度为 1 时，两次 scratch pass 仅抑制异常；强度 0 旁路。无新增图像：复用 f0/f1，顺序为 raster → trace → display T/R 重建 → 原 composite/blur → coarse T + 全分辨率 F reference → 火花/denoise → R/F restore → resolve。coarse 省去 full-resolution 双路径 guide，廉价 primary intersect 几何 guide 仍全分辨率；前景 F 单独全分辨率相加，GPUI 与直视 core 保持清晰。

privateStyle 288 B，`limits.z` 为 grid、`.w` 为抑制强度×1000，`adaptive.w` 为 denoise flag；主/UI/light 保 176/48/64 B。workgroup storage 新增约 6.1 KiB，实际设备要求至少 8 KiB；F32 指针画面至多 2²⁴ 像素，原 1 GiB 图像预算与 4K 门保持。小光源 MIS 本轮尚待实现；高频背景、极小镜面高光、动态画质及性能待实际验收，暂无 FPS 倍数承诺。以下限定构件、合成 GPU 和窗口收据均限所属历史快照；当前源码的实际画质与性能待验。

### 当前粗网格限定收据

修改前恢复快照 `/tmp/pion-before-coarse-firefly-1794925306`；全程保工作树原改动、原显式参数文件和未知 owner，无提交/推送、截图/系统输入、业务、新依赖或全仓检查。首轮 `pion-coarse-firefly-shaders` 的旧残差字符串及WGSL vec2i(u32,u32)构造错误分账保留；改为显式vec2u→vec2i并更新实际残差语义后，`/tmp/pion-coarse-firefly-shaders-final.log`21项含生产Naga通过。模型 `pion-coarse-firefly-panel`18项、`quality`3项、`appearance`2项、`ui_style`1项、`store`7项通过；offline/locked构件见`pion-coarse-firefly-build-final.log`、`standalone-final.log`及`build-final.exit=0`。

`/tmp/pion-coarse-firefly-gpu-final.log`和`.exit=0`为实际非CPU Vulkan RGBA/BGRA×Unorm/sRGB四格式收据，先行`pion-coarse-firefly-gpu.log`亦正常退出。128×64全平面相同16路径预算时，grid1/4/8/16/32的实际rawN总和为131072/8192/2048/512/128；32预算则262144/16384/4096/1024/256。grid8实际8064像素仅持N0+anchor引用，128个anchor持真实N/M2，显示重建不增加独立样本。此平坦矩阵8×8为1/64路径，额外引导/细边/重建成本独立，未推断FPS倍数。常量场重建与dense目标平均green-byte差约sRGB3.41、Unorm3.39，限该合成场；post-only EV/抑制保raw/map逐字一致、新媒体/源清旧历史、非anchor像素小光点全分辨率、源移除无残影及四玻璃薄bevel/ID隔离通过。

同一fixture接生产denoise shader的16×16独立probe：HDR64孤立不确定亮点在抑制1时低于.9，0强度保64；reference真实core和低方差稳定峰保64±.04，denoise启用后邻域亦未灌入大峰，异材质/法线/深度隔离，负marker沿anchor取不确定度，输入raw历史与M2字节保持。独立`/tmp/pion-coarse-firefly-gpu-closure.log`及`.exit=0`另核粗网格自适应真实闲置与源变后唤醒/新N32，四格式通过；该后补仅测试源码，生产与预览构件保持相同。

新自有预览PID1719032/window2189(workspace4)，wrapper1719016/launcher1719017；实际cwd本工作树、cache内pion-native-dev实际exe SHA-256=`8e4bd47554541f8423145a69528631dcf5e3c0a64d08c0170e86371b516193b6`。`/tmp/pion-coarse-firefly-preview-1794927160.log`确认1714×1382 shared帧、Vulkan DiscreteGpu、2880×2880有限媒体和Agent/business关闭。显式参数文件启动前/首帧后hash均`1ed02d25d729df000df1614bbec1ede71c37414a5037752ce35bbbcf4241be77`，未重置原值；新增缺键沿内存默认grid8/抑制1，启动未写回。最终退出独立等`/tmp/pion-coarse-firefly-preview-1794927160.exit`。替换guard核新实例时前任1566488/window2183已缺，未发送关闭动作；其原`pion-bars-picker-preview-1794923039.exit=0`及实际sidecar exit/stdout close独立收口。旧GPU287205仍归原unknown账本，未干预。

当前实际背景/小镜面高光、动态/交叠画质、不同尺寸与设备性能及OSpicker/IME继续留#3；未完成DLSS RR、UI小光源MIS或真实重投影，不以本轮近似重建和合成probe代替这些范围。

## 历史快照：本地输入框范围

统一入口仍为 `scripts/dev-native.mjs` → `native/gpui`。GPUI 管理一个 Wayland 窗口，`composer_view.rs` 复用固定版本 `gpui-base` 的 `Textarea`、编辑状态和 Button，提供底部胶囊、加号、分隔线和暖金发送按钮。草稿仅存内存；Enter 与发送保持本地禁用并保留正文，输入框上方状态提示及占位行退出，发送与异常仅保必要的固定诊断日志；Shift+Enter 沿现成组件换行，IME 标记态拒本地提交；附件按钮经明确点击打开真实系统文件选择器，仅在内存保存本地路径结果。参考图仅供视觉参考，无图片或字体捆绑。

曝光默认 EV 0、光学边宽默认 0.005、反射强度默认0.4（0–4）、反射粗糙度默认0.1、采样足迹默认1物理像素（0.25–2），Bloom 与 halo 链保持退出；启动与 F12 恢复默认同源。输入框通过共享布局尺度放大 1.5 倍：最大宽 1710、最小高 102、正文 24、按钮 57/66，外围 24px 边距保原，窄窗沿可用宽度收拢；原 Textarea Entity 与 IME 坐标随真实布局保留。

Agent、认证、模型、附件字节读取/准备、发送、上传、PTY 和业务派发继续关闭。显式路径校验、Node 诊断 sidecar、休眠业务 owner 及各自关闭屏障保留，probe 路径保持无图形初始化。

## 历史快照：栏位尺寸与附件选择态光源

侧栏两模式宽88/312 ×4/3为约117.33/416 logical px，原宽度过渡和窄窗可用宽度约束保持；顶栏52×7/4为91 logical px，36px最小化按钮、4px forced-colors点均按新高度居中。玻璃和光源继续采用prepaint实测bounds，零外inset/圆角、正bevel、厚度/深度及Composer Entity/草稿/IME保持，文字和按钮本体尺寸沿原。

`GlassButtonState::emission_power`仅据原picker选择状态与forced-colors输出0/1，Root继续提交同一glass/pose的`Some(UiEmission { power:0 })`常态快照。hover、按压及归位动画均不点亮HDR源；真实start返回请求ID后随180°选择态启用，真实选中/取消立即关光再归0。失焦和减少动效保持真实选择状态；forced-colors始终0；unknown保原请求/源状态并停止忙动，不推断已完成。GPUI白十字始终保原，普通光源和真实玻璃受光保持，未重启Bloom/扩散场。

限定收据：`/tmp/pion-bars-picker-sidebar.log`3项、`topbar.log`2项、`controls.log`3项、`system.log`2项通过，包含尺寸倍数/实测玻璃、controls垂直居中、闲置hoverpress无源、选择/reduced有源、forced无源及归位前关源/unknown原状态和原picker pending屏障。`pion-bars-picker-build-final.log`为获准offline/locked GPUI构件。`/tmp/pion-bars-picker-gpu.log`及`.exit=0`为实际Vulkan四格式合成收据，新增相同玻璃保留的core功率0→1→0实际呈现归零/点亮/再归零检查，原全光路/采样/实例/denoise矩阵同步通过；该合成检查未调用OSpicker。完整手动picker、视觉和性能仍留#3。

新自有预览PID1566488/window2183(workspace2)，wrapper1566475/launcher1566476；实际cwd本工作树、cache `pion-native-dev` exe SHA-256=`7aaba717f28f3d25395eedadb8faf4871a3322e0a62bb4e84a40615368b7e14c`，`/tmp/pion-bars-picker-preview-1794923039.log`确认1714×1382共享提交、Vulkan DiscreteGpu、2880×2880有限媒体与Agent/business关闭。参数hash启动前/首帧后均`cdb3822cc5ce9086bef55d1998185cc15711e1cba2a8460167277e3edf5acd80`，未重置原配置；新最终退出独立等`/tmp/pion-bars-picker-preview-1794923039.exit`。替换guard核新实例后发现前任1531488/2178已缺，未发送关闭动作；原`pion-full-raytrace-preview-1794922107.exit=0`及sidecar实际exit/stdout-close独立收口。旧GPU287205继续所属unknown账本，未干预。无截图/系统输入/业务/新依赖/全仓检查/提交/推送。

## 本轮完整光追回退

目标为完整随机光追：GGX VNDF 实际反射射线、Snell/Beer/TIR 续射、有限 Z=0 媒体平面与 Z=0.495 UI core 平面真实交面，以及 opaque NEE、雾和 RR；RR 三个质量控件恢复。强度 0–4 默认 0.4，仅增益反射辐射，物理 Fresnel F0=0.04、T 路径概率和 RR 独立；每块玻璃首次 T 与首次 R 分别应用一次所属倍率。附件自身 Cross 从实际 R 段排除，本体及对其他玻璃的照明保持。源空间扩散、漫反射和解析反射近似退出，Bloom 与 halo 链继续退出。

独立采样、自适应、稀疏实例、持久化及侧栏、顶栏、附件 180° picker 保持；base.a 持 N，reflection.a 持同路径 T+R 的总 RGB M2，legacy R 历史保存实际光学反射与直视前景 core F，F 保持独立于玻璃模糊和 tint，Welford/Chan 与未滤波 F32 历史保持。guide 使用确定性 T 与首次 R 特征，完整 GI 继续待扩展。六条 Scene Ramp 原 ID 保留；退休 JSON 键 `source_diffuse_range`、`source_diffuse_ramp`、`diffuse_range_ramp` 按未知原始数据保留，确认保存亦保留且不应用。privateStyle 为 288 B，主/UI/light 分别保持 176/48/64 B，shape.w 保留为零。旧 unknown owner 与 #3/#21 待验事项保持。本轮源码与限定离线构件已检查，GPU 回归及新预览沿实际收据记录，外观和性能继续待用户；以下所有旧快照描述及收据限其原范围。

### 本轮限定验证与预览

用户明确回退漫反射、源扩散和反射近似，并确认保留独立采样、自适应、逐实例参数及持久化；侧栏/顶栏/附件 UI 和 180° picker 姿态保持。按函数恢复 `552323a1` 的完整光路，保当前采样与实例闭包；修改前临时恢复快照为 `/tmp/pion-before-full-raytrace-rollback-1794920360`，全程定向修改，无整体 git restore、配置重置、提交或推送。

`/tmp/pion-full-raytrace-shaders-final.log` 21 项含生产 Naga、`pion-full-raytrace-panel-final` 18 项、`editor-final` 7 项、`appearance-final` 2 项、`ramps-final` 4 项、`ui_material-final` 3 项、`ui_style-final` 1 项和 `pion-full-raytrace-store` 6 项通过；首次 panel::tests filter 命中零项，已改为实际 panel:: 定向运行。offline/locked 两入口构件见 `/tmp/pion-full-raytrace-build-final.log`、`pion-full-raytrace-standalone-final.log`，build-final.exit=0。初轮重复常量及已退休函数字符串断言失败保原 `pion-full-raytrace-shaders` / `shaders-2` 范围；当前 final 通过。

`/tmp/pion-full-raytrace-gpu-3.log` 及 `.exit=0` 为本轮实际非 CPU Vulkan 四格式 RGBA/BGRA×Unorm/sRGB 收据。真实随机镜面命中彩色有限源，512 条同流路径下 strength=0/.4/1/4 的 T 恒 `[.19510578,.19953346,.20103155]`；受保护前景 F 为 `[1.2,2.4,4]`，默认 .4 的 R+F 为 `[2.1829946,4.410737,7.3761153]`，以各档 R-F 核线性。后层反射/独立 T、有限媒体、实际 N/M2、局部历史、late-error、cap/idle/adaptive 状态、实例继承/亮度/前景 post opacity1+blur、方形 sidebar/topbar bevel 均通过。源扩散/profile/解析反射 probe 已退休；原设备、图像预算和 unknown owner 保。

恢复完整 Fresnel/RR 后 quiet 也有真实 MC 方差，原零噪声提前收敛前提退出。`pion-full-raytrace-gpu` 与 `gpu-2` 的 exit101 均保旧 fixture 收敛断言范围；仅该合成校准场显式设 reflection gain0、绝对误差 .04（生产仍默认 .002），quiet128 对 uniform192，bright 同样128、M2保持正值；后续收紧误差继续补采到实际 cap。全光路 checker 单路径 MSE sRGB1244.38→190.43、Unorm1243.96→190.98，限该合成场景；无完整实际 FPS/动态效果签收推断。

静态复核曾指出前景 core 在 T 会受玻璃 post 遮蔽，当前保原受保护 F/R 路由，无新增纹理或 pass。F 为直接有限交面发光，实际镜面继续追完整射线；统计始终为同样本总 T+R，导向中的 F 仅计一次。

当前新预览 PID1531488/window2178（workspace2），wrapper1531479/launcher1531480；实际 cwd 为本工作树，cache `pion-native-dev` 实际 exe hash `39db235f0ac819811c349cff7c7c41f69c16849998336ac8619d4f1b0177425a`。`/tmp/pion-full-raytrace-preview-1794922107.log` 确认1714×1382共享帧、Vulkan DiscreteGpu、2880×2880有限媒体与 Agent/business 关闭；随后窗口实测2401×1382。启动前参数 hash `682ab72662753c58469a19c683e6919fe53f4002dfe50bb958869c12cb271e68`，后续观察为 `431730335c33be061dbf1ed18a61ad29a0bd8731700354920ad7d8033da78d1f`，保实际变化，未重置或手工覆写配置、未据 hash 变化推断交互签收。新预览最终退出独立等 `/tmp/pion-full-raytrace-preview-1794922107.exit`。

替换核验时前任1435657/window2170已缺，未发送关闭动作；其原 `/tmp/pion-source-field-preview-1794919542.exit=0` 与 sidecar 实际 exit/stdout close 独立收口。旧 GPU287205继续原 owner/unknown，未发信号、重用或清理。完整外观、实际性能与 OS picker/IME 矩阵继续留 #3，旧未知实例留 #21。无截图、系统输入、业务调用、新依赖、全仓检查。

## 宽瓣镜面、漫反射与折射：历史快照

先前宽瓣镜面快照已有限定离线构件与四格式 GPU 收据；本轮源空间扩散的 GPU、新窗外观和完整性能继续待验。上轮纯漫反射将镜面成像移除，属于需求理解偏差；下方原收据保所属历史快照。

每块玻璃以同一 primitive、正 bevel 和连续法线计算 `ui_surface_response`：源空间扩散照明加 `ui_specular_surface` 镜面成像。镜面保反射方向与 Schlick Fresnel，针对已知前方有限 UI 光源一次解析 Gaussian 宽瓣预过滤；连续 CDF 和有限面积近似覆盖盘、环、胶囊与十字，掠射角域使用 SG 连续权重。粗糙度与源角展宽作正余弦卷积，lobe 跨地平线平缓衰减，无常量亮度底座；bevel 子像素按 `1-n.z^16` 连续加入同一 response，锐利镜面按实际像素足迹平滑接纳子像素求值。省略额外镜面 BVH、RR、shadow 和多跳。光追仅用于 Snell/Beer 几何折射，Fresnel 确定性衰减 T，TIR 终止 T；媒体仅在后方有限 Z=0 平面参与透射，前环境黑。旧 Hybrid 退出。F12 使用反射强度/反射粗糙度标签，旧 `reflection_strength` / `reflection_roughness` 键和用户值保留；强度直接为 0–4、默认 0.4，粗糙度 0–0.35、默认 0.1。旧 `hybrid_reflection` 读取时忽略，确认保存才清除其字段。旧 RR quality 字段及保存值保兼容，有界折射路径未使用 roulette，F12 隐藏对应三个控件。

表面光复用 legacy reflection texture 和 `PathContribution.reflected` 字段，包含真实镜面与漫反射；N/M2 统计 T + surface，guide 沿同一确定性折射路径相加 T 与各层 response。Glass RGB 作为漫反射 albedo，镜面独立于 albedo；改变 RGB 清统计，T 保持；静态 opacity、blur、EV、sharpen 和 display AA 调整保 HDR。任意光源 pose/power/color 变化影响全片表面光，保守重置全部统计；几何独立证明继续保守处理粗糙与未知光路。ABI、资源、亮度、厚度、贴边、实例继承及 owner 保持。

### 历史验证状态

当前源场自有预览PID1435657/window2170（workspace4）、wrapper1435640/launcher1435641；实际cwd本工作树，cache内`pion-native-dev`实际exe SHA-256=`f5bcacc3a18a23c77e98159393eb5cd0a9129c384e1c7346ec071bc42cad3120`。`/tmp/pion-source-field-preview-1794919542.log`确认1714×1382 shared提交、Vulkan DiscreteGpu、2880×2880有限媒体、原参数EV0、Agent/business关闭。启动前/首帧后偏好hash均`cb56b55ae45fd4f7a7c3c0a526af8e481a64e941264ca34af4d577556e18c2a8`，未重置原配置；旧错曲线原数据保留，新源曲线缺键在内存沿默认。当前最终退出独立等`/tmp/pion-source-field-preview-1794919542.exit`。

新帧正常后实核前任PID1336488/window2139的cwd/exe/hash0f7e…及实际窗口关联，正常关闭仅该实例；原`/tmp/pion-edge-curve-preview-1794916918.exit=0`，log已记sidecar实际exit/stdout close。旧GPU287205继续原owner/unknown，未发信号或重用；其他窗口保持原样。当前源场视觉、curve交互、实时成本和OSpicker仍待用户，合成GPU/初始化窗口与这些验收分别记账。

本轮用户经明确提问选择“扩散光本身也可见，且照亮玻璃中心与倒角”。当前改为共享源空间场：15个普通源同时提供可见柔光与玻璃受光，附件Cross仍不扩散；曲线不再乘玻璃角度受光结果，有限源2.5D近似省略遮挡/GI。字段法线无关；前景F进入原受保护light/R通道，玻璃blur/tint保F，第二层实际透射到的发光仍归T。总样本统计仍是T+R（R含surface+F），无新纹理/pass/线程。旧 `diffuse_range_ramp` raw保留且inactive，新 `source_diffuse_ramp`为源辐射profile，`source_diffuse_range`为逻辑px范围；末1%共同平滑归零。

限定收据：`/tmp/pion-source-field-shader-final.log`21项含Naga、`pion-source-field-panel-final`18、`appearance-final`3、`ramps-final`5、`ui_material-final`3、`pion-source-field-store`6均通过。offline/locked GPUI与独立入口构件为`/tmp/pion-source-field-build-final.log`、`/tmp/pion-source-field-standalone-final.log`。初轮已退休source字符串契约失败保`pion-source-field-shader_tests`及相应final初轮范围，更新实际Source/F语义后当前21项通过。

`/tmp/pion-source-field-gpu-final.log`及`.exit=0`为当前RGBA/BGRA×Unorm/sRGB四格式非CPU Vulkan收据，先行`pion-source-field-gpu.log`亦exit0：无玻璃位置可见柔光而纯core函数保持几何；相同位置flat/近90°/背向normal收到同一字段值；XY/Z有限支撑、源曲线/range归0仅关场而core/spec保、源色/功率线性、范围归一化与世界位置生效、三插值/精确节点、无效shape关闭场。实际post target绿色通道验证opacity=1及blur切换仍有前景F，instance range0后源core留而柔光关，range-only改动真实上传并清统计。原镜面/有限媒体/采样/denoise收据同时通过；强度0/.4/1/4时原F从T移入R，T恒[.19188535,.19623995,.19771333]，R0为F=[1.2,2.4,4]，以R(strength)-R(0)核镜面线性。图像/帧预算不变，F32未滤波估计与原N/M2保持；此合成scope独立于实际外观/实时性能/OSpicker验收。

旧 surface-curve 快照的自有预览PID1336488/window2139（workspace2）、wrapper1336479/launcher1336480，实际cwd本工作树、cache内`pion-native-dev`实际exe SHA-256=`0f7e061c0ff13f166b23fe83a40ae252a68a5da16c0bffcbeb2ea112195e3e59`。`/tmp/pion-edge-curve-preview-1794916918.log`确认1714×1382共享surface提交、Vulkan DiscreteGpu、有限2880×2880媒体、原偏好EV0、Agent/business关闭。启动前/首帧后偏好hash均`37fac66338cb14d107ecb2d45d849e162f499ce894c7694fe60ba34ff9574d29`；原文件未重置，第七Ramp缺键只读默认。当前预览最终退出独立等`/tmp/pion-edge-curve-preview-1794916918.exit`，真实picker、曲线交互与截图对应外观待用户。

新帧正常后实核前任PID1214578/window2056 cwd/exe/hash1d42…与窗口关联，正常关闭仅该实例；所属`/tmp/pion-reflection-continuity-preview-1794913734.exit=0`，log记录sidecar exit/stdout close。旧GPU287205仍保原owner与unknown，所有新收据与该旧实例独立。

旧快照“媒体边缘反射／漫反射范围曲线／附件选择态”收据：`/tmp/pion-edge-curve-shaders-final.log`21项含Naga、`pion-edge-curve-model`5项、`pion-edge-curve-panel`18项、`pion-edge-curve-ramp_editor`7项、`pion-edge-curve-ui_style`1项、`pion-edge-curve-store`6项、`pion-picker-half-turn`6项通过。offline/locked GPUI与独立构件见`/tmp/pion-edge-curve-build-final.log`、`/tmp/pion-edge-curve-standalone-final.log`。第七条全局曲线缺键时为中性倍率1，SceneRamps原6与Renderer UI曲线分开；352 B上传和7曲线持久化/取消回滚保节点ID及cursor。

`/tmp/pion-edge-curve-gpu-final.log`与`.exit=0`为旧 surface-curve 快照的非CPU Vulkan四格式收据：生产helper对有限后方Z0镜面在35°前向R=0、60/75/89°时接纳[.1,.2,.7]媒体，符合Schlick与强度；反射中心越界.25px时卷积足迹仍有[.047661427,.095322855,.33363]，黑外域只算一次，无额外coverage压暗。Global Ramp三插值及精确节点边界对齐ScalarRamp，距离映射独立核近/.25/.5/远，zero Ramp仅消Diffuse且Spec保；slot1自有Cross在真实frontZ=.475的Diffuse/Spec均0，白glyph direct core与slot0受光>0。原低成本UI镜面/profile/强度T独立/后层/N M2/adaptive/denoise及正bevel检查继续通过。介质镜面为有限平面解析取样及至多49 texel有界滤波，省略额外遮挡/多跳及自身内部路径，完整外观/性能另验。

失败分账：初轮旧源码契约在去掉中心硬裁后更新；新GPU探针曾使用WGSL保留字target，局部creation/command validation scope补齐后明确定位，相关零输出未作生产通过证据。改名后Constant边界用四舍五入的world distance与精确t=.5比较失败，现将几何坐标映射与精确曲线节点分别验证；这些初轮`pion-edge-curve-gpu*`失败日志及所属exit101保留，最终以上述final收据为准。全程无窗口截图/系统输入或真实picker调用、新依赖/联网、全仓检查、业务、提交或推送；真实picker选择/取消/归位与最终视觉继续待用户操作。

新自有预览PID1214578/window2056（workspace1），wrapper1214569/launcher1214570；实际cwd为本工作树，cache内`pion-native-dev`实际exe SHA-256=`1d42fdf30483aec494f0d56db84c4827ad0605ad7e65134c308123f116998346`。`/tmp/pion-reflection-continuity-preview-1794913734.log`确认1714×1382共享提交、Vulkan DiscreteGpu、2880×2880有限媒体、原配置EV=1、Agent/business关闭。启动前/首帧后偏好hash均`f00c9e4ca2d2b337e0cc3b7cbd0d5926aac6e901d76c2cb0e8b45ed7ea752a9c`，原用户强度/粗糙度/亮度/曝光与实例参数沿源恢复，本轮未重置文件。新实例最终退出独立等`/tmp/pion-reflection-continuity-preview-1794913734.exit`，实际裁切观感及实时性能继续待用户确认。

新帧成功后，再核前任PID1149073/window2033的cwd/exe/hash732a…与真实窗口关联，已仅向该身份发正常关闭请求，原`pion-diffuse-preview-1794911910.exit=0`，log记录sidecar exit/stdout close，旧PID随后已缺；旧GPU287205及所有其他窗口保持原样。原纯Diffuse窗口所属日志/退出凭证保下文历史。

当前源码收据：`/tmp/pion-reflection-continuity-shaders-final.log`的21项（含Naga）与`pion-reflection-continuity-panel.log`的18项通过；offline/locked两入口构件见`/tmp/pion-reflection-continuity-build-final.log`、`/tmp/pion-reflection-continuity-standalone-final.log`。`/tmp/pion-reflection-continuity-gpu-final.log`及`.exit=0`覆盖实际非CPU Vulkan四格式RGBA/BGRA×Unorm/sRGB：横跨0至近π/2倒角法线、质心N·L转负后有限宽瓣仍连续贡献；镜面峰随view/normal移动、粗糙0准确core投影、小源profile单峰无离散副本；零面积/功率归零、色/功率/强度线性；细区间/细环数值保持正值，世界坐标退化线仍局部；black albedo隔离镜面R仍>0，强度0/.4/1/4下同512路径T保持[1.3918854,2.59624,4.1977134]，默认.4时R=[.48000002,.96000004,1.6]；后层镜面沿折射吞吐计入且T独立，实例继承/亮度/正bevel及既有N/M2/自适应/denoise通过。先行`pion-reflection-continuity-gpu`四格式亦通过，后加数值/窄镜面子像素与近平行安全过渡后收据以上述final为准。所有扫描均为合成离屏target，省略窗口截图/系统输入、全仓检查、新依赖/联网与业务调用；无实测FPS承诺。环薄极限、胶囊帽、旋转非均匀十字协方差及掠射SG均保有限近似。

上轮纯漫反射历史预览PID1149073/window2033（workspace2），wrapper1149064/launcher1149065，实际cwd为本工作树，`/proc/1149073/exe`为cache内`pion-native-dev`，SHA-256=`732a080d76d0ae802b55ae8fe6afaa329ead86d739da938345478b59d9c02961`。`/tmp/pion-diffuse-preview-1794911910.log`确认1714×1382共享surface提交、Vulkan DiscreteGpu、2880×2880有限背景与Agent/business关闭；新实例最终退出另等`/tmp/pion-diffuse-preview-1794911910.exit`，当前仅验初始提交。启动前/首帧后偏好hash均为`0f7d5096fdc68d0e426e85a4f442c989160ca352ec873adeb1544f416b888e5f`；后续观察源已为`a8df7a84a4955608ee735338dc3932a77ed0bf3508b2929b16ff1971ccb0072e`，保实际变化，未手工重置或覆写参数文件，亦未据此推断交互签收。媒体原hash保持`60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。

前任PID1016545/window1936在本轮替换动作前已退出，`/tmp/pion-continuous-bevel-preview-1794908357.exit=0`且原log记录sidecar exit/stdout close；本轮未发送关闭动作。旧GPU287205仍保原owner/exe hash `ef18ea3d63f86705222d1c67ee2c329001329a21818e60ede7315531a3b4aef6`，原`pion-curve-texture-gpu.exit`仍缺，未发信号或重用；新通过实例与该未知状态独立。

上轮纯漫反射限定收据：`/tmp/pion-diffuse-shaders-final.log` 21项（含Naga）、`pion-diffuse-integration` appearance 2项、`pion-diffuse-panel` 18项、`pion-diffuse-panel_layout` 3项、`pion-diffuse-glass_tests` 5项、`pion-diffuse-store` 5项均通过。GPUI与独立入口的offline/locked构件见`/tmp/pion-diffuse-build-final.log`、`/tmp/pion-diffuse-standalone-final.log`。

`/tmp/pion-diffuse-layered-gpu.log`及`.exit=0`为当前四格式RGBA/BGRA×Unorm/sRGB的上轮实际Vulkan非CPU设备收据：生产漫反射法线扫描连续/强度和源功率线性/粗糙度有效；强度0/.4/1/4时同512条相机路径T恒为[1.3918854,2.59624,4.1977134]；前层漫反射为0时仍接纳沿折射到达的后层表面光，且改后层强度保T；albedo修改清统计而T保持，实例继承、源亮度/无halo、直角栏正bevel/法线/深度通过。透射边缘实际M2驱动自适应：quiet128对uniform192，noisy192同流均值/M2一致；整个常量场景边界在屏外时可提前idle，真实cap/唤醒/状态槽原测试通过。合成checker单路径MSE在sRGB目标245.19→118.91、Unorm243.35→123.59，限该折射快照，旧镜面噪点收益保历史。

中间收据分账：`/tmp/pion-diffuse-gpu.log`及`.exit=101`在quiet用例仍含可见bevel时采满上限；将整片边界移至屏外后`pion-diffuse-gpu-2`四格式通过。后续`pion-diffuse-gpu-final`及`.exit=101`为新增albedo测试错误假设原fixture可累积到N32（实际上限N16），改核CPU reset/实际重算RGB与T不变后当前layered收据通过。旧镜面/hybrid/连续反射profile专项已退出；历史成果仍限各自快照。主表面中心着色保像素内曲面照明近似；本轮无桌面截图/输入注入、全仓检查、新依赖或业务调用。实际外观、完整交互与性能继续待验。

## 材质与帧所有权（历史接线快照；光学范围以本轮回退为准）

- `native/gpui/src/glass_window.rs` 注册实际窗口 handle，借用 GPUI 的 adapter、device、queue 和真实 target。
- `native/gpui-wgpu/` 为固定上游的项目内后端补丁：Underlay → GPUI scene（Load）→ Overlay → 原 GPUI present。未注册窗口和 headless 保原 Clear；逐帧无 CPU 图像读回或第二个可见窗口。
- Underlay 复用 `raytrace::Renderer::new_shared/render_into` 的背景、雾、BVH、镜面与漫反射表面光、Snell/Beer 折射、模糊与显示管线。镜面沿真实反射方向取有限后方 Z=0 媒体平面，前向及平面外黑，7×7 连续 texel、sigma ≤1.2 作有界滤波近似；附件玻璃排除自身十字漫反射及镜面自照，十字本体和对其他玻璃照明保持。Fresnel 确定性衰减透射，TIR 终止透射。GPUI 的文字、光标和图标在该材质上方，隔离HDR采样历史。
- `glass_surface::GlassSurface` 依据 GPUI prepaint 得到的实际矩形和逻辑视口映射到原相机；Scene 同步当前、rest、baseline 玻璃并 refit BVH。相同布局保历史，布局变化按旧新光路证明局部失效，粗糙/未知相关面保守清历史。厚度和光学参数沿现有实现，边宽按实际圆角夹取。
- 输入框 ID 3000 与圆形附件 ID 3001 共用真实玻璃材质。按钮体积固定在输入框前方，背面 Z=0.325、正面 Z=0.475，与输入框正面 Z=0.295 分离；屏幕 XY 可重叠。侧栏 3002、顶栏 3003 依各自 prepaint 矩形复用同一玻璃材质与正面深度。最近命中覆盖四者，ROI 仅合并相交区域；四槽对齐动态 uniform 分别 dispatch，不重复像素，实际 BVH 索引由 CPU 写入 uniform，路径内无全场枚举。相交体积、任意多实例及逐实例参数继续另行扩展。
- Overlay 复用现有 F12 Panel 的绘制与交互，在 GPUI 文字之后绘制。F12 打开时禁用输入和按钮并保留 Entity/草稿；关闭恢复编辑。场景物体拖动仅保留独立 Lab 路径，输入框的形状和位置归 UI 布局。
- 重绘沿 GPUI frame callback；失焦、隐藏、暂停、减少动效和 forced-colors 冻结背景。forced-colors 使用黑底与高对比文字；输入组件保其自身光标和编辑生命周期。

## 可复用附件控件与本体光源（历史接线快照；光学范围以本轮回退为准）

`native/ui/src/animation.rs` 提供无 IO/timer/GPU 的 `ScalarTransition`、`ButtonMotion`；宿主供活动秒数，重复目标保当前进度。`native/gpui/src/controls/` 持 GPUI 时钟适配与几何十字，`system/file_picker.rs` 单独持真实请求。`controls/icons.rs` 共用纯白几何十字和上箭头，发送图标退出字体基线与原深色前景。附件以固定按钮槽的一次 prepaint 生成 `ButtonGeometry`，同一中心/姿态供玻璃、图标和本体光源；先旋转后 XY 缩放，命中框保持固定，避开 hover 随变形反复进出。光源沿48 B uniform 的 `indices.yz` 传相同 scale；逻辑视口从实际 framebuffer/scale 取得，避免分数 DPI 取整偏移。原 Button 及其键盘焦点样式保留，普通圆圈描边退出。

全局第七条 `source_diffuse_ramp` 在 F12 Render（渲染）/光源扩散复用现有 ScalarRamp 编辑器、预览、确认与三插值：横轴为源场归一化距离，纵轴节点值乘2为发光亮度0–2；默认 Smooth 五节点 (0,.5)、(.2,.3)、(.5,.09)、(.8,.01)、(1,0)。旧 `diffuse_range_ramp` 保原数据且不参与计算；缺新键读默认且不写回，确认保存节点 IDs/cursor 和插值；Global Defaults 重置曲线并保实例覆盖。改动清光学历史且跳过背景重建。privateStyle 扩为352 B，追加64 B八节点，limits.z/w 存节点数/插值，post 的272/288前缀及图像预算保持。Renderer 独立 rangeVec 捕捉仅范围变化的上传与全片统计重算，RGB/功率变化同样重算；Scene 六条 Ramp 独立。seed 与 camera primary miss 分别写 T=background、R=foregroundEmission，第一段 ui_light 归 R，后续折射段发光归 T；R 含 surface R+D 与 direct F，globalReflectionStrength 只控制 surface。原 glass post/resolve 保护 R，前景在玻璃模糊、tint、opacity 变化时保持可见；N/M2 仍统计总 T+R，alpha M2 与资源保持。无新增图像、binding、pass、线程、timer或依赖，完整体雾/GI/遮挡待扩展。当前源码 GPU、新窗口和性能待集中验证；旧收据各守原快照。

悬浮轻放大并旋转90°；按下即压缩、按住保持，松开/移出恢复，点击首帧约80ms非零压缩再约220ms恢复，X +6%/Y −18%。真实 picker pending 时十字转至180°并保持，hover 不干扰；选中或取消后归0，未知冻结原 owner，无重试。原请求/帧回执观察保持。失焦/隐藏/F12及偏好保原捕获/时钟门。发光/闪烁数学已退出，原单个GPUI frame callback和Root/Composer缓存刷新保持，无新timer/线程。

`Renderer::set_ui_materials(UiMaterialSnapshot)` 接收同一实测布局/姿态；48 B uniform binding15含真实按钮索引，主uniform176 B/BVH48 B保持，预留3 primitives/6 nodes。Disc/Ring/Segment 的源空间扩散场供直视与玻璃共用：实际形状无符号距离按 XY/radius 和 Z/max(radius,.7) 构成椭圆 t，t≥1 为零，场为 RGB×power×profile(t)；有限 support 末 1% 共用 smoothstep 归零，终点非零也平滑收口，纵轴为辐射倍率且无隐藏 Gaussian。范围 0 或 shape 无效时关闭 field，core/spec 保留。直视逐源取 max(core,field)，plain core 独立供镜面；玻璃中心与倒角以 albedo×strength 接收场，无 normal/view/roughness/NL 硬裁。Cross 无扩散，附件玻璃排除自身照明，白 glyph 与 picker 动效保持。用户明确允许 15 个普通光源的可见柔光；Bloom 后处理、临时 debug 控件、附件自身发光、旧距离 LUT/绑定19及两个光晕 Ramp 保持退出。按钮本体功率固定1（forced-colors为0）；光源姿态、功率或颜色变化保守重置全片统计，源雾/相交体积/全平台性能继续待验。

选择器仅明确点击派发 GPUI `prompt_for_paths`，构造/状态读取无 OS 操作。只存路径 metadata，无正文读取、SDK、附件 prepare 或外发；取消保原草稿/IME，完成保当前焦点。原 request/token/receiver 由窗口共享 owner 私有持有，重复和迟到操作拒绝；选中/取消正面回执才释放槽，通道/服务错误保 unknown 且无自动重试。普通窗口 close 在原选择器持槽时拒绝；App quit 在 GPUI 清窗及限时 shutdown 前通过原 foreground executor 同步等原 receiver，未知保原 App/窗口/请求，随后才执行原 GPU/Node 关闭屏障。实际 Portal、选择/取消、焦点与退出矩阵仍待用户操作验收。

## 临时静态背景

`--background-image /absolute/path` 或忽略的 `native/gpui/dev-runtime.local.json` 中 `backgroundImage` 可指定本机 PNG/JPEG，CLI 优先。按真实内容识别格式，文件最多 64 MiB、边最多 8192、像素最多 1600 万；一次解码/上传，原文件保留。probe 不携本地背景，显式 probe+图片参数拒绝；图片配置独立于 SDK/业务路径。

本轮使用用户指定的 `20261116-005906-05fccc2c.png`（实际 PNG，2880×2880），路径仅保存于忽略的本地配置，不复制进产品素材。纹理按 sRGB 硬件解码，居中等比铺满；曝光、AA与锐化继续生效，媒体模式使用线性 SDR 显示映射，程序化场景保原 HDR tone map。当前原图无 gAMA/sRGB/iCCP/cHRM/cICP chunk，按 sRGB 解释；通用 ICC 管理继续另行扩展。图片模式跳过旧曲线/粒子/雾与光源，玻璃折射光线仅在有限后方 Z=0 平面及视口内命中时采样 cover 背景，朝前和平面外为黑。普通照片/视频的 lat-long 环绕路径退出；可自由放置的多媒体 UI 平面仍属独立扩展。RGBA 源纹理额外 33,177,600 B，解码和上传临时资源另计，上传后释放 CPU 快照。静态玻璃采样完成可 idle；改变 F12 显示参数继续复用已有 HDR。

背景读取失败直接报告，保原文件；移除配置并重启恢复程序化背景。用户提供图片仅限当前本地预览，上传、捆绑或发行素材许可继续独立。

## 媒体色彩与字形描边

媒体源纹理一直为 `Rgba8UnormSrgb`，采样时由硬件解码。此前通用 ACES-like HDR tone map 会改变 SDR 灰阶，尤其压暗暗部；曝光 EV 0 下，sRGB 32 会约变为 22，中灰 128 则会约变为 154。当前以 `counts.w` bit 1 选择媒体显示映射：在线性光学与曝光后截取到 SDR 范围，原程序化场景保 HDR tone map；bit 0 仅在 Unorm attachment 上执行 shader sRGB 编码，sRGB attachment 由硬件编码一次，176 B uniform ABI 保持。超过 1 的媒体高光会截顶。用户实际观感仍受曝光、光学和 AA/锐化等后处理影响；源图片不改写，无通用 ICC 转换声明。

`UnderlayFrame::text_outline` 仅按 Textarea 外层 prepaint 实测编辑区 opt in，含输入正文和占位；按钮、提示及其他控件文字保原色/原 quad/LCD，无字形描边，按钮边框与键盘焦点样式保留。布局缺失或无效时跳过；resize/scale 变化退休旧文本范围，等新布局。顶点阶段按变换后四角与 ROI 判相交，ROI 外完整沿原字形路径；F12 仍走独立后绘路径。当前保原浅色 foreground，约 1 logical px 的黑描边随 DPI 转物理半径（上限 4px）；原字形 quad 依变换后的轴长外扩，纹理坐标同步扩展，八邻域 coverage 生成黑轮廓，tile 内 clamp 和 zero-border 权重隔离相邻 glyph。填充与黑边先作一次形状组合，再整体乘父级 alpha；原 gamma/AA/content-mask 保留，描边 LCD 区域转灰度，彩色 glyph 与光标保持。原 Textarea、编辑、IME、主题与设置保持。

动态黑白、背景快照、逐 glyph batch 的 pass 中断/复制及 surface COPY_SRC 门已退出。仅 32 B uniform 属原 GPU owner，普通/headless 默认禁用，forced-colors 跳过；无 CPU 图片读回、截图文件、timer 或新线程。旋转/缩放沿实际字形变换，极端非正交变换与完整视觉/性能另验。

## 视频帧与后方媒体平面

媒体使用有限后方平面。折射射线先求 Z=0 正交点距离并核真实视口范围；朝前、平行或平面外为黑，真实可达的交点才采媒体，原程序化 sky/BVH/雾分支保持。无方向经验 mask 或额外 tint。旧媒体 trace binding 15/16、环境 sampler 和无用 trace groups 重绑已退休，binding15当前用于48 B UI材质uniform，binding 16 当前仅作光学降噪导向写入；媒体复用 binding 13 光栅背景与原 176/16 B ABI；透明源仍按 alpha 合黑。

`Renderer::update_media_background(source, sequence, ...)` 只接纳本实例固定来源的更新帧；旧序列忽略，其他来源和尺寸改变拒绝。初帧创建媒体 raster 资源，后续同尺寸原位上传，trace 继续复用原光栅背景绑定；每个接纳帧使背景 dirty 并清玻璃旧累积，保同一帧内的光学采样和 post 调参。静态图 source 0 与视频来源分开。

视频仅经显式本地 `backgroundVideo` / `--background-video` 和完整 `ffmpegPath`、`ffprobePath`（CLI `--ffmpeg`、`--ffprobe`）启用。CLI 明确媒体选择可覆盖另一种本地默认源，本地同时配置两种源拒绝；probe 仅读诊断，跳过本地媒体和 helper。当前本地配置保用户图片，仅记录系统 helper 路径，未选择用户视频。

FFmpeg/ffprobe 通过 argv、窄环境和 `file,pipe` 协议白名单处理 `mov,matroska,avi` flat 容器（含相应 MP4/MOV、MKV/WebM）；无 shell、网络、音频、字幕或自动回退。视频需明确 BT.709/sRGB 的 SDR 元数据、固定尺寸且无容器旋转，HDR/未知色彩及其余子集继续待扩展。现成 colorspace filter 转换到 sRGB RGBA，按真实 showinfo `n/pts/time_base` 配对；时钟取实际 PTS 差及活动单调时间，VFR 沿真实间隔播放。

单 worker 同时 drain 两条非阻塞管道；帧通道容量 1，PTS 队列至多 8、行缓冲至多 32 KiB，完整行先消费，满槽同时背压 stderr/stdout。解码、接纳、待呈现和上传各有私有有界帧；解码器内部、OS pipe 与 driver 内存另计。暂停、失焦、隐藏、减少动效和 forced-colors 冻结呈现并保持有界预取，关闭再守实际过程；EOF 保末帧且无自动重启。GPUI 以单个已有 frame callback 检查到期帧，未到期仅续 callback，采样收敛且暂停/结束后 idle。

视频关闭先请求原 helper 停止，再等 child 实际退出、两条 stdio EOF 与 worker join，随后 GPU finish；普通解码失败与关闭未知分层。Arc 中保原 Child/FD，worker panic 或关闭未知继续持所属资源和 App。未加载视频时构造 UI、读配置、probe 均不探测或启动 FFmpeg；外部 decoder 属用户系统组件，无 Rust 新依赖或随包构件选择。

## 失败与关闭

借入设备沿 GPUI 原有的设备错误回调；窗口保存其真实错误状态。合成注册与设备/格式替换错误永久锁存，拒新提交并退出至关闭屏障，无自动替换 Pion renderer。初始化前即持有共享设备，初始化失败同样等待真实完成。

正常窗口关闭及 App quit 均同步执行 GPU 完成屏障，先于 GPUI 清除窗口；完成未知时持原调用栈、App、窗口与设备 park。注册 guard 随该实例保留，正常完成后才退休；Node 诊断和业务 owner 再走原双屏障。设备丢失保持完成未知；普通已收口错误保留原原因。

独立 `native/raytrace` bin 继续使用自身 surface 的 acquire/present 与截图路径。共享入口省略 CPU present 统计，GPU 时间仅在 GPUI 借入设备实际启用 TIMESTAMP_QUERY 时可用；当前补丁维持上游 device features。

## 固定来源与许可

`native/gpui-wgpu/README.md` 记录 `gpui-pre-wgpu 0.3.10` / Zed revision `08cbb88a152c3751a43e853425a70e9f631a5918`，保留 Apache-2.0 正文和原源码通知。合成回调、目标保留、错误投影及字形黑描边为本地补丁；系统 Cargo 缓存保持原样。恢复 `gpui-base 0.8.1` 与 GPUI platform 的历史锁条目以供离线解析，原有包版本保留，无联网安装。shader 的附加通知继续归[素材与字体许可记录](licenses/gpui-license-current-assets.md)，最终构件、目标平台和发行许可仍保 G7。

## 历史快照：连续反射预过滤与贴边玻璃倒角修正

该连续 Hybrid 过渡未经验收，现已退出；以下收据保留所属历史快照。

用户指出混合反射重影及贴边后厚度感消失。确认旧中心+8偏移核会复制小光源；当前改为有限Cross/Disc/Ring/Segment源面积的连续Gaussian卷积：CDF与12点Gauss–Legendre、4σ截断，sigma沿旧核二阶矩对应，零/极小半径走原core。旋转/非均匀scale十字用相关二维Gaussian矩形积分及交集扣除；仅反射预过滤，直接core继续无外halo，lane0共享R/精确fallback/真实T/N/M2及原艺术倍率/参数继承保留。数值积分、极薄环和完整动态/视觉仍有独立验收范围。

实际玻璃全厚始终0.15；旧corner0把bevel夹0，缺少正交视图的前侧过渡。当前轮廓圆角与光学bevel解耦，Scene setter/validation/CPU投影与shader SDF/解析交/法线/flat-proof统一按三轴半尺寸夹取，贴边bounds/直角轮廓/frontZ0.295保持。无GPUI装饰框、外inset或厚度增大。

所属离线构件`/tmp/pion-continuous-build.log`、`/tmp/pion-continuous-standalone.log`；shader32、glass/几何30、hybrid3见`pion-reflection-profile-shaders-final`、`pion-glass-bevel-model-final`、`pion-continuous-hybrid`日志。中间旧post/背景字符串契约、边宽旧夹圆角预期及固定绝对profile步进失败保初轮日志，当前按新语义/相对步进更新后通过。`/tmp/pion-continuous-bevel-gpu.log`及`.exit=0`为四格式实际硬件GPU收据：每格式四形状129点小源profile中心单峰/无离散side lobe、面积归一幅度与零radius一致通过，直角3002/3003全厚/正bevel、guide法线/深度及混合边fallback通过；原T/R、M2、自适应、denoise、实例继承/亮度/无halo收据亦通过。上述合成scope不代替用户实图/动画/完整性能验收。

新预览PID1016545/window1936（workspace2），实际cwd本工作树，实际exe `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`、SHA-256 `d021da21553bbdd2e80f0469b682e63c4b8ee08b60b48b5b899faf98d343e144`已核；`/tmp/pion-continuous-bevel-preview-1794908357.log`确认1714×1382共享帧/媒体/EV0/业务休眠。新窗正常后拟正常close旧928464/1883，但再次身份guard时该实例已退出，本轮未发close；原`/tmp/pion-settings-flush-preview-1794905921.exit=0`和sidecar exit/stdout-close已核。UI偏好文件前后hash `1cfa3c20f8592b5e587311acd43207cb831d9297196cb6272624eda5d014c351`一致，未重置用户参数。新窗最终退出待收据；旧GPU287205仍保原owner与未知收尾，无信号/重用。未截图/输入注入/安装依赖/启动业务/提交或推送。

## 历史快照：实例继承持久化、实时优先反射与贴边玻璃

当前F12支持全局及19个稳定玻璃/光源实例：四玻璃独立材质/边宽/启用/R强度/粗糙/色/不透明度/显示模糊/透射亮度，附件与15个点线环source可独立亮度/RGB倍率；15个普通 source 另有扩散范围 0–1024 logical px、默认128，玻璃与附件无此属性，shape.w 存 world radius。光源亮度0–4默认1，玻璃透射亮度独立；光源RGB与玻璃tint分离，Bloom 后处理保持退出。只保存用户修改字段，未设字段随global；Delete清单项、局部Defaults清此对象，全局Defaults保实例覆盖。Scene固定四材质槽、隐藏实例从CPU picking/ROI/实际shader命中退出；原始producer与派生source快照分离，倍率不累计。

用户已选实时优先。媒体单平面/全足迹平面且无其他启用UI交叠时，快路解析T和有限光源平面反射9tap预过滤，lane0广播像素中心R，各lane保自己的T子像素与N/M2；边缘、交叠、未知和程序化回原路径。内部高阶反射在快路省略，中心R是近似；可全局/按玻璃关闭混合模式。完整路径对每对象首次对应R/T事件应用独立艺术倍率，physical throughput/RR保持参考权重；导向同一模型。此实现未加入完整GI/SSR/G-buffer或新的缓存图，实际实时速度与视觉仍待用户实景确认。

侧栏按整根实测bounds贴上下左，顶栏52 logical px铺满内容区、贴上与左右，圆角0无悬浮外inset；常态玻璃装饰边框退出，输入框胶囊/编辑/IME与keyboard/forced-colors门保留。GUI配置由统一launcher显式传`native/gpui/ui-preferences.local.json`，可经uiPreferences/--ui-preferences覆盖；probe排除、缺路径不猜HOME。version1保存global、稀疏instances与6Ramp ID/cursor/interpolation；确认编辑/drag release才写，取消不存临时值，参与式wx锁/真实源bytes-stamp核对/同目录暂存sync后发布，首次hardlink无覆盖。坏读禁覆盖，普通失败可由明确后续edit重试，错误复用F12 footer，close未知保尝试收据与Store/App，不按FD数字推断句柄仍在。合作锁以外的外部并发写仍有OS rename竞态边界。

privateStyle288 B=原80+4×48+16，主176/UI48/light64/BVH48保持；两half图复用，按实例sigma分别H/V/composite，无额外图像。四个16 B post记录按实际alignment至少256分槽，当前1024 B uniform，driver另计；原13个计时槽中重复实例blur及目标composite为unmeasured，base composite仅一次计时。无新生产poll/timer/thread/依赖。

所属离线收据`/tmp/pion-ui-settings-{build,standalone}-final.log`；定向shader32、panel18、appearance2、UI/scene9、ROI7、hybrid3、Store4、sidebar/layout4，见同前缀对应`*-final.log`。launcher6见`/tmp/pion-instance-launcher.log`。旧中间shader字符串/float精确比较失败保各自日志，当前修复后定向通过。`/tmp/pion-ui-settings-gpu-final.log`及`.exit=0`为四格式硬件GPU收据：旧full模式MC/M2与艺术R/T对照仍通过，新增实例继承/清项/snapshot往返、post绑定、核心亮度/无halo、快路边缘和叠层same-stream精确fallback通过；实图/交互/峰值/完整平台性能仍待验。

当前预览PID928464/window1883（workspace1），实际cwd本工作树，exe `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`，SHA-256 `69f5e2637825ba0fee80d1599239f9b5c06d019dfefe01531acc8cba694229c5`；`/tmp/pion-settings-flush-preview-1794905921.log`确认1714×1382共享帧、有限媒体/EV0与业务休眠。显式诊断已开启，当前尚无可报告的GPU帧时/FPS收据，首次提交与实际视觉分账。新帧正常后重核旧734281/1657 cwd/exe/hash428467…，仅正常close该实例，原`/tmp/pion-sidebar-cleanup-preview-1794900604.exit=0`及sidecar exit/stdout-close已核；新窗最终退出待收据。旧GPU287205仍无exit收据，未发信号/重用，保#21。无截图/输入注入/业务/依赖安装/提交推送。

## 历史快照：侧栏冗余标记移除

按用户反馈删除侧栏“演示”角标/文字后缀与方向调试箭头，连同点击入口和专用helper退出；会话列表顶部空位由52px收至24px。保原Bot/会话切换环、飞入飞出动效、常驻Composer与本地数据边界，未增加替代标记。相关约束同步AGENTS/功能契约/GPUI说明。

`/tmp/pion-sidebar-cleanup-test.log`定向sidebar回归3项与`/tmp/pion-sidebar-cleanup-build.log`锁定离线构件通过，静态diff检查通过。新PID734281/window1657（workspace2）、实际工作树cwd/exe及SHA-256 `428467727540b7b4d368963a2c8aa464aa6a7d72c906e6ac905b67ab260747f8`已核；`/tmp/pion-sidebar-cleanup-preview-1794900604.log`确认1714×1382共享帧提交、业务休眠，实际目视与最终退出待验。旧714773/1651在close动作前已退出，原`/tmp/pion-no-glow-preview-1794900088.exit=0`及sidecar exit/stdout-close已核，本轮未发close。旧GPU287205继续保原owner，无输入注入/截图/业务调用/提交推送。

## 历史快照：去辉光、采样足迹与独立反射增益

当前源已移除Bloom三段pipeline/专用shader、旧辉光Ramp、UI距离LUT/绑定19与按钮发光/闪烁数学；普通光源现有源空间扩散场；纯UI旧Glow/Flare/light_accumulation闭包及所属旧源码测试退出。`LightSource`/`CoreLight`保正常本体颜色、能量与几何，Cross/Disc/Ring/Segment及真实反射保留，程序化发光几何/受光雾保源；本地背景PNG不改写。

F12“采样足迹 (物理像素)”为0.25–2、默认1。它调整分层相机jitter的方形覆盖，分辨率/本体几何保持；header按实际frame/target XY比例映射，flat-corridor证明使用同一足迹角点，改变清历史。ROI先加2px保守边界再裁剪，接纳足迹可命中的临近屏外玻璃。反射强度0–4默认0.4、粗糙度默认0.1；表面光直接使用强度，镜面采用有限 UI 源解析宽瓣，导向与 M2 共用表面 response，透射基线固定。默认粗糙度使局部依赖证明更保守，静止表面沿实际光学依赖失效。

ABI：UI材质48 B、light64 B/项、style80 B、主uniform176 B/BVH48 B；style.params为物理足迹、独立R gain、实际frame/target XY比例。F12六分类/14分组/42控件/6 Ramp。两half-resolution背景blur图共16 B/半分辨率像素，全分辨率120 B/像素保持；含adaptive tile/summary时4K为1,029,024,004 B，峰值/driver/在途另计。GPU诊断13stage、每槽26query，各resolve/readback3328 B，三槽共19,968 B；adaptive status两pass继续unmeasured、12 B回读，原submitted/accept/unknown与poll门保持。

所属离线收据：`/tmp/pion-no-glow-build-final.log`、`/tmp/pion-no-glow-standalone-final.log`；定向shader31、panel17、quality3、ROI6、UI材质3、GPU时序3、纯动效12、宿主按钮/picker模型2，分别见`pion-no-glow-contracts-final`、`pion-no-glow-panel`、`pion-footprint-model`、`pion-footprint-roi`、`pion-core-material`、`pion-no-glow-timings`、`pion-no-glow-motion`、`pion-no-glow-controls`日志。未执行全仓检查或独立pure-UI锁更新。

`/tmp/pion-no-glow-artistic-gpu-final.log`及`.exit=0`为四格式硬件GPU合成收据，覆盖core源/48 B ellipse索引、原自适应/光学降噪与本轮艺术反射/足迹。相同512路径下strength0/0.4/1/4的T逐值一致`[1.3951057,2.5995336,4.2010317]`，R线性增益、HDR总亮度不降；足迹0.25/1/2的边沿展宽指标约0.0914/0.2488/0.4056。该收据限合成1×场景，实景纹理/噪声/强反射/完整性能及交互继续待用户验收。

该快照预览：PID714773/window1651（workspace2），实际cwd为本工作树，实际exe `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`，SHA-256 `10eb183b8bf0c523161cb9eb0473f7e777383f488b15f8260f67419388904b93`；`/tmp/pion-no-glow-preview-1794900088.log`确认1714×1382共享帧提交、EV0、有限媒体与业务禁用；所属exit0与sidecar退出/stdio收据后于本轮侧栏清理时补核。前窗559476/1527在本轮close动作前已退出，原`/tmp/pion-adaptive-preview-1794895889.exit=0`及sidecar exit/stdout-close已核，本轮无close归因。旧GPU287205仍持原owner，未发信号/重用，其收尾单列#21。无截图/系统输入注入/业务调用/新依赖/提交或推送。

以下收据属于各自历史源码快照，旧辉光/旧默认值与旧资源预算保原证据范围。

## 历史快照：独立历史、自适应采样与方差降噪

- `sampling.rs` 记录四玻璃旧新世界范围、稳定光源 ID 的变化和各自名义 dispatch 进度。像素 `base.a` 持真实路径 N，`reflection.a` 复用为总 RGB 样本 M2；原透射/反射均值共用实际路径，以 Welford/Chan 合并，Fresnel/相机分层和未滤波历史保留。静态随机序列取像素、自身 N 与显式 Resample epoch，局部变化退出全局 moving，背景/材质/resize 等全局变化仍退休相关历史。
- 复用有严格范围：有限媒体、transmission=1、roughness=0，且整像素的所有相关 UI 体积均处平面内侧、远离旧新光源/几何范围时，竖直光路可证明不受变化影响；斜边、粗糙、程序化与未知光路保守失效。seed 保有效旧历史并清移动/移除后的旧覆盖，跨玻璃真实光学继续保留；以完整光学依赖作为复用证明，物体姿态属于其中一项。
- F12 → 采样 → 自适应采样：默认开启，相对误差0.02、绝对误差0.002、最低128实际paths；范围0.001–0.2、0.0001–0.05及16–1024。实际最大 spp 沿原 AA/路径目标，暂时收敛像素少投样，每8个既有采样帧保少量探索。误差估计受分层相关性、有限样本和自适应停止影响，继续以高样本参考校准，未声称统计无偏或稀有亮点零漏检。
- `adaptive_status.rs` / `sampling_status.wgsl` 以8×8 tile与64 lane summary OR归约真实工作状态，含异常位优先。三槽各4 B标量异步回读：submit后立即登记、原validation与既有poll成功才accept、generation拒旧；当前状态pending时暂停投样、原帧继续驱动回执。真收敛可idle；名义调度步数到顶而仍有误差时继续补到收敛/实际每像素上限；变化事件唤醒。无新增timer、线程或device.poll，两个状态pass在旧16 stage中为unmeasured。
- 降噪继续使用确定性光学参考与有符号残差，真实N/M2决定强度，空间方差为辅助；邻域双方N≥16才采用0.25–4的有界不确定度比，低样本不因黑噪点授予虚假置信。EMA为有效权重，独立静态M2与其分开；未反馈滤波结果、截除真实亮点或引入NRD/OIDN。
- 主UBO176 B、UI材质64 B、BVH48 B与原全分辨率120 B/像素、半分辨率24 B/像素保持；UI-style私有header80 B承载变化/噪声/上限/epoch。统计复用历史，新增R32Uint状态tile/summary texel载荷为 `4*ceil(w/8)*ceil(h/8)+4`，回读buffer共12 B，driver/在途另计。图像门计入状态图，4K为1,045,612,804 B，仍通过1 GiB准入；完整峰值/平台/性能待验。
- 定向源码/数学30、失效模型3、配置与键盘2、面板17、状态shader1通过，见 `/tmp/pion-adaptive-contracts-final.log`、`/tmp/pion-independent-model.log`、`/tmp/pion-adaptive-model.log`、`/tmp/pion-adaptive-panel.log`、`/tmp/pion-adaptive-status-final.log`。最新两入口离线构件见 `/tmp/pion-adaptive-build-final.log`、`/tmp/pion-adaptive-standalone-final.log`。`/tmp/pion-adaptive-closure-gpu.log` 与 `.exit=0` 为最终四格式非CPU Vulkan收据：静止主平面N32→48，移动侧栏N16重启与旧位置清理；远光保样、新入光及粗糙反射失效；12批次quiet36路径而uniform192，高噪亮点192且与均匀采样的RGB均值/M2一致。另覆盖名义上限后实际cap256、真提前idle/变化唤醒、显式Resample新epoch、旧generation结果拒绝、accept前不发布以及异常tile优先锁存。当前同流合成1-path棋盘MSE约1244→190，对比度89.55/高样本参考90.19，仅限本合成场景；无真实图片颗粒/普遍性能保证。新自有预览 PID559476/window1527（workspace4），cwd 为本工作树，实际缓存exe SHA-256 `51977f6855997112cfdff96c942ff8edfc2d56f846c36f90ecb1e69783c24937`；`/tmp/pion-adaptive-preview-1794895889.log` 记录 Vulkan DiscreteGpu、EV0、1714×1382共享帧提交及业务关闭。新窗正常后核旧自有PID338697/window1493、cwd/实际旧exe hash `2673d9d53ae7dd02cea696462b2a164107f9d62438fcec18cee76716dd13a30e`，仅请求其正常关闭；`/tmp/pion-topbar-curve-preview-1794889808.exit=0`，所属日志记录sidecar exit/stdout close，旧PID及window均退出。新窗随后compositor尺寸2057×1382、workspace2，最终退出与实际交互仍待验；旧等待test287205继续按#21保留。
- 失败保源：`/tmp/pion-independent-adaptive-gpu.log` 发现重置首批仍用了全局随机序列，静态改为自身N、显式Resample独立epoch后保持同样本对照；`/tmp/pion-independent-adaptive-gpu-final.log` 发现低spp置信权重反向信任黑噪点，修正为双方N≥16再加权。两失败实例已结束，未冒称通过。状态shader最初以WGSL保留字active命名被解析拒绝，改vote后所属验证通过；旧#21等待实例保持隔离、未发送信号。
- 实际图像颗粒/亮点/动态、连续交互与整体性能仍归用户验收，当前合成结果与真实素材视觉分账；业务/发送/上传、系统输入/剪贴板及截图保持原许可门。

## 历史快照：侧栏玻璃、距离曲线与顶栏

- 保留用户认可的侧栏四向动画；侧栏实测 bounds 接真实玻璃 3002，顶栏 `topbar.rs` 接 3003。顶栏“对话/记忆/状态”仅本地选择，明确点击才最小化；选中下划线/状态点与实测布局同源发光，F12 禁交互。原 Composer Entity、草稿和 IME 保持，业务继续休眠。
- F12 → 渲染 → UI辉光：X 为归一化距离（0=轮廓、1=外范围），Y 为线性亮度 0–16×源功率，范围倍率 0.25–4、默认1。共享 RampEditor 新增 XY 图表/直接拖点，端点 X 固定而 Y 可调，原增删、插值、键盘、滚动和取消回滚保持；确认值仅实例内保存。全部 UI 光源直视及真实反射共用 257 点 F32 LUT，与 Bloom/其亮度 Ramp 独立；变化清旧光学历史。
- binding18 为 32 B header（侧栏/顶栏实际索引与范围），binding19 为 257×1 R32F LUT，1028 B texel 载荷、driver 对齐另计。binding14 每槽16 B、共四槽按设备 alignment 分配，独立 ROI 分别 dispatch，相交区域合并。原64/176/48 B ABI、图像分辨率与每像素预算保持；新增玻璃沿同一材质、BVH、光学与后处理分类。附加 SDF 求交收敛到一个有界三项调用点，灯循环以实际绑定容量取界。
- 定向 editor 8、纯模型/树12、profile/style各1、shader28、ROI5、侧栏/顶栏生命周期各1通过；日志 `/tmp/pion-curve-{editor,ui-models,profile,style,shaders,regions,glass,topbar}.log`。最新 GPUI 与 standalone locked 离线构件通过：`/tmp/pion-curve-build.log`、`/tmp/pion-curve-standalone.log`。未运行全仓检查或业务 fixture。
- `/tmp/pion-curve-bounded-gpu.log` 与所属 `.exit=0` 覆盖四种 RGBA/BGRA × Unorm/sRGB：非 Gaussian 平直亮度/扩范围的实际辐射、零曲线清直视/真实反射、环孔、异常光计数不越绑定、侧栏3002/顶栏3003实际 guide 像素、独立 ROI 动态 offset、同值复用和移除清 guide；原媒体、变换、反射及低样本降噪亦通过。降噪合成 MSE约1174→222、对比度约95/参考90，仅限该合成样本。
- 失败/未知分账：`/tmp/pion-curve-gpu.log` 的 uniform-LUT 快照在工具120秒上限中断，未取得 GPU 完成收据；不声称通过。其后 texture-LUT/独立pass快照 `/tmp/pion-curve-texture-gpu.log` 在首格式降噪阶段继续等待，保留 wrapper286692/cargo286693/test287205 原 owner，无关闭信号或自动复用；`.exit` 仍缺失。新快照压缩重复 SDF 调用并限制灯循环，独立新实例完整通过；驱动级原因未归因，新成功不证明旧实例收口。旧未知资源由独立待验项追踪。
- 新自有预览 PID338697 / window1493（workspace2），cwd 为本工作树，实际缓存 exe SHA-256 `2673d9d53ae7dd02cea696462b2a164107f9d62438fcec18cee76716dd13a30e` 已核。`/tmp/pion-topbar-curve-preview-1794889808.log` 记 Vulkan DiscreteGpu、EV0、1714×1382共享帧与业务关闭。旧预览 PID171904/window1473 在本轮任何关闭请求前已退出，`/tmp/pion-sidebar-preview-1794885220.exit=0`，原日志记 sidecar exit/stdout close；本轮未发送窗口关闭命令。新窗最终退出独立待验。
- 最新 panel16项通过（`/tmp/pion-curve-panel.log`）。初轮旧源码断言只含3000/3001而失败，扩为四块玻璃后shader28项通过；实际shader解析/验证未冒称该旧断言通过。旧待验test287205实际 exe hash `ef18ea3d63f86705222d1c67ee2c329001329a21818e60ede7315531a3b4aef6`、cwd 为本工作树的 `native/raytrace/`，原进程保留，来源文件与新快照分账。
- 实际曲线拖动、顶栏/侧栏/输入交互、完整外观/动态与性能、旧未知实例实际收口继续分层验收；无系统输入、剪贴板、桌面截图、安装、媒体上传、业务或推送。

## 左侧栏演示与可复用彩色光源

- 按用户顺序先提交既有原生成果，commit `552323a1`；提交包含原生图形/GPUI/媒体/滚动/降噪依赖闭包，工作树提交后干净，无本地 PNG、忽略配置或缓存。随后用户明确选择演示 Bot/会话完成视觉，业务保持暂停；本节侧栏源码留在该提交之后的工作树，未追加提交或推送。
- `native/gpui/src/sidebar/` 常驻独立 Entity，Bot 选中点增大增强 HDR 光，接头与底部空心环同色，hover 给出 Bot 名；底环切模式，旁边箭头按钮循环上/下/左/右。普通模式按项目目录→分支/worktree→会话和嵌套目录绘制可点树，独立展开与 exact demo cwd/path 选择，不调用业务/SDK/文件扫描。常驻演示标记，原 Composer Entity/草稿/IME 保留，无输入框上方提示行。
- `ui::sidebar::SidebarMotion` 共用宿主时钟。Bot 先降至约 2% 发光，再逐项向飞出反方向蓄力 8px，沿指定方向加速飞出；新模式从对向飞入。整体约 0.94s、总 stagger 至多 0.12s；捕获在途方向、最新目标排队，宽度跟随当前航程；减少动效/forced-colors 直接落定。隐藏项禁点击/Tab/滚动，F12 和失焦冻结，关闭保原 owner；小窗口间距/命中独立收敛，修正了 240px 高度下命中重叠并加入定向回归。方向/树/选择/模式仅实例内存，无新 timer/thread。
- 通用 `UiLight` / `set_ui_lights` 以 64 B/项 storage binding 17 注册 Disc、空心 Ring、圆端 Segment，保原 Cross/玻璃 API 及 64/176/48 B ABI。全部沿 Z=0.495 有限平面供直视/实际次级共读，线性 RGB/近亮核/有限彩色外尾同源；源包围盒先裁，viewport 由真实 framebuffer/scale 统一，snapshot 取实际 prepaint bounds+同一 pose。五个 compute storage buffer 能力沿实际 device 申请并显式核验，集合按设备限额 grow、同值复用、无效/重 ID 保原源、移除清旧光学历史。帧图像预算保持，演示集合容量 16 时单 buffer 为 1024 B，旧在途/CPU/driver 另计。
- `/tmp/pion-sidebar-models.log` 的 12 项纯模型/树（含原动效/滚动）与 `/tmp/pion-sidebar-layout.log` 的小窗命中回归通过；材质 5 项、shader 28 项见 `/tmp/pion-sidebar-material.log`、`/tmp/pion-sidebar-shaders.log`。`/tmp/pion-sidebar-gpu.log` 的真实非 CPU Vulkan 四种 RGBA/BGRA × Unorm/sRGB 用例覆盖原十字、彩色 Disc/Ring/Segment、真空心、.495 交面、buffer grow、同值保历史/移除清光，原有限媒体/椭圆/反射/低样本降噪对照仍通过。locked 离线 GPUI/独立 bin 构件见 `/tmp/pion-sidebar-build.log`、`/tmp/pion-sidebar-standalone.log`。
- 新自有预览 PID `171904` / window `1473`，工作区 4；cwd 为本工作树，实际缓存 exe SHA-256 `bcf161a483a4fd5a75c098820840fa50fd04d028fcbc49dd87e588ceee3c3e7f` 已核。`/tmp/pion-sidebar-preview-1794885220.log` 记 Vulkan DiscreteGpu、EV 0、`1714×1382` 共享帧与业务关闭。新帧正常后复核旧自有 PID `3076065` / window `1469`、cwd/exe/hash `608431f42d41f28700fb89d3b0f8302df37cf62650c9d8f35cfbd6a77b0b385e`，仅请求其正常关闭；旧 receipt `/tmp/pion-scroll-denoise-preview-1794848205.exit` 为 0，所属日志记 sidecar exit/stdout close。新窗最终退出、完整动效/输入/视觉与性能继续待用户验收，未注入实际点击或截图。
- 源码摘要：`gpui/sidebar/mod.rs` 为 `36d47742f5b0e4b847ca612d5c85e10c9ef01a68f7a029fe93637f10d6fa683a`，`ui/sidebar.rs` 为 `83ba0598beb7a31511e46e72ea7c85f6db1f8298e2858f4d69dda84965fb49d1`，`ui_material.wgsl` 为 `91d8e1759d4d520d6b3c99caa7ee8797f205785bead35e2c58b1c9ec22d49278`。原图摘要仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`；无依赖安装/联网/素材上传/SDK认证/模型调用/系统输入/剪贴板/桌面截图或全仓检查。实际 Portal 和真实 Bot/会话来源继续另门。

## 平滑滚动、按压与光学降噪

- `native/ui/src/scroll.rs` 提供可复用 f64 临界阻尼数值模型；GPUI `controls/scroll.rs` 适配原 `ScrollHandle`，内容子节点先于父 Div 消费轮滚，原 Textarea caret/IME 保留。F12 六分类及 Ramp 独立持位，绘制/命中共读显示位置；离散轮滚平滑，精确 pixel/touch 直接沿平台惯性。反向、外部定位/scrollbar、类别/折叠/范围/几何变化、reveal、关闭/失焦/捕获取消均退休旧目标；减少动效/forced-colors 即时，单个既有宿主帧回调，无新 timer/thread。
- 附件按压增至 X +6%/Y −18%，held/quickClick/键盘激活与回弹仍沿同一 `ButtonMotion`，图标/玻璃/发光共中心和 pose，固定命中框保持。
- 原降噪只按玻璃表面 normal/depth 平均整幅玻璃内颜色，透射图纹随之失焦。当前 `build_optical_guide` 复用真实 Snell/Fresnel/Beer 与 BVH，生成确定性透射/首反射 delta 导向；过滤有符号随机残差，再加回导向。两尺度共享辐射/几何边缘权重，首级空间残差方差约束第二层；按实际历史路径权重减弱滤波，达到 128 后撤去空间重建。原 MC/RR、F32 历史、primary guide、HDR/SDR 变换保持，静态开关保历史，未接 NRD/OIDN 二进制或模型。
- 重用 `f[1]` 作导向、`f[0]` 作残差，最终重建回 Composite，Bloom/resolve 共享原 binding；无新增图像，原 120 B/像素和 1 GiB/4K 准入保持。binding 16 现为导向 storage 输出。降噪的 post-only 帧也先重绘光栅，以免读到被残差覆盖的背景。DenoiseSmall 的单个计时 stage 含导向与第一过滤 dispatch；两条 BVH 管线共同沿 validated 深度重编译。额外两条无 RR 的 delta 路径只供显示导向，粗糙反射、高阶分支与完整动态质量/成本矩阵继续待验。
- 研究参考：[NRD integration/PSR](https://github.com/NVIDIA-RTX/NRD)、[SVGF](https://cwyman.org/papers/hpg17_svgf.pdf)、[OIDN feature guidelines](https://www.openimagedenoise.org/documentation.html)。NRD 需要独立信号、hit distance 和 motion 数据；OIDN 特别建议透明/镜面使用后续命中特征。此处采用适合现有 WGSL/离线依赖与资源预算的光学导向残差过滤，空间方差与既有时域历史有别于完整 SVGF 时域矩。
- 当前定向模型/动效 7 项、adapter 1 项、panel 11 项已通过；真实 GPU 四种 RGBA/BGRA × Unorm/sRGB 的 1-path 合成棋盘对照 512-path：像素 MSE 约 1174→222，棋盘对比度约 95，对照 90；包含未覆盖背景不变、静态开关保历史、关闭恢复原输出及 post-only 重绘稳定。该改善仅限此合成样本，完整图像/交互/动态与性能仍待用户验收。日志 `/tmp/pion-scroll-{core,adapter,panel}.log`、`/tmp/pion-optical-denoise-gpu.log`；28 项 shader 契约及独立 scratch 顺序回归通过，见 `/tmp/pion-optical-denoise-contracts.log`、`/tmp/pion-optical-denoise-scratch.log`。locked 离线 GPUI 与独立 bin 构件通过，日志 `/tmp/pion-scroll-denoise-build.log`、`/tmp/pion-scroll-denoise-standalone.log`。
- 新自有预览 PID `3076065` / window `1469`，本工作树 cwd、缓存 target 的实际 exe 与 SHA-256 `608431f42d41f28700fb89d3b0f8302df37cf62650c9d8f35cfbd6a77b0b385e` 已核。`/tmp/pion-scroll-denoise-preview-1794848205.log` 记 Vulkan DiscreteGpu、EV 0、`1714×1382` 共享帧提交及业务关闭。旧自有 PID `2974596` / window `1449` 在本轮任何关闭请求前已退出，`/tmp/pion-hot-glow-preview-1794845558.exit` 为 0，原日志记 sidecar exit/stdout close；其他已有 PID `3033943` / window `1459` 保留，本轮未发送窗口关闭或系统输入。新窗实际滚动/按压/降噪外观与最终退出仍待发生/用户确认。
- 源码摘要：`ui/scroll.rs` 为 `b6f7464c987f36f7cda1f75e96f29b0db6a121881e653e5515131aff72e65f06`，`ui/animation.rs` 为 `e3ada6ad6e2e64281065c41fcbd79ad7f45eddc6f2d8153dee84bd9f0736a4d3`，`gpui/controls/scroll.rs` 为 `01fdee14b7d8749a768dda507769698b2b990af334bb19f2a5b23ca775114fef`；`denoise.wgsl` / `trace.wgsl` 分别为 `5ccd3f1b160e587ebc29de22691863b87cde6bad0af8b63c42aafb915139397a` / `c31a07328cf204b15ab13b88959dbd3ddce6ee07956c0a6f82b9742de412b540`。输入框与原图摘要仍分别为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3` / `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 验证边界：最初独立 UI manifest 无锁被 `--locked` 拒绝，随后沿 app 既有锁运行显式 source integration target；未创建新锁。GPUI 默认 test 发现无关 `readonly_lifecycle` fixture 缺 `node_pty_root/notification_executable` 后，改用本轮所属 `--bin/--test`，未扩修该业务 fixture 或声称全 suite 通过。首轮 shader 的两项旧源码拼接断言随 mode 分离更新后，所属 28 项全通过；实际 GPU fixture 曾正确拒绝媒体尺寸变化，改为同设备独立 renderer 后通过，生产准入保持。并行批次取消后无实现报告，SDK 执行已返而未回报用量/底层收费收口仍未知，未自动重派。本轮无依赖安装、源图上传、系统输入/剪贴板、窗口截图、认证/真实模型或全仓检查；静态定向 diff 检查通过。

## 历史快照：双尺度轮廓辉光

- `ui_material.rs/.wgsl` 使用同一中心、旋转和 scale 的双尺度轮廓源，有限平面同时供直视和真实次级光线；64 B uniform、默认 Bloom 关闭、EV 0 与白色图标保持。当前默认 SDR 显示链路经曝光截取后近源达白；媒体色管、AA、锐化与 coat 保持，非默认 blur/opacity 可能影响 main 3000 区域，完整外观继续待验。
- 少量授权验证：`/tmp/pion-hot-glow-material.log` 的 4 项 focused 与 `/tmp/pion-hot-glow-gpu.log` 的 1 项 actual GPU 通过。四种 RGBA/BGRA × Unorm/sRGB 目标覆盖生产功率 1.8 下近源 ≥245/255、外衰中远 >0、支持范围外 ≤2/255、原旋转/scale 下轮廓同距、真实反射，以及功率归零后直视亮核/宽尾和反射清余光。locked 离线 GPUI/独立 raytrace 构件通过，日志为 `/tmp/pion-hot-glow-build.log`、`/tmp/pion-hot-glow-standalone.log`。
- 新预览 PID `2974596` / window `1449`，cwd 为本工作树，实际 exe 为缓存 target 下 `pion-native-dev`，SHA-256 `ff17c434d693bbbf05dcbea6b007db977a76ed3c87f3325b66fbb4e56b588ae6`；`/tmp/pion-hot-glow-preview-1794845558.log` 记 Vulkan DiscreteGpu、EV 0、`1714×1382` 共享帧提交和业务关闭。新帧正常后再次核旧自有 PID `2933265` / window `1422`、cwd/exe/hash `6301b63780483eabd900057b8b5886362c0fccaacaa61e7a2bdd5a74737d73f8`，仅请求该窗正常关闭；旧 PID 已退出，`/tmp/pion-no-status-preview-1794844451.exit` 为 0，原日志记 sidecar exit/stdout close。新窗最终退出及实际发光/选择交互另验。
- 当前 `ui_material.rs` / `.wgsl` 摘要分别为 `b9bead4bfa5e3387a835fa2ca8cf6c02dddcad5d9e0cf3817d5f3bbb580e3366` / `404c29de4343e4bda8f975aa76043235c7c6cc14c1665cda99a5b6147a8a717c`。输入框源码及原图摘要仍分别为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3` / `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。定向 tracked/untracked 空白检查通过，无新依赖、联网、全仓检查、系统输入/剪贴板或截图；工具未打开实际 picker，平滑滚动继续暂停。

## 输入框上方提示移除收据

- 按用户要求移除 notice 状态、选择/取消/发送提示行和间距占位；真实 picker 的选中/取消仍结束选择动效，unknown 持原请求槽，固定诊断日志保原因类别，原草稿/IME/焦点与关闭屏障保持。Agent/发送/上传保持关闭，平滑滚动实现任务保留待继续，本轮未混入该实现。
- `/tmp/pion-no-status-host.log` 的 7 项定向回归通过（含无状态行源码契约与原 picker/控件），locked 离线构件见 `/tmp/pion-no-status-build.log`。`composer_view.rs` SHA-256 为 `4146468dcd51e1a81636b62bb90f4c5951fb4616abd5a5153da7b1ac1a6b8cd3`。定向 tracked/untracked 静态检查通过，无新依赖/联网/全仓检查/系统输入/截图。
- 新预览 PID `2933265` / window `1422`，cwd/exe/hash `6301b63780483eabd900057b8b5886362c0fccaacaa61e7a2bdd5a74737d73f8` 已核；`/tmp/pion-no-status-preview-1794844451.log` 记初始 `1714×1382` 共享帧提交，随后 compositor 元数据为 `2401×1382`。实际视觉/完整交互与最终退出继续分层待验。
- 旧 PID `2883821` / window `1416` 在本轮任何工具关闭请求前已退出，`/tmp/pion-icon-center-preview-1794843065.exit` 为 0，所属日志记 sidecar exit/stdout close；本轮未发送窗口关闭或输入操作。原图摘要保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。

## 纯白图标与共同变换中心收据

- 附件十字和发送上箭头统一为 `controls/icons.rs` 的纯白几何路径，发送金色底保持；forced-colors 使用黑底白边维持白图标对比。固定按钮槽的 `ButtonGeometry` 一次 prepaint 快照提供共同中心、icon 框与 frame；图标先旋转后缩放，玻璃与 HDR 柔光同源，命中框固定。光源沿 64 B uniform 的空余 indices.yz 传 scale 位，原实际 primitive index/176 B 主 uniform/48 B BVH ABI 保留。视口以真实 framebuffer/scale 映射，避免分数 DPI 取整偏移。
- locked 离线 GPUI/独立 raytrace 构件通过：`/tmp/pion-icon-center-build.log`、`/tmp/pion-icon-center-standalone.log`。宿主 6 项、布局/DPI 3 项与 UI/Scene 4 项定向回归通过：`/tmp/pion-icon-center-{host,dpi,material}.log`；包含纯白、几何箭头、非整像素中心、各向异性 pose 和 1/1.25/1.5/2 比例投影。`/tmp/pion-icon-center-gpu.log` 的真实 Vulkan 四格式扩展用例通过，生产轮廓内核在非零旋转/非等比缩放下保同中心、等距衰减与远端零光；原反射与熄灭检查保持。合成 GPU 及 frame 提交与实际图标/动效视觉分层记账。
- 新预览 PID `2883821` / window `1416`、target `1714×1382`，cwd/exe/hash `87fbb1111f62b2ad32b061efcae1f2089f97f56cfc0406ac972799598a07de40` 已核；`/tmp/pion-icon-center-preview-1794843065.log` 记共享帧提交、EV 0 和 Agent/业务关闭。新帧正常后核旧自有 PID `2837690` / window `1390`、cwd 和原 hash `dccbf84500891e868b55d55dd38e1a362ef466a645c3c9bf818cc25b3c9d4884`，仅正常关闭旧窗；旧 PID 已消失，`/tmp/pion-contour-preview-1794841834.exit` 为 0，原日志记 sidecar exit/stdout close。新窗最终退出及实际交互仍待发生/用户确认。
- 当前源码：`icons.rs` 为 `94b13cec597e4f730570d4a1956d3125af2163d2a72d0da6d3114b3b3be48e79`，`controls/glass_button.rs` 为 `3d4ae571cb67bd37a07481a31100c1dfc0b297b877e6376cfc64b5c42a0c6712`，`composer_view.rs` 为 `733653e5ebb812d37445a12e78b544c37a9b9789e92552aad1ff3aa20bbba4da`，`glass_window.rs` 为 `f37e9f5fc1c9b3babd5409dc353b8424e3879fa7c5c1792f29bafa79ba04faf5`，`ui_material.wgsl` 为 `d5414634e81a86c7563b09db08cc3205c9779019e3e15fc73075039cbef4f830`。定向 tracked/untracked 静态检查通过；原图 hash 保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。无新依赖、联网安装、全仓检查、系统输入/剪贴板或截图，原 owner/picker 与业务门保持。以下旧快照收据各守原范围。

## 历史快照：轮廓柔光与微椭圆修正

用户实际反馈上一版光球/长束外观错误，点击形变未见。本轮删除 `ButtonFrame` / `UiEmission` 的 beam 参数与方向光计算，仅保真实轮廓柔光。按压增加 mouse-down/held/up/out 生命周期，快速点击首帧即压缩；选择器仍仅在原 Click 启动，无提前 OS 动作或模拟选择完成。新增 `ELLIPSE_GLASS` primitive kind，沿原圆形玻璃求交器将射线起点/方向作同一 XY 仿射变换（方向保原长度，t 沿原单位），法线逆转置回世界坐标；CPU 拾取、Scene actual/rest/baseline、BVH、ROI 和媒体 secondary 同源，原 48/64/176 B ABI、分离 Z 层和光学预算保持。

- locked 离线 GPUI 与独立 raytrace 构件通过：`/tmp/pion-contour-build.log`、`/tmp/pion-contour-standalone.log`。宿主 7 项、纯动效 4 项、UI/Scene 4 项、shader 28 项与 ROI 4 项定向回归通过：`/tmp/pion-contour-{host,motion,material,shaders,region}.log`。无新依赖、联网安装、全仓检查、系统输入/剪贴板或截图。
- `/tmp/pion-contour-gpu.log` 的真实 Vulkan GPU 扩展用例通过：四格式的颜色/帧替换、原反射与熄灭保持；圆形按钮压缩后，旧顶部像素 guide 从 3001 变 3000、中心保 3001，确认实际求交形变。直接执行生产 `ui_material.wgsl` 内核，tip/side/corner 离轮廓相同距离亮度一致，有限支持外为零；仅合成目标/64 B 样本回读，完整实际视觉/输入/性能仍待验。
- 新预览 PID `2837690` / window `1390`、target `1714×1382`；cwd、实际 exe 与 SHA-256 `dccbf84500891e868b55d55dd38e1a362ef466a645c3c9bf818cc25b3c9d4884` 已核。`/tmp/pion-contour-preview-1794841834.log` 已记 Vulkan DiscreteGpu、EV 0、有限媒体平面与共享帧提交，业务/Agent 关闭。工具未主动打开 picker 或注入按键/鼠标；新窗实际 hover/press/选择/取消与最终退出继续保待验。
- 新帧正常后核旧自有 PID `2752483` / window `1370`、原 exe hash `9626d078b29a6a05bb7da17bdfa3a81e166468d53048a5b55be183b81d587a50` 及 cwd，只正常关闭该窗。旧 PID 已消失，`/tmp/pion-attachment-preview-1794839487.exit` 为 0，原日志记 sidecar exit/stdout close；无其他实例关闭请求。原图摘要保持 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 当前实现快照：`animation.rs` 为 `1cc2e22fb2cf00628ba8af929e174eef47bc656240c6d1ca4e94943b7aa41068`，`composer_view.rs` 为 `2129043ffc883c55a21b480248e03b884a9c04c110598768ef740a01be7d4c27`，`trace.wgsl` 为 `261f6d5009ff6d0272f5065800a39d50d67e3ea0f1d2f814ea22a46abc80f05f`，`ui_material.wgsl` 为 `48002ff38c53ae44985fd28cc53044a4827f43ab789239d2beda624813b73983`。定向 tracked/untracked 静态检查通过；以下旧快照收据保原范围。

## 旧附件四向光快照收据

- 本轮 GPUI/独立 raytrace 的 locked 离线构件通过：`/tmp/pion-attachment-build.log`、`/tmp/pion-attachment-standalone.log`。宿主 7 项定向回归通过（居中几何、时钟/picker 偏好、原请求与 unknown 槽、编辑区换算及布局），见 `/tmp/pion-attachment-host.log`；纯动效 3 项见 `/tmp/pion-attachment-motion.log`。Scene/UI 转换与 shader 契约 4 项见 `/tmp/pion-attachment-raytrace.log`；相关 shader 28 项、ROI 4 项见 `/tmp/pion-attachment-shaders.log`、`/tmp/pion-attachment-region.log`。
- `/tmp/pion-attachment-gpu.log` 的真实 Vulkan 非 CPU GPU 用例通过。128×64 合成目标覆盖四种 RGBA/BGRA × Unorm/sRGB：原有限媒体平面与六阶灰、帧替换、非空 UI 快照、两玻璃 XY 重叠时 guide=3001、真实 UI 源的反射正例、零功率清反射、最后屏内玻璃移除后 guide/ref 清零、相同快照保历史。回读仅合成目标的颜色/guide/reflection，实际字体/整形、曲面完整外观、窗口交互与峰值性能继续待验。
- 集成时修正：浮点转换测试按容差核验；最近玻璃 miss 保无命中哨兵，避免媒体次级路径误吸收；任一 UI 玻璃反射归反射通道；末个屏内玻璃移除触发 seed；错误分支显式收 validation。只读复核提出 Entity 缓存疑点后，已核固定 GPUI `view.rs` 的 `!window.refreshing` 缓存门，保复用 `window.refresh()` 的 Root/Composer 同帧失效路径；选择完成保持当前焦点。最初跨独立 manifest 的 `-p pion-raytrace-lab` 调用被 Cargo 拒绝，随后用所属 manifest 完成上述验证。
- 前轮按钮排除的真实 mono GPU 两项与编辑区换算两项已通过：`/tmp/pion-button-outline-gpu.log`、`/tmp/pion-button-outline-region.log`。本轮正文/占位描边与按钮原样范围保留，几何十字无 glyph 描边；相关后端未新增改动。
- 新预览 PID `2752483`、compositor window `1370`、target `1714×1382`；cwd、实际 exe 与构件 SHA-256 `9626d078b29a6a05bb7da17bdfa3a81e166468d53048a5b55be183b81d587a50` 已核。`/tmp/pion-attachment-preview-1794839487.log` 记录 EV 0、Vulkan DiscreteGpu、有限媒体平面、1px atlas 描边与共享帧提交，Agent/业务保持关闭；最终退出尚待实际发生。
- 新帧正常后，再核旧自有 PID `2311811` / window `1365`、cwd/exe 及原 hash `98adfb33518042664f751d9838b79e378982f5e12faa300f3ac87cdcec0bd154`，仅发送该窗正常关闭。旧 PID 已退出，`/tmp/pion-outline-preview-1794827029.exit` 为 0，所属日志已记 sidecar process exit/stdout close。手动 PID `2229620` 本轮查询已不存在，工具未对其发送关闭或输入。
- 源码快照：`animation.rs` 为 `33eacfef86a9b4aad6503c70c7d80b01797b10cdef6ecba161a0662a7dc44a16`，`composer_view.rs` 为 `bd43169560b1b30130627b8d2944a1e1729c8638733f6c80d6c44cff1bdf902b`，`glass_window.rs` 为 `89d9bc4606d71fd51f2ea44d82686e588430618d43c0847b7e09dc3b24422c12`，`file_picker.rs` 为 `763cf33862eb28fb7d63620a30dc756bcdd30790adc72eb5ca06efe671b50576`；`renderer.rs` 为 `57335b3f6d2d506f38039e9139d998d1e100b4f8a0ae2dbe9a3dfd0bae325713`，`trace.wgsl` 为 `d2cb59a679f86c3ebee189cb290af6ca48aaa7c23da5e50af9a0ee4cdd071bc2`，`ui_material.wgsl` 为 `87ea53dfaade858671ca182b9ca093ea42e75ae08df8c5712a425aefb1e4a6a0`。
- 原图片 SHA-256 仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。定向 tracked/untracked 静态检查通过，无新依赖、联网安装、系统输入/剪贴板、桌面/窗口截图或全仓检查。工具侧未主动打开选择器；实际 hover/press/选择/取消/关闭与 IME、减少动效/forced-colors、视频完整矩阵和视觉性能保待验。

## 黑描边、有限媒体平面与 1.5 倍布局收据

- 最终 locked 离线 GPUI/独立 raytrace 构件通过，日志 `/tmp/pion-outline-final-build.log`、`/tmp/pion-outline-final-standalone.log`。无新依赖、联网、系统输入、剪贴板、窗口截图或全仓检查；原图及忽略的本地媒体选择保持。
- `/tmp/pion-outline-final-gpui.log` 的注册 1 项与描边 2 项通过。GPU 用例使用维护中的真实 `vs_mono_sprite`/`fs_mono_sprite`、112 B sprite 与合成 atlas，覆盖四种 RGBA/BGRA × Unorm/sRGB、原 quad 外新增黑环、浅色填充、父级半透明一次应用、可见 content-mask 正负例、禁用和相邻 tile 隔离；仅合成目标回读，无真实字体或桌面采集。subpixel 源码已接，实际 LCD/整形/IME/forced-colors 与非正交变换矩阵继续待验。
- `/tmp/pion-outline-final-layout.log` 的一项布局尺度回归通过，核最大宽 1710、最小高 102、正文 24、按钮 57/66；原 Input Entity、外围边距与响应式收拢源码保留，实际多行/最小窗口几何仍待验。
- `/tmp/pion-outline-final-raytrace.log` 的 5 项通过：默认 Bloom 关闭/原边宽与 EV、媒体平面反射几何、SDR 灰阶、WGSL 合同和真实 GPU 媒体回读。四种 attachment 下后方黑列而其它图域高亮彩色时，平坦玻璃中心 RGB 各通道 ≤2/255；红蓝通道、全绿换帧与六档灰阶仍通过。倾斜镜面真实可达后方平面的正例为纯几何黄金；实际弧边/完整粗糙度视觉继续独立验收，原光学分支与 F0/RR 保原。
- 当前新窗 PID `2311811`、compositor window `1365`、target `1714×1382`，cwd 已核为本工作树、exe 为缓存 `pion-native-dev`，SHA-256 `98adfb33518042664f751d9838b79e378982f5e12faa300f3ac87cdcec0bd154`。日志 `/tmp/pion-outline-preview-1794827029.log` 确认 finite cover plane、1.00 physical px atlas-only outline、EV 0、Vulkan DiscreteGpu、同 surface 共享帧及业务/Agent 关闭。新窗保留供用户确认，其最终退出收据待实际发生；该窗口收据为启动与命令提交，目视效果继续待验。
- 旧自有 PID `2054705` 在本轮启动前已退出，所属 `/tmp/pion-color-contrast-preview-1794823419.exit` 为 0，原日志记 sidecar process exit/stdout close；手动 PID `2229620` / window `1362` 未发送关闭请求或系统输入。原图 SHA-256 仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 本轮关键摘要：`trace.wgsl` 为 `fefa8384188cf6e16864a07fb55a6cffe6d952910f3ccdc10a5522425c6fc1a3`，raytrace `renderer.rs` 为 `33294c8d21961e06c5919a8d149e1e3665a6d789b013a928dc8b6b33fa58cc07`，`text_outline.wgsl` 为 `97996d75910224e04e0e8190a29496a86b5319a14d4149573d4b2e9eb48bfc63`，后端 `wgpu_renderer.rs` 为 `76a515a8c85cca11609ff706ef1665924f05fbfba05c44494a49dd116eaffd21`，`composer_view.rs` 为 `171346828cb696fd7d3217dc0f852e6d736cb40ed797425ceb2d84e9b52f45a7`。以下旧动态反色/全景映射收据仅对应原历史快照。

## 边宽、SDR 色彩与局部字形对比收据

- 默认反射边宽已统一为 0.005，范围与 F0 保原。Raytrace 精确默认值、SDR 转换/Naga 与实际 Vulkan GPU 媒体回读通过（`/tmp/pion-color-contrast-raytrace.log`）；默认 Scene 的真实测试名为 `scene::tests::glass_default_is_neutral_dielectric`，其单项通过见 `/tmp/pion-color-contrast-scene-default.log`。前一集中命令中的 `scene_tests::...` 未匹配，未据此声明执行。
- 实际 GPU 媒体用例覆盖 RGBA/BGRA × Unorm/sRGB attachment，0/32/64/128/192/255 灰阶输出差值至多 2/255，并核红蓝通道、环境反射及全绿换帧清历史。该隔离用例关闭 Bloom/锐化；实际图片继续沿已确认的曝光、AA、Bloom 和锐化，因此完整显示像素仍随这些控制变化。
- `/tmp/pion-color-contrast-gpui.log` 的注册回归及 3 项局部对比回归通过。GPU 用例编译受维护的真实 `fs_mono_sprite`，先画背景/selection-like 底色，再调用与窗口共用的 ROI copy helper，Load 续绘后回读；RGBA/BGRA × Unorm/sRGB 均覆盖黑、白、96/128 灰、红色、ROI 外原色、clip、alpha/coverage 及禁用对照。subpixel 接线有源码契约，完整原生 scene dispatch/字体整形、强制色彩及交互仍待本机矩阵验收。
- 首次编译因 helper 类型名 `wggpu` 拼写失败，原日志 `/tmp/pion-contrast-gpu.log` 保留；修正后定向回归通过。最终 GPUI 和独立 raytrace locked 离线构件通过，日志 `/tmp/pion-color-contrast-build.log`、`/tmp/pion-color-contrast-standalone.log`；无新依赖、联网、系统输入、剪贴板、窗口截图或全仓检查。
- 当前图片窗口 PID `2054705`、compositor window `1358`，target `1714×1382`。已核 cwd 为本工作树、exe 为缓存 `pion-native-dev`，SHA-256 `77d83683c30dde45c61c7e3146b678f28a616c364e808deae24480e6aca83724`。日志 `/tmp/pion-color-contrast-preview-1794823419.log` 记录 Bgra8Unorm、实际 1140×68 输入 ROI 的 glyph 前 GPU copy、EV 0 和共享帧提交；局部快照 310,080 B，另有 32 B uniform，driver/在途/峰值另计。业务与 Agent 保持关闭。新窗保留供用户确认，实际外观、阅读舒适性与完整输入/F12 待验，最终退出待实际发生。
- 启动前旧自有 PID `1945411` 已退出，原 `/tmp/pion-media-environment-preview-1794820508.exit` 为 0，所属日志已记 sidecar process exit 与 stdout close；本轮未额外发送关闭或系统输入。原图片摘要仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`，文件与本地媒体选择保持原样。
- 当前核心摘要：`glass_shape.rs` 为 `2239c754143fcdcaa1d5549adbfaad4974760781acf9930e58248600f1a910c2`，`resolve.wgsl` 为 `37075f53baac837e8423c31b4dc4c8fb5560d8aff4c045f6ed01427598229870`，后端 `wgpu_renderer.rs` 为 `88e95da7d19587cc95ad492733e23f99c13af6306fc67a8927e7257a5226328b`，`text_contrast.wgsl` 为 `8b118b9a9f0495a3c323debf882f04b1e76ce839e9ccd612f511e2777fc52d22`，`glass_window.rs` 为 `e3e30a4ae53a8897d7875e8a0b6698bc197e2b172cacc2af226438c054b7f5f2`。旧收据保所属快照。

## EV 0 与媒体环境反射收据

- 最终 `cargo build --offline --locked` 的 GPUI wrapper 与独立 raytrace bin 通过；日志 `/tmp/pion-media-final-build.log`、`/tmp/pion-media-final-standalone.log`，沿原离线缓存和锁，无安装或联网。
- `/tmp/pion-media-final-raytrace.log` 的 5 项定向回归通过：EV 0 默认、方向 cardinal、WGSL/Naga 与 media miss 契约、source/sequence 门，以及显式实际 Vulkan 非 CPU 设备的离屏像素回读。后者用左红右蓝源验证玻璃反射见蓝、背板只见红，再上传全绿帧核旧红蓝清除；回读仅合成测试 target，无桌面或应用窗口截图。
- `/tmp/pion-media-final-video.log` 的 5 项通过，覆盖视频参数、VFR/暂停/后退时钟、实际 n/PTS/time_base 配对及行缓冲背压，以及真实系统 FFmpeg 解码。显式合成 `/tmp/pion-media-env-fixture-1794819260-tagged.mp4` 为 32×16、PTS 0/0.2/0.6/1.2 秒的 BT.709 H.264；实际 RGBA 顺序/暂停/正常 EOF 与第二实例满槽停止均已核，退出另核原 Child 槽清空、stdio 与 join 收口。helper 实际版本为本机 FFmpeg/ffprobe n9.0.2，仅对应当前系统组件。
- 最初两份 FFV1/MKV 与 MP4 fixture 的 encoder 参数未形成 primaries/transfer 元数据，严格探测拒绝；失败原日志 `/tmp/pion-video-process-smoke.log`、`/tmp/pion-video-process-smoke-mp4.log` 保留。显式 `setparams` 标注后的独立 fixture 通过，未放宽媒体准入。另一次默认值筛选命令匹配 0 项，最终回归已按真实完整测试名执行。
- Node 的背景/视频配置与 CLI 覆盖 2 项通过，收据为本轮工具输出；纯单元初轮与最终集中验证分开，未运行全仓类型检查或全仓测试。
- 当前图片新窗 PID `1945411`、compositor window `1351`，target `1714×1382`。已核 cwd 为本工作树、exe 为 `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`、SHA-256 `3ed54da16a50f05c9572e4e98eadc1bceeb024216024abdbecccdb805f6c94c9`；日志 `/tmp/pion-media-environment-preview-1794820508.log` 确认 source 0 原图纹理与方向环境、EV 0、Vulkan DiscreteGpu、同 surface 帧提交及 Agent/业务关闭。原图片摘要仍为 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。
- 此新窗保持打开，最终退出收据待实际发生。此前自有图片窗 PID `1767749` 已退出，所属 `/tmp/pion-image-background-preview-1794816300.exit` 为 0，原日志记实际 sidecar exit/stdout close；本轮未向手动实例 `1801123` 发送关闭动作，其后续进程已消失，关闭事实保所属来源。
- 实际视频 GUI 播放、用户实片兼容性、中文 IME/Shift+Enter/F12/按钮及视觉完整矩阵继续待用户验收；本轮视频证据限真实 decoder/clock 与分离的真实 GPU 媒体反射，完整窗口视频闭环与性能峰值待验。关闭未知/设备丢失/worker panic 仅源码保守路径，故障注入待验。未执行系统输入、剪贴板或业务调用。
- 当前核心源码摘要：`renderer.rs` 为 `5cc59b8f9dc45c807c5eb6a67850e7c049ed3573633a7e5c7fda82c7b5bc09dc`，`trace.wgsl` 为 `3487c3c0e23b4f1a354f3e971c97d68f3b232a8ad8cccc87dd731332380cb0b2`，`background_video.rs` 为 `3f0b3a038fd52a51f85b1050c415c7a47817bb6f49bf158d9a2856c064b23085`，`video_clock.rs` 为 `b6da425efe05a6e233f2084c9a8069184402bf131787139046493a7e421c4b11`，`glass_window.rs` 为 `f820d2c6d0fdd8f0ae1d6d8004aed47c090a56c5539c0d08c846dfdfac50f4d7`。下列旧收据保所属快照。

## 临时图片背景验证收据

- 图片 `./20261116-005906-05fccc2c.png` 经文件头确认 PNG、2880×2880；SHA-256 `60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032`。读取前后摘要一致，源文件保留。
- 用户指定路径只写入已核 Git 忽略的 `native/gpui/dev-runtime.local.json`。现有 image codec 增加 JPEG feature，固定版本与离线锁保持；`cargo build --offline --locked` 通过，日志 `/tmp/pion-image-background-build.log`。
- 定向 `image_background` 的 3 项覆盖字节预算、center-cover 与图片/玻璃 shader 契约和解析；Rust 显式背景/probe 参数及 Node 背景配置参数各一项通过。日志 `/tmp/pion-image-background-tests.log`、`/tmp/pion-image-background-args.log`，Node 收据为本轮工具输出；未运行全仓检查。
- 统一入口新窗口 PID `1767749`、compositor window `1333`，标题 `Pion — Glass UI · F12`，实际 target `1714×1382`。已核 cwd 为本工作树、exe 为缓存 target 的 `pion-native-dev`，SHA-256 `859e381c5cd23c7582d851f790f09aa59b182a5832ffc97c1063f07a2abc3e20`。日志 `/tmp/pion-image-background-preview-1794816300.log` 确认离散 Vulkan、图片上传、center-cover、玻璃共读与共享帧提交；实际外观与完整输入交互继续待用户验收，未执行截图或系统输入。
- 新窗正常提交后，按原 PID/cwd/exe/hash 与 compositor ID 复核，仅请求旧自有 window `1327` 正常关闭；旧入口 `/tmp/pion-glass-ui-preview-1794815160.exit` 为 0，日志已记录 sidecar stopped、process exit 与 stdout close，旧 PID `1722873/1722874` 均退出。该收据限旧实例正常关闭；新图窗口继续保留供用户查看，其最终退出与故障矩阵另记。
- 图片快照的 `renderer.rs` 摘要为 `1b3c9123223926de68a7ccfc69853d3b3440853a5125915dccedeb1bac956cf6`，`image_background.rs` 为 `35fa9165f1bbcbd1b8684e2d499a6989c9e59bde84b749af975fdfd81e7fd823`，`trace.wgsl` 为 `f6a261bb76178db6582e883417e70faf8d19839c1878ee0e27d7b40457f24a29`。

## 初始输入框验证

- 用户已批准现有缓存离线更新锁文件、构建、少量定向回归和新预览窗口；系统输入、剪贴板与真实业务保持独立许可。
- 已通过统一入口离线构建、玻璃布局/真实 ROI 投影回归及注册唯一性/退休/错误锁存回归。首次离线解析因缓存中的 yanked transitive 失败，沿历史已锁条目恢复；后续 locked 构建通过。
- 上游后端的直接 lib-test 编译因其发布包未带完整 headless 测试依赖而失败；注册测试随后由应用侧 integration target 引用同一受维护源码，定向回归通过。该失败保留，未启用或运行上游 GPU 测试集合。
- 新预览已提交真实共享帧，见下节；编辑、中文 IME、F12 与完整视觉仍需本机操作验收，源码、构建与窗口事实分别记账。

### 初始输入框快照收据

- `cargo build --offline --locked --manifest-path native/gpui/Cargo.toml` 与独立 `native/raytrace` bin 构建通过，日志为 `/tmp/pion-glass-ui-build-final.log`、`/tmp/pion-glass-ui-standalone.log`。
- 定向 `glass_surface`、`frame_underlay` integration target 与 `shader_tests::shaders_parse_and_validate` 通过；对应日志为 `/tmp/pion-glass-ui-geometry.log`、`/tmp/pion-glass-ui-registry-focused.log`、`/tmp/pion-glass-ui-shaders.log`。上游完整 lib-test 编译失败日志为 `/tmp/pion-glass-ui-registry.log`，未冒充该集合通过。
- 统一开发入口以已构建 binary 显式启动，无业务路径。窗口 PID `1722873`，cwd 为本工作树，exe 为 `$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev`，SHA-256 `d9d130e8a908dd8f7b6777cbda9a23a37af29bf61e1073be15b91908a0b9d5ea`；已核 `/proc` 身份及 compositor window `1327`，标题 `Pion — Glass UI · F12`，实际尺寸 `1714×1382`。
- 日志 `/tmp/pion-glass-ui-preview-1794815160.log` 确认诊断 sidecar、`Vulkan DiscreteGpu`、共用设备/surface，以及 glass/GPUI frame submitted。该记录证明本机启动及命令提交；合成器实际像素、焦点、文本/IME/F12 交互及性能继续待用户确认。
- 启动前未发现旧预览实例，本次未关闭他者窗口。新窗口保留供目视，正常关闭及 Node 双屏障实机收据待该实例实际退出；未知完成隔离分支尚无新故障注入实证。未执行系统输入、剪贴板、认证、远端模型、全仓类型检查或全仓测试。
- 本次源码核心摘要：`glass_window.rs` 为 `b82c00cfe91b8992dd3747245cd6ccfc49fa86fa7a7325e8dcb72fedbf1378a0`，`composer_view.rs` 为 `ce48dde9986c2ab722f2a02f129d6d2c98b62c947d5daa39d97dfa78ffb7fa65`，`renderer.rs` 为 `3df750d8e8c610dd7166a7ac1fa43e1ee13341368570b81f7b708437b8c79faa`，本地后端 `wgpu_renderer.rs` 为 `dd990a9f055177ce27a1ce502922bd18b607871d5ab6995f314a9632bf551c5e`。历史收据继续守各自源码范围。

## 状态前景与宽倒角源码及隔离收据

**源码。** GPUI 全帧可描边字形保原填充并加黑边，forced-colors 跳过 GPUI 描边，彩色字形及非字形保持原路径；F12 有独立文字绘制。22px 页签标签以文字下划线标键盘焦点；填充梯形 48/80×12 logical px，下沿内收 2px。聊天用户右、AI 左，正文 19px；展开仅见当前一条详情。状态条可见且窗口活动时，曲线在当前阶段标签下持续流动，包括本地回放前后；曲线只画 GPUI 前景，隐藏、失焦、F12、强制色彩或减少动效时冻结。业务保持休眠。

**光学。** 相比冻结的 902 源码，侧栏保持原深度，顶栏在实测贴合面平切并下座至侧栏倒角唇后；倒角 T 按真实有限出射、内反射和弦长磨砂，UI 灯 R 共用单一有限面 GGX，无浅瓣。聊天玻璃直接扫描描述符，无 Y 带；确定性缓存层与失效门保持，光学失效一次全帧 dispatch、命中零次。

**复现与隔离检查。** 临时根 `/tmp/pion-before-wave-bevel-irh4e28s/`，`baseline/` 为冻结对照。宽倒角复现用 `.054` 边宽、反射粗糙度 `.05`、毛玻璃粗糙度 `.4`（R.05/T.4），仅用于隔离 fixture；保留真实偏好和其后的独立改动。

- `status-wave-source.log` 仅源码和静态复核；`glyphs/` 有定向宿主、字形 WGSL 和 F12 面板收据；`tall-tab-gpui.log`、`tall-tab-abi.log` 为定向页签/ABI。早期跨子改动 WGSL 与缺字体测试入口失败仍留原日志。
- `join-1000/live-cpu.log`、`live-wide-final{,-frost}.log` 为接缝几何及宽倒角/磨砂定向读回；`transmission-1000/final-iso.log` 为独立 T 路径 RTX 5090/Vulkan 读回，`.005/.054` 两宽度的有效出射样本无人工暗点，真实暗样本保持。该目录的 `final-integrated.log` 当时因混合 shader 接口不一致失败，独立通过不覆盖该次失败。
- `lamp/receipt.md`、`lamp/{fixed-final,frozen-verified}.log` 为同几何有限灯 A/B；统一粗糙反射列积分与方向空间参考相差 −5.45%，冻结版 +88.26%。旧底环宽峰阈值的未通过项留原记录。

以上仅为源码及各子快照收据；完整合入结果另记，未据此签收桌面观感、交互或性能。

## 904 合入收据

- `release1.exit=0`，24 个定向阶段均返回 0：两个离线锁定入口、状态/聊天/页签/输入与键位、全窗字形门、F12、Naga、宽接缝、灯面、缓存、裁剪、frost、活动媒体与有限透射。独立的实际 mono 字形读回另见 `glyph-hw/run-T6Emz42U/`。键盘和布局模型验证、共享帧提交与人工观感分别记账。
- 数值修正：平面与缓坡的透射保单中心，陡坡在真实投影弦上作正权重分层积分，从已覆盖、部分覆盖到背景都按原面积计权。单轮廓最多 25 个径向样本 × 5 条切向线；叠加轮廓由至多两条边驱动裁分，极窄多重交叠仍有有限采样误差。全部路径共享出射、吸收与沿程磨砂；后方确实失光的方向保暗。没有全屏亮点滤镜。
- RTX 5090，1714×1382，边宽 .054 / R 粗糙度 .05 / T 磨砂 .4。在白底、分离 T/R 的输入框/附件/聊天对照中，完全覆盖且参考有光的误黑样本由冻结版 602/2/0 降至 0/0/0；旧中心读数含混合轮廓的 625/2/2 另计。独立头像探针 (474,365) 两相位红通道 T 由原中心零值改为 .03281/.09943，256² 参考 .03719/.10232；原壁纸下两相位仍有正透射。接缝实测、独立有限源峰位、实心梯形内部/边外、剪裁边及真黑背景均有单独读回。见 `T-area/frozen.log`、`critical-roi/points.log` 和 `release1-{transmit,holes,trap,join,site,footprint}.log`。
- 预览 `902→904`，工作区 2，窗口 904 / native 3359529 / launcher 3359516 / wrapper 3359513，原 2880² 图片，共享提交 1714×1382，业务关闭。应用 SHA-256 `4fb45da7115e1b5d7fd35a73dbe1be9c0856c9ccbe66be1d2e2d80e4192934d0`；启动时读到的偏好 SHA-256 `860f42f91066bc064c99eee363752b0a19adf5cfdaa1ea3b40e7713d0f6ec810`（全局边宽 .005、反射粗糙度 .08、透射模糊 .6）。原偏好后续修改保留；复现参数仅用于测试。新窗共享提交且双边身份复核后正常关闭 902，旧 launcher 退出 0，sidecar process exit/stdout close 已观察。904 保持打开。窗口凭证 `/tmp/pion-wave-glass-preview-YWERietV/`，定向流水 `/tmp/pion-before-wave-bevel-irh4e28s/`。
- 中间快照 GPU 调用 3202156、3202602、3210097 缺少可信完成凭证，保留各自 owner。早先的 #21 同样独立。#3 继续保留真实桌面观感、动画/键鼠/IME/chooser、动态视频与持续性能验收。

## 905：帧节奏、低位灯与状态轨道

- 同一 RTX 5090 Vulkan / 1714×1382 原壁纸布置，904 冻结对照见 `/tmp/pion-before-paced-wave-UIqmBS9e/optics/{base,c3}.log`。边宽 .005 / 反射粗糙度 .08 / 磨砂 .6：移动灯或附件触发的光学 pass 从 32.7–33.0 ms 降至 9.3–9.5 ms；新媒体帧 33.2→13.8 ms。边宽 .054 / .05 / .4 的移动仍约 120–121 ms（此前约 126 ms）。这组计时测 GPU 光学 pass，冷启动编译、GPUI 与实际持续呈现另计。
- 窄倒角按真实宽度约束分层样本、复用覆盖弦；空像素旁路。聊天粗筛掩码只在一次 dispatch 内服务同批像素，无持久区域工作队列。状态帧以前也命中光学，仍对新目标重跑全帧 resolve；复用已验收的静态壁纸底图后，10 个测试目标（含一次几何修改和一个复制不支持的目标）的 resolve 10→3，聊天 setter 10→2，实际布局变更均为 2。窗口 905 实际日志亦记录了 1714×1382 底图复用。显式图像预算含可选缓存；视频/程序化、光学变动和不支持复制仍走原路径。
- 页签灯高 5.5 logical px、48/80 px、下沿内收 1.25px。近贴面与背面开口限制离体镜像，单一锐利直视面保留。黑墙宽倒角时原先 y60 的蓝峰被压下，常用窄宽度的主反射落入直视灯芯，顶栏外保持无页签增量；完整用例见 `/tmp/pion-before-paced-wave-UIqmBS9e/paced2-{tab,lamp,join}.log`。
- 普通会话四阶段、Bot 三阶段，完成勾、暖色活动点及待处理空环同行。本地回放保真实来源区分；展开只显示当前详情。波峰向实测圆点连续移动，重定向保留位置和速度；跨一阶段约 0.58 s 达到 95%。局部紫金光只绘在状态条上。减少动效、强制色彩、失焦/隐藏与 F12 冻结。
- 两入口锁定离线构建、Naga、对话/按键/短窗/预算、Vulkan 实心灯与宽接缝、传输黑点、聊天裁剪及底图复用定向阶段通过。前一轮页签短窗断言仍用了旧高度，已更新并由 `host-final-tabs.exit=0` 复验。新窗口工作区 2 / 905 / native 3419197 / launcher 3419189 / wrapper 3419188；共享帧后复核双方身份并正常关闭 904，旧 launcher 退出 0、sidecar exit/stdout-close 已观察；905 保持打开。应用 SHA-256 `fd8ae8362102d2335694bfd3009e5a2cfda5fb479b79227e9f665c50a007838b`，启动偏好 SHA-256 `8889ad184da9c46f140f454690c2961e4ede58f4d26e0dcfc9b4dab29e8bcad1`，启动仅读取。凭证 `/tmp/pion-paced-glass-preview-LBwzg1xz/`。持续呈现、真实交互与观感仍归 #3。

## 909：局部灯光与状态玻璃

- 移除状态条约 83% 不透明的深蓝填充；展开和折叠沿用原实测玻璃，强制色彩保原高对比。状态轨道用同一条彩色曲线连接直段和弯曲段，局部紫蓝柔光随峰谷及阶段平滑移动；仅绘 GPUI 前景。
- 顶栏保 5.5 px 实心灯芯。按同一梯形接触点增加上 12 px、左右 9 px 内的冷青羽光，经 3003 归属裁剪。光在玻璃滤镜后合成，沿用曝光，保持独立 T/R；无第二个灯、全屏 Bloom 或新纹理。1714×1382 黑墙 Vulkan 测得中心列蓝通道增量 117→106→78→36→0，栏外测试点为 0；完整灯芯保 [232,255,255]。见 `/tmp/pion-before-local-light-KSyoKYjZ/tab.log`。
- 两入口锁定离线构建、Naga、合成顺序、11 项状态用例及定向 GPU 读回通过。工作区 2 / 909（native 309747 / launcher 309739 / wrapper 309738）已提交 1714×1382 共享帧并实际复用壁纸底图，905 正常退出且 sidecar 双屏障已观察。启动偏好原样，909 保持打开。凭证 `/tmp/pion-local-light-preview-7uJt8GmF/`；峰谷光感和透明度留实际观感验收。

## 910：侧栏光源复用

- 顶栏仍为单个 48/80×5.5 logical px 实心梯形；常规下沿内收 15 px，发光平面高于该处玻璃 12 px。撤掉 `tab_cover`、裁剪羽光和背面专用微百叶；覆盖、有限可见性、GGX、亮度和颜色沿侧栏路径。1714×1382 黑墙分离读回：.054 边宽的灯芯外亮区与灯芯相接，离芯 5 px 以外峰值 ≤ .000226；.004/.005 窄边的灯芯外亮度随粗糙度和相位变弱。关闭反射只保实际灯芯。
- 状态轨道 prepaint 以实测峰谷提交至多六段侧栏同款裁剪圆端灯（9100–9105）；GPUI 保低亮引导线和原状态标记，移除阴影叠光。静止停帧；变动沿同一光学失效。Vulkan 读回确认灯芯外 R、透射不变、清灯复原、同输入命中缓存。测试场景单帧光学约 1.7–1.8 ms；原壁纸完整窗口持续帧率仍待测。
- `/tmp/pion-before-unified-status-YZpQG5jq/unified1.exit=0`，两入口及 10 个定向阶段和数值读回日志以该目录为准。工作区 2 窗口 910（native 353117 / launcher 353109 / wrapper 353106）已提交 1714×1382 共享帧；双方核验后 909 正常退出 0，观察到 sidecar exit 与 stdout close。910 保持打开。应用哈希 `0cbe7e15a5344e7d3a434d789711765fe62751b825f07dc9b514c2b3b895ff02`，偏好启动哈希 `0abe5f05f5c8116a4bcc489cf838992064ef760000b23eb6ccd38591754b7eba`，仅读。凭证 `/tmp/pion-unified-status-preview-E0jWWBwG/`。

## 919：双曲线薄面与五倍源功率

- 顶栏源功率由 2.70 提至 13.50，状态波峰两段由 1.8 提至 9.0，连接段由 0.9 提至 4.5。仍用同一有限光源和玻璃反射，无额外辉光。Vulkan 顶栏剖面确认窄、宽倒角的灯芯外线性反射随源功率成五倍；显示受曝光和饱和限制。
- 状态轨道由固定浅弧和持续波动曲线围成一层半透明薄面。波动边的活动波峰由至多六个相接的原圆端灯组成，阶段保持不变时仍起伏；失焦/隐藏/F12/减少动效等沿原门暂停，并在恢复时重新锚定时间。状态玻璃、标记、回执和上下展开不变。
- `/tmp/pion-before-dual-wave-nkEzZa97/dual2.exit=0`：双入口离线锁定构建、16 项状态模型、短窗、实际顶栏功率和侧栏式线段灯 GPU 用例通过。工作区 2 / 919（native 388356 / launcher 388348 / wrapper 388347）已提交 1714×1382 共享帧；核验双方后 910 正常退出 0，有 sidecar exit/stdout close。919 保持打开，启动时原偏好 SHA-256 `0397de5dd0397a335f3034f7f2b4f2a95afb697dd94597e91a7a0989506d9f5a`，凭证 `/tmp/pion-dual-wave-preview-xPrAAKcd/`。持续帧率和实窗观感留 #3。

## 920：顶栏灯距与宽幅状态薄面

- 919 的顶栏灯距平坦玻璃 12 logical px，同尺寸侧栏约 276 px。法向 GGX 的扩散尺度近似 `2 × 灯距 × 粗糙度²`。顶栏平坦处现最多架高 64 logical px，限于普通灯面；宽倒角按实际坡度和梯形高度收短支架，所有接收点共用一个源平面。灯芯 48/80×5.5、功率 13.50 保持。1714×1382 黑底、反射强度 1、倒角 .004、粗糙度 .10 的剖面：距灯芯上缘 5 px 的线性蓝 R 由 .000827 升到 .160278，选中侧栏环对照 .086914。宽倒角 .054 / 粗糙 .05 三个位置的亮区均接到灯芯；顶栏单独 .35 的覆盖仍生效。独立旧版对照见 `/tmp/pion-before-ribbon-mount-lclS8ZFI/compare.SVHnD25S/profile.log`。
- 状态薄面的下缘固定，上缘沿轨道持续行波，宽窗波长约 185–232 logical px。渐变只填两线之间，活动阶段附近加宽，边缘收尖；六段有限灯沿实际绘制的上缘，标签下方按实测余量缩放。72 与 1440 px 测试覆盖两线间距、持续波动、裁剪、标签净空和短窗。窗口活动/减少动效与回执规则沿用。
- 两入口定向离线构建、状态/短窗、Naga、合成顺序及顶栏/状态灯 GPU 检查见 `/tmp/pion-before-ribbon-mount-lclS8ZFI/mount1-*.log`。首轮小视窗旧灯距的远端上限触发，现按该尺寸实际光源平面用独立 f64 有限面方向积分核对移动两侧及调色；补测倒角与接缝 `finish1.exit=0`。核验双方后窗口 919 正常关闭，启动器 0 并观察到 sidecar exit/stdout close。工作区 2 窗口 920（native 453182 / launcher 453151 / wrapper 453150）已提交 1714×1382 原壁纸共享帧，启动凭证 `/tmp/pion-ribbon-mount-preview-Xzv1DZoL/`。启动偏好只读（顶栏 .35、全局 .10）。持续帧率及实窗观感沿 #3。

## 923：独立灯光校准与按阶段收束的潮线

- 已认可的顶栏灯形、安装高度和反射路径保持；单独将源功率 13.50 改为 1.87，取侧栏选中环稳态的数值。两个光源各持原 ID 和参数。两组倒角、共 4441 个芯外样本按单位功率比较，前后线性反射差异 <0.1%。详见 `/tmp/pion-before-stage-front-byCgx8u6/tab-calibration-evidence.txt`。
- 状态条下缘是固定浅弧。活动处由缓升快落的单峰围出青色半透明薄面，六段有限灯沿峰顶从冷青过渡到珍珠色和少量暖色；已过区域留平静细痕，待处理区域只画静止底线。推进时沿原弹簧在实测阶段范围间连续插值，回放重置立即收回旧段。72/1440 px、三/四阶段的首中末、交接和重播路径检查覆盖未来区的静止几何和灯芯边界。实际光学反射仍按公共有限光源计算。
- 定向离线双入口构建、17 个状态检查与短窗、灯光物理读回通过，凭证 `/tmp/pion-before-stage-front-byCgx8u6/{front1.exit,host2.exit,tab-final-measured_topbar_lamp_profile.log}`。工作区 2 / 窗口 923（native 505873 / launcher 505841 / wrapper 505840）已提交 1714×1382 原壁纸共享帧；核实双方后窗口 920 正常关闭，launcher 0、sidecar exit/stdout close。原设置未写入；预览目录 `/tmp/pion-stage-front-preview-SAGkN5Fa/`。本轮观感及持续性能沿 #3。

## 924：轻圆梯形与原位竖向波节

- 顶栏 9000 的实心梯形保留原支撑直边、安装和独立功率 1.87；四角为名义 0.8 logical px 内切圆弧，短窄槽按实测尺寸收限。直视覆盖、镜面与粗糙反射沿同一有限轮廓；高对比选中标记使用 GPUI 圆弧。原名义尖角面积 352 px²，圆角后 346.136 px²。Vulkan 子像素剖面与独立 f64 孔径参考检查了急角削去的发光面积和直边内外样本。
- 状态点下移除横向弹簧和波峰的横移项。固定底线与动态曲线在相同的 X 节点上闭合为单层透光面，中心竖向交替成尖峰/尖谷，两侧低缓且反相。常规宽度的中心最大偏移 ±6 logical px，两肩在约 ±50 px 处、最大偏移 ∓3.6 px，远端渐收。换段在新点原位过渡，未到区保静止细线。三/四阶段、72/1440 px 与一个周期内的交点、灯端点 X、极值和净空有定向检查。
- 两入口构建、形状/状态回归、Naga 及 Vulkan 直视/反射测试见 `/tmp/pion-before-node-ripple-igqYk8vq/{node1.exit,host3.exit}`。工作区 2 窗口 924（native 562220 / launcher 562212 / wrapper 562211）已提交 1714×1382 原壁纸共享帧；核验双方后正常关闭 923，launcher 0、sidecar exit/stdout close。预览 `/tmp/pion-node-ripple-preview-zCEJZbQZ/`，现有偏好仅读。实际观感及持续性能沿 #3。

## 926：折展状态面板、金蓝双波与贴边页签灯

- 点状态条，单张玻璃自输入框上方向上展开或向下收回；可用时长为全程展开 280 ms、折叠 220 ms，中途点击从已显示高度反向。圆角、详情裁剪、透明度与箭头转角取同一帧样本；保留输入框位置和详情滚动。减少动效即时切换。普通状态与已完成的选择器回执都可折展，回执只在这次操作期间借用已有帧时钟。无桌面输入的 GPUI 实测覆盖 52/38 px 页头与 0/8/84 px 详情余量。
- 当前状态用金色波峰在实测状态点间滑动，停靠后上下起伏，中心和两翼采用独立连续扰动。蓝波跟随指针在阶段行内的横坐标，悬停待处理阶段也保原阶段语义。共一层透光薄面；两条曲线各用至多十段实测有限灯，端点功率连续渐隐。常规宽度灯芯 1.40→2.65 logical px。四阶段定向 Vulkan 样本中，达到 0.05 显示亮度增量的像素 208→429，外翼平均增量 0.00039→0.0143；旧中心白峰饱和，新中心保金色。相邻渐变灯芯在共边积分各自的有效孔径。
- 页签灯的 48/80×5.5 梯形下底齐顶栏实测下沿，圆角、独立 1.87 功率及单灯面支架保持。SDR 按最终正方形物理像素混合已截限端点；饱和蓝斜边对 128² 子像素参考的平均线性误差约 0.35→0.0011–0.0014。分别开关 3002/3003 反射确认，接缝外分离亮点属于侧栏，实测顶栏下倒角的反射仍与灯芯相接。
- 两入口离线构建、27 项状态检查、短窗/页签回归、Naga 及 Vulkan 定向读回通过，见 `/tmp/pion-before-hover-tide-sDlUxzTf/{host3.exit,glow1-standalone.exit,glow1-naga.exit,glow1-tab-aa.exit,glow1-lamps.exit,roll-review,status-photometry}`。工作区 2 窗口 926（native 741255 / launcher 741247 / wrapper 741246）已提交 1714×1382 原壁纸共享帧。核验双方后正常关闭 924，launcher 0、sidecar exit/stdout close；设置文件哈希保持。预览 `/tmp/pion-folded-tide-preview-lhGFlHTo/`；实际操作观感与持续帧率沿 #3。

## 937：固定折展文字、蓝金上波与倒角受光

- 页头按全开时的可用空间一次确定左右留白，保留随玻璃上沿的竖向折展；详情视口锚在输入框上方的固定下沿。原先半径增长会横推阶段列，详情顶对齐则会带动文字基线。现在仅详情裁剪和透明度随折展量变化；GPUI 实测闭、¼、½、开及反向同段的列坐标和详情原点。
- 32 个 Bot 的标记与连线仅用蓝、金；连线沿起点颜色。金色状态波与蓝色指针波均在静线之上，两端接回。峰值功率独立翻倍至 2.56 / 2.32。两条活动边与静线围成一张低功率 0.065 的透光发光面，重叠只计一次。有限子面与同一轮廓用于直视和 GGX；无额外光晕。
- 顶栏 9000 贴底位置、圆角和独立功率 1.87 保持，只调整同一有限灯面的支架。以当前 .004 边宽与 3003 反射粗糙度 .35、直视覆盖为零的真实下倒角测量：法向和归属确认的原始蓝色 R 峰值 0.1854→0.7358；最后三行内 0.0306→0.2448。宽边 .054 / 粗糙度 .05 的镜面分支更靠内，保其真实暗处。
- 性能：同一 1714×1382 原壁纸、双波和薄面，RTX 5090 两个测量顺序的运动帧 GPU 通道耗时和中位数，窄边 17.224→12.187 / 15.770→9.973 ms，宽边 84.224→65.794 / 74.458→64.165 ms。比较双方含相同的新视觉。每个 8×8 工作组保守筛选候选灯，按原序求积，超出容量回到全量遍历；运动时仍更新整帧。144 层读回完全一致。另外取消波形重复布局，脏帧直接 resolve 到本帧目标。计时与验证：`/tmp/pion-before-frame-pace-JhWZGXS1/{tile2.exit,tile-lamps/receipt/report.txt,final-cost/RESULT.md}`。两次实窗采样均在预热期间截止，持续桌面 FPS 仍沿 #3。
- 工作区 2 / 窗口 937，native 934480 / launcher 934472 / wrapper 934471，已提交 1714×1382 原壁纸共享帧；预览目录 `/tmp/pion-upper-film-preview-lg1MymMU/`。校验偏好哈希未变。计时窗 931 已自行退出，launcher 0、sidecar exit/stdout close；未再发关闭请求。原 926 已离开窗口列表，其 sidecar 已退出，最后检查 native 进程仍在，未对其发信号。

## 940：普通会话快捷键与列表

- 工作区 Ctrl+Tab 与底环共用 Bot / 普通会话切换；按住只切一次，保留顶栏 Tab、Shift+Tab 和 Ctrl+数字。组字、选择器、设置与 F12 各守原焦点。
- 会话树直接使用原侧栏玻璃，项目加粗、分支淡蓝、嵌套目录用导线，当前会话用金色短标。长名称省略，窄窗收紧缩进；行与标题一起飞入，裁在固定底环上方。
- 离线构建及键位、树状态、窄窗/常规窗实测滚动布局通过。工作区 2 / 窗口 940 已提交原壁纸共享帧，现场偏好保持；937、939 已正常退出。桌面按键与观感留给 #3。收据：`/tmp/pion-before-session-list-w7VujJAN/RECEIPT.md`。

## 943：旅行手账与绕环选中标记

- 保留项目分组，将示例显示名改为「旅行手账」，折叠状态和路径归属沿原树。会话标题、项目、其余行的字号分别为 24、34、26 logical px；行高和标记槽同时加倍。宽度与底环保持。
- 悬停整行点亮蓝环，选中会话用独立金色发光弧沿实测圆心顺时针运动，周期 3.6 s。渐变线灯在公共切口分区并裁到真实滚动区。减少动效/强制色彩保留静态弧。
- 工作区 2 / 窗口 943 已提交原壁纸共享帧，940 正常退出。离线构建和定向几何、布局、树状态检查通过；交互观感沿 #3。收据：`/tmp/pion-before-session-orbit-LfW9eqSb/RECEIPT.md`。
