# 原生开发 wrapper 与业务库

> GPUI 与 probe 统一采用用户确认性能达标的唯一 Screen 配方。原 SDF／L4 法线乘有界虚拟厚度作单次 UV／RGB 偏移，透射按模糊质量使用 4／8／16 次正权 mip Frost 采样，零模糊精确旁路；反射保持背景屏幕近似和有限 UI 灯形状屏幕光瓣，以及实际灯面 Z、接收朝向与 clip 距离。`RenderOptions` 仅保 `render_scale`、`glass_reflections`、`ui_lights`。旧物理参考、Full／Coarse、Post 与灯缓存退出，原直视灯、guide、去重、输入／IME、帧预算和 owner 保持。用户拒绝的 mirror／compactbell 修整保持撤回；用户性能确认与历史 CPU／GPU／窗口收据分别记账。见[唯一 Screen 记录](../../docs/native/history/gpui-screen-space-glass.md)。

[`src/main.rs`](src/main.rs) 是 `pion-native-dev` 统一开发 wrapper，由 [`scripts/dev-native.mjs`](../../scripts/dev-native.mjs) 启动。当前 Linux Wayland 窗口调用 `glass_window::run_with_preferences`，GPUI 承载 `gpui-base::Textarea` 和按钮；背景与输入框底板复用 `raytrace::Renderer`，F12 直达设置的外观页。开发启动器默认打开业务工作区，`--diagnostics` 仅作本地预览。诊断与业务 sidecar 各自等待实际关闭。渲染细节见 [`../raytrace/README.md`](../raytrace/README.md)。

[`src/lib.rs`](src/lib.rs) 保留协议、所有权、业务纯数据模型与原生适配，包含会话和历史投影、主题、认证状态、终端状态、显示与停靠布局、剪贴板等模块；这些库的保留与当前窗口的业务绘制分开。`Cargo.toml` 同时依赖 [`raytrace`](../raytrace/Cargo.toml) 和纯计算库 [`ui`](../ui/README.md)，后者也由 raytrace 使用。

## 当前源码组织

- [`opening/`](src/opening/)：`mark` 生成徽标，`motion` 求各方块姿态，`paint` 批量绘制，`editor` 提供外观页预览与编辑。启动和预览共用三段播放器，速度与画面参数共用 [`controls/slider.rs`](src/controls/slider.rs)。
- `settings/`：认证、模型、能力、用量、通知和插件；`panel_style/picker.rs` 共用固定玻璃底板与独立倾斜选项的 Select／Popup 接线，`panel_style.rs` 共用审查与下拉的反馈。`usage/` 复用 gpui-base 绘制 Token 构成、每日走势和项目／模型排行；`run_metrics.rs` 共用构成图。
- `workbench/`：Git、会话、任务、验证；`system/`、`terminal/`、`layout/` 分持系统回执、终端状态和显示／Dock。旧阶段模块名仅在入口接线中兼容保留，物理文件按职责命名。
- [`glass_window/`](src/glass_window/)：`navigation`、`dividers`、`desktop_keys` 处理导航、分栏和桌面快捷键，`appearance` 恢复外观，`sidebar_host` 接侧栏，`composer_media` 分发附件结果；`subscriptions` 连接工作区事件，`owner_pump` 唤醒窗口。`graphics_frame`、`frame_clock`、`replay_layout`、`root_render` 负责帧接线、时钟、同帧布局与根绘制。
- [`topbar/`](src/topbar/)：`model` 维护页签模型，`oneiron` 解析当前导航，`render` 绘制顶栏。
- `backend_workspace/`：`chat_projection`、`sidebar_projection`、`queue_interaction`、`composer_media`、`owner_pump` 分持正文、侧栏、队列、媒体与原回执分派；`draft_sync`、`model_handoff`、`auth_surface`、`slash_dispatch` 处理草稿、模型、认证和命令交接。根模块持有同一 Workspace。
- `agent_client/guardian` 管理子进程与管道收尾。`backend_drafts/` 分开处理发送、迁移、撤销恢复和删除；`backend_models/catalog` 解析目录，`display` 生成可见选项。
- [`backend_chat/`](src/backend_chat/)：`selection` 交接选择，`owner_events` 分发事件，`history_load` 加载历史，`live` 处理实时回复、队列和发送，`history_live/` 内由 `evidence` 解析来源，`handoff` 交接快照，`stream` 更新增量，`publication` 合并可见分支。`session_rows` 按工作树更新 `project_catalog` 索引。
- `sidebar/bots.rs` 持有智能体搜索与滚动位置，`workbench/bots/sidebar.rs` 从同一 BotPanel 目录按可见行生成卡片。`workbench/bots/profile.rs` 的创建位置与创作路径共用 `system/file_picker.rs` 的 `WindowPicker` 和 `choose`，只回填原表单。`workbench/bots/models.rs` 合并可见的 SDK 与 LM Studio 候选，复用 `PanelPicker` 的搜索、键盘选择和玻璃弹层。`workbench/bots/embeddings.rs` 沿同一可见目录选择嵌入来源，保留 LM Studio 本机端口、提供商模型 ID 和可选输出维度。`backend_workspace/catalog_navigation.rs` 复用选择回执，在「智能体」页显示永久会话并保留普通项目的返回目标。见[智能体](../../docs/bots.md)。
- `sidebar/tree/projection.rs` 复用已保存行展示会话、搜索和首页近期，按窗口内全部运行路径排序和筛选。`backend_favorites.rs` 按当前配置读取跨项目收藏，`sidebar/favorites.rs` 沿索引定位会话，增删直接写入目标工作树的收藏设置。`glass_window/session_dialog.rs` 复用项目玻璃浮层，`workbench/sessions/action.rs` 处理会话操作和 `/fork` 消息选择，`workbench/sessions/` 内 `snapshot` 合并整理快照，`slash_clone` 处理 `/clone`，`archive` 保留独立归档页。普通文件夹沿所点工作树的侧栏队列保存。
- [`composer_view/`](src/composer_view/)：`main_view` 组合视图，`editor` 管理编辑器切换与输入法，`drafts` 交接草稿，`backend` 接入会话，`status` 处理状态操作，`layout` 负责编辑器定位与切页。`backend_interactions/` 内 `workspace_buttons` 共用按钮接线，`activation` 处理激活，`button_frame` 更新悬停反馈，`picker` 处理模型选择，`queue_drawer` 保留队列操作槽。
- [`creation/`](src/creation/)：选装工作台按首页、资产、实体、图像和视频归组。`video/timeline/lanes` 绘制轨道和片段，`drag` 处理拖动与落点。`picker` 将路径交给发起操作的编辑器，与聊天附件和项目选择共用 [Rust 文件选择器](src/system/file_picker.rs)。[文件核心](../files/README.md)独立持有扫描、补全、筛选、选择、收藏、文件操作和预览数据。[file_picker/](src/system/file_picker/) 负责窗口交互：`browser` 与 `views` 管导航和显示，`query`、`gestures` 处理筛选、框选与拖放，`management`、`locations` 接菜单、任务和位置，`pictures`、`quick` 接缩略图与空格预览。侧栏和收藏编辑复用 UI Store 的 `file_sidebar`。
- `workbench/tasks.rs` 管理任务请求和选择，`tasks/state.rs` 解析并合并任务、运行及子会话快照，`tasks/view.rs` 绘制历史和详情，`tasks/dock.rs` 绘制当前任务页。大型内嵌测试按模块放在同名目录的 `tests.rs`。
- `backend_interactions.rs` 持有输入和请求状态，`backend_interactions/surface.rs` 组合外部面板、命令与队列抽屉，`workspace_buttons.rs` 处理按钮绘制、裁剪和按压。
- `child_sessions.rs` 按窗口接收子代理变化通知，复用 `workbench/tasks/state.rs` 的只读记录解析和原保留期限。侧栏按真实父会话折展，`chat_view/child.rs` 使用独立聊天时间线。Esc 或点原会话恢复停驻的编辑器与阅读位置。
- [`chat_view/`](src/chat_view/)：`publication` 发布会话行和阅读位置，`transcript` 布局正文与导航，`activity` 和 `status_surface` 负责状态抽屉与共享折展按钮。`scroll_input` 和 `viewport` 处理滚动与阅读手势，`snapshot` 持有正文快照，`reading` 维护阅读状态，`sample` 提供诊断样本。`measurements/` 内 `layout` 按实测行高排版，`reading` 维护锚点，`preload` 管理上下约三屏的预热区；仅在滚动时回收远端行实体，保留渐显进度。`history_rows.rs` 复用行与实测玻璃；`controls/scroll.rs` 共用普通纵向滚动容器接线。

此前结构和定向验证见[收敛记录](../../docs/native/history/gpui-structure-reuse-cleanup.md)。下文历史诊断布局与旧收据保持原快照范围，现行玻璃契约统一以[渲染说明](../raytrace/README.md)的 Screen 路径为准。

`src/composer_view.rs` 保持内存草稿，文本发送仅在显式交互模式开放；预览的附件按钮通过 `src/system/file_picker.rs` 在当前窗口选择本机路径。关窗取消选择和文件任务，等待已派发的读写与解码实际收尾。`src/controls/icons.rs` 统一纯白几何十字/发送箭头；稳定按钮槽的 `ButtonGeometry` 一次实测共用中心/姿态，图标与玻璃同源且命中框固定，实际 framebuffer/scale 保分数 DPI 对齐。`src/controls/` 复用纯 `ui::animation` 保附件 hover 轻放大/90° 旋转与几何居中十字，移除按压/快击压扁；附件 HDR core 仅真实 picker 选择期启用，常态/hover/归位期功率0而白十字继续显示；选择期转180°并保持、选择或取消立即关光并归0，unknown 冻结原 owner与光源状态；减少动效/forced-colors 静态；`src/glass_window.rs` 按实际布局映射玻璃，借用 GPUI 的设备、队列和 target，不另建可见窗口。`../gpui-wgpu/` 保留固定上游与 Apache-2.0 来源，补同帧回调与 atlas 黑描边；设备与原窗口关闭屏障独立于业务 owner。细节及历史验证见[输入框接线](../../docs/native/gpui-glass-composer.md)。

业务入口由 `src/backend_workspace.rs` 接既有私有 sidecar。普通开发启动复用 Oneiron profile 与 SDK 根并启用交互；内部二进制手动覆盖须提供[四项显式绝对业务路径](../../docs/development.md#当前玻璃工作区显式业务入口)，额外 `--interactive` 开放文本发送、流式回复、停止及所属会话权限/提问卡片。普通交互入口向 GPUI 与业务 sidecar 继承完整宿主环境，再覆盖所属 profile/SDK/内部路径；诊断入口保最小白名单，显式只读入口保原隔离边界。Linux 用户明确激活的外链与 OAuth 默认沿系统 `xdg-open`，无需额外开关，可用 `PION_NATIVE_EXTERNAL_OPENER` 显式覆盖，保原 operation/owner 与实际 helper 收尾。

顶栏「统计」与输入框的上下文进度条共用 `src/run_metrics.rs`。本轮与累计用时采用 RunStore 已派发运行的时间区间，累计合并重叠，统计页可见时沿原宿主时钟按秒刷新。输入历史沿 `src/composer_view/input_history.rs` 读取当前用户消息；Markdown 复用 GPUI Base，常用公式由[公式模块](src/chat_view/native_markdown_blocks/math.rs)原生排版。详见[会话统计与输入](../../docs/feature-contracts.md#会话统计与输入)。

当前[日常行为对齐](../../docs/native/history/gpui-daily-behavior-parity.md)仅交付源码，启动由用户执行，本轮未新增构建、测试或实机收据；已有历史收据保持冻结。图片 helper 复用锁定 `image` codec，预览支持 PNG/JPEG/GIF/WebP/BMP/TIFF/ICO 七类栅格及本机 SVG；原文件附件保留格式，AVIF/HEIC 预览由 `src/heif_preview.rs` 在图片 worker 按需加载系统 `libheif.so.1` 和对应解码器。Enter 复用原 Bridge 的发送／运行中 steer 与队列语义，队列单击操作；草稿保存与发送解耦，草稿、阅读位置和模型选择按所属会话隔离，文字引用与符号链接沿原读取路径。普通列表／目录读取保持冷态，明确新建或打开会话模型选择器沿原流程准备 runtime；普通交互历史复用原 Bridge 与 SDK `SessionManager.open`，旧格式迁移沿原 SDK，显式只读／诊断保留只读适配。业务工作区一次关窗即退休 owner，无额外草稿读取、保存、清理、IME 门、回执等待或再次点击要求；已接纳的文件事务与 Node 子进程操作在正常窗口关闭后沿原 owner shutdown 收尾。文件选择器随窗口关闭取消，目录读取和 GPU 由原窗口异步收尾。

API key 提交、登录与登出复用原 `ProviderAuthService`。交互工作区的[终端](../../docs/feature-contracts.md#原生窗口与终端)按实测网格自动打开或复用当前工作树的 Shell，顶栏切入直接聚焦。`TerminalService` 惰性加载 `node-pty`，私有 root 可选，无自动安装。Linux 通知默认从 PATH 调用 `notify-send`，可选显式 helper；状态读取仅读本地状态，无系统探测。[接线记录](../../docs/native/gpui-glass-composer.md)中的 GPU、窗口和交互证据保持原快照冻结。

`src/controls/scroll.rs` 经 `pion_native_dev::scroll` 提供 `SmoothScrollHandle` 与精确输入分类；数值模型归纯 `ui::scroll`，原 ScrollHandle 继续持布局/scrollbar/reveal，内容子节点消费避免父 Div 双滚。侧栏、历史、溢出的 Textarea、任务和统计共用该模型与既有宿主帧回调。`settings/panel_style.rs` 的 `scroll_viewport` 统一面板滚动，统计中的项目与模型排行独立接收滚轮。离散轮滚平滑，precise pixel/touch、减少动效及 forced-colors 即时；Textarea 保 caret/IME，marked text、失焦、交互阻塞或 picker 占用时停用编辑器平滑。资源准入见[渲染说明](../raytrace/README.md)。

历史快照：`src/sidebar/` 的早期本地诊断演示侧栏使用 32 个本地样本 Bot，各有一个 HDR 标记，基色蓝金交替，选中细环名义外径 48、线宽 1.75 logical px；首对中心距名义 192、其余 96 logical px。Bot 轨道在固定底栏上方独立滚动、裁剪和命中。标记和出线在实测下缘的最多 150 logical px 区段逐渐熄灭，依据当前滚动位置；完全熄灭的按键退出命中和焦点，末尾留滚动余量。连线沿用起点基色和原灯 ID，ID 250 自身的尾段渐隐保留。强制色彩沿用高对比静态标记。底环固定在侧栏底部，以单行输入框的初始附件中心为基准，多行输入和附件动效均不移底环；Bot 模式发金光、普通模式发蓝光，两色沿用状态金波与顶栏蓝灯的线性基色。换模式时底环用 360ms 平滑变色，反向从显示色接续，设置保持聊天目标色；减少动效即时切换。左键底环或按 Ctrl+Tab 在 Bot 与普通会话间切换；长按快捷键仅触发一次，顶栏 Tab 和 Ctrl+数字保留。右键底环打开软件设置。设置选项沿原侧栏飞入，输入框下移；底环或 Esc 返回并保留草稿。设置页只显示分区标题。普通会话树沿用侧栏玻璃：标题 20px，项目「旅行手账」用 28px 粗体，分支、文件夹与会话用 21px。窄窗收紧缩进，长名称省略。悬停蓝环约 160ms 渐亮，离开约 220ms 渐暗；选中会话显示直径 36 logical px 的实体圆玻璃，金线贴近圆周倒角，仅两段局部细波游动，径向振幅加倍。两种效果独立，按实测标记与滚动区裁剪。项目、分支、文件夹双向折展，展开 135ms、收起 85ms，只裁剪完整字号的子行，移动中可反向；减少动效和强制色彩保留即时折展与静态标记。展开/选择仅内存，稳定 cwd/path 身份，无会话扫描、SDK、RPC 或业务派发。原 Composer Entity/草稿/IME 保持，外观页沿设置侧栏导航；共享纯动效与宿主帧回调，无新增 timer/thread。界面省去演示角标/后缀与方向调试按钮，真实Bot/会话来源接线继续另行准入。侧栏两模式宽约117.33/416 logical px、窄窗沿可用空间收拢，实测玻璃为3002，上下左贴窗、零外inset和零圆角，常态描边退出，宽度变化与绘制共帧；`src/topbar.rs` 常驻“对话/记忆/状态”本地页签，身份稳定。Ctrl+1…9 按当前槽位选择，空槽忽略，Tab 按顺序循环；主键按满 0.4 秒可拖动；按下后标题亮度随 0–0.4 秒进度上升，白色亮芯与顶栏蓝亮边在满 0.4 秒时达到峰值并保持；松手从当前显示亮度在 200ms 内渐暗；开始拖动或失去布局归属时立即收光。仅在实测标题范围复用字形 atlas，分区边界保持原样；无倒计时、进度条或额外提示文字；减少动效或 forced-colors 改用静态粗体。落入顶栏有效槽位才提交排序。页签文字 22 logical px，选中时沿用常规文字颜色，无文字下划线；梯形灯标记选中项，键盘焦点用半粗字重。ID 9000 是填充圆角梯形光源（四角名义半径 0.8 logical px，上底/下底×高 48/80×5.5 logical px，下底齐实测顶栏下沿，短栏自适应），沿实测槽滑动并收窄；独立基准源功率为 1.87。单灯面按实测座面与倒角唇口调整 Z 向间距，照亮外露下倒角，源功率保持；直视沿同一轮廓作正方形物理像素 SDR 边缘积分。右上两项已移除。真实玻璃为3003，高 91 logical px，贴顶且横跨内容区；常态描边和悬浮外边距退出。两者与输入框/附件复用材质模型与确定性光学，各玻璃可单独覆盖材质字段。「对话」分区不可见时，输入框、附件和状态页头完全退出且无占位；再显示时沿用原 Composer Entity 和草稿。零 XY 圆角独立于光学 bevel；CPU 按 min(halfX, halfY, halfZ) 限制边宽，shader SDF、解析求交与法线同源，两板名义厚 0.15、前面 Z=0.295。实测贴合时侧栏深度固定，顶栏左面在实测接缝平切、前面下座至侧栏倒角唇口后，保持单层归属；脱离时保独立几何。接缝反光、左下断面、顶栏倒角过渡及动态亮峰观感待验，见[光追说明](../raytrace/README.md)。

「技能与工具」及「归档」入口使用 `gpui-base::Dialog` 打开主窗内二级对话框，保持侧栏高度不变；归档支持独立搜索、打开、恢复。对话编辑器首行输入 `/` 显示共享目录的前缀候选，在当前 Chat 分区内按实测输入框位置布局。上下键浏览，Enter/Tab 或点击补全命令词，Esc 隐藏。诊断预览仅补全，保留草稿及原生 IME。

交互会话输入 `/thinking` 可查看本模型支持的等级，Tab 或点击补全，`/thinking high` 等完整命令按 Enter 直接切换。无参数执行打开思考滑杆；用方向键逐档切换，Home／End 跳到两端。粒子独立移动，实际调档成功后在对应刻度播放像素爆发和冲击波。

「设置 → 提供商 → 登录管理」按提供商列出登录方式和登出操作。「使用总览」每次打开或手动刷新时采集，最近核对和账本更新分别显示。后台采集和历史覆盖说明见[用量账本](../../docs/feature-contracts.md#使用总览与长期本地账本)。

拖入工作区可预览四边切分或不同分区间的中心交换。分隔玻璃占用竖向 16 / 横向 14 logical px 的实际布局空间；拖动非按钮区域或聚焦后按对应方向键调整相邻分区尺寸。分隔玻璃、选中会话圆玻璃与聊天气泡等共用现有裁剪临时光学表面列表，每帧合计至多 64 个描述符，沿用已支持的通道，无纯色填充或新增 pass；forced-colors 使用静态高对比分隔条。左右等高、上下等宽的相邻分区支持双向合并，连续分栏也按所点分隔条合并。竖条上方为 ‹、下方为 ›，横条左右分别指向上、下分区；T 形交界只在中点显示指向完整一侧的箭头。箭头加约 1 logical px 的黑色外描边，中心留出实际灯芯；强制色彩保高对比白箭头。指针移入后红光 160ms 渐亮，移出后 220ms 渐暗，反向从当前显示亮度接续；激活只关闭本区，原页签仍可在剩余分区选择，草稿保留。窗口过窄时暂显当前页签的单区，保留分区尺寸与偏好，空间恢复后还原分区。

`src/chat_view.rs` 绘本地聊天样本：用户在右、AI 在左，正文 19 logical px，各有头像框。状态页头、详情抽屉与编辑行共用对话页单块 Composer 玻璃 3000，状态区无额外底色。102 logical px 单行编辑区加 52/38 px 状态页头时，收起外沿分别为 77/70 px 半圆端帽；抽屉展开或编辑多行沿用初始半径，按实测尺寸收限。宽裕时外壳最大宽随初始总高同比例变化，窄窗保常规 24 px 边距。折展沿宿主帧时钟，页头随玻璃自然升降，阶段标签横向布局保持；完整详情视口下沿锚在编辑行上方，详情动效仅改裁剪与透明度。展开与滚动按路由留在内存。`chat_wave.rs` 的金波沿实测阶段滑动，独立蓝波追随局部指针。相对固定导线的振幅加倍，紧凑栏按标签净空收限；基准功率仍为 2.56/2.32，静止导线仅描绘和实测灯芯分离的像素区间。状态抽屉复用 135/85ms 折展。两波与导线间合为一张预裁剪的有限微发光薄膜，与有限渐变胶囊灯一起沿 Screen 屏幕光瓣参与反射及原直视合成，无额外光晕。

详情与本地回放保键盘操作、语义标签和下划线焦点，IME 组合守原输入所有权。减少动效改即时折展及静态步进；forced-colors 保高对比提示并撤灯，隐藏、失焦或 F12 门控状态动效。真实 picker 按发起会话静态投影并接管回放，撤除波灯；等待或未知时禁重播，原请求 owner 保持。灯或玻璃输入变化时，光学全帧 dispatch 一次并直接 resolve 到当帧目标；光学命中时跳过 dispatch。静态壁纸仅在输入已接纳且未变、复制与预算门满足时建立或复用精确底图。

`PION_FRAME_PROFILE=1` 启用 Wayland GPUI 宿主的有界 CPU 采样（固定目标尺寸、预热、样本上限和期限），计时止于 `present` 返回；显示延迟需另取合成器反馈。

背景图片沿 `background_image.rs` 解码，视频沿 `background_video.rs` 复用显式系统 FFmpeg/ffprobe，`video_clock.rs` 按真实 PTS 调度。图片与视频互斥、probe 跳过；视频限明确 SDR BT.709/sRGB、无旋转的本地 flat 容器，静音且只播一次。媒体先经 sRGB 解码，完整留在有限后方平面供原图居中 cover 与折射使用；壁纸亮部留在背景，F12/输入框保持原组件；输入框布局度量 1.5 倍；GPUI 全帧可描边字形保原填充并加约 1 logical px 黑描边；GPUI 的 forced-colors、彩色字形、图片/SVG、光标与非字形装饰沿原路径；视频 source/sequence 与实际 helper/stdio/join 关闭屏障归所属窗口。

## 外观设置

[`dot_background`](src/dot_background.rs) 沿原外观页和偏好文件切换黎明海面、[四款像素城市](../raytrace/src/landscape/) 与本机 SVG。点击预览直接切换并保存。内置背景共用宿主时钟和玻璃同帧背景，黎明沿用已存种子。SVG 填写绝对路径后按回车或点击卡片，用所选文件的首帧预览。启动动画、背景、页面字体、输入框和画面参数可分别折叠，共用一个滚动区，默认展开背景。折叠保留编辑内容，F12 展开并定位到画面参数。

F12 和设置搜索共用 `visible_targets()`，列出全局、基础玻璃 3000–3003、顶栏灯 9000 与消息光条 9200／9201。`chat_view/glass_frame.rs` 按已准入的气泡挂载光条。AI 左橙、用户右淡蓝，在「渲染」中分角色调色和亮度，亮度 0 关闭。旧侧栏灯位仍沿原 ID 读写偏好；聊天的可见描述符独立于选择器。玻璃的 RGB、不透明度、边宽、反射强度、反射粗糙度、模糊、启用和透射亮度可逐字段覆盖；附件另有本体亮度。已登记普通光源可覆盖亮度和 RGB 倍率，退休 ID 300–303、9001 按未知字段保留。未覆盖字段跟随全局；局部 Delete 清除当前字段覆盖，局部 Defaults 清除该对象覆盖，全局 Defaults 重置全局并保留局部覆盖。曝光、AA 和 Ramp 等保留全局控制；变更实时预览，取消还原。

统一启动器默认使用工作树 `native/gpui/ui-preferences.local.json`（Git 忽略）；配置 `uiPreferences` 或 `--ui-preferences ABS` 可显式覆盖，probe 跳过设置。直接运行 bin 未指定路径时只保内存，无 HOME 回退。version 1 JSON 保存全局、稀疏实例覆盖及六条 Scene Ramp 的稳定 ID、next_id 和插值；退休键 `source_diffuse_range`、`source_diffuse_ramp`、`diffuse_range_ramp` 按未知原始数据保留，确认保存时亦保留且不应用；首次坏读保源并禁写，界面仍可编辑内存。确认变更或拖动松开时保存，取消回滚且不保存预览；同目录独占临时文件、sync、rename，参与式锁与外部修改检查守发布，关闭未知沿原 owner 保留。启动只读；兼容的页签顺序和分区布局仅在明确提交并成功写入后跨启动恢复；明确关闭分区时保存布局，临时单区显示不写入偏好。写入失败保本窗内存状态。过时的已知传输键读取时忽略，仅在确认保存时清除，未知键和值原样保留。 `reflection_strength`、`reflection_roughness` 键及用户值继续使用。

旧 `frost_sampling` JSON 原样兼容留存，无运行作用和 F12 控件，保显式 0、未知数据、稀疏偏好及坏读保源。动态灯／玻璃反射仍沿原环境启动值、已存显式 0／1 优先、全局／局部 Defaults 和确认保存链；各入口统一 Screen。本轮清理的集中验证结果待补，源空间扩散、旧镜面、混合和过渡收据各守原快照。

## 历史探针

[`src/bin/`](src/bin/) 的三个 P3 探针使用显式路径，属于各自限定范围的 headless 工具；运行需另行授权：

- [`p3-readonly-probe.rs`](src/bin/p3-readonly-probe.rs)：私有管道只读状态及可选会话发现，无 GUI 或 SDK 执行。
- [`p3-history-probe.rs`](src/bin/p3-history-probe.rs)：合成历史 fixture，经真实 G1 管道及只读历史读取器检查 `HistoryBrowser`；无 GUI、SDK 客户端、认证、模型或工具。
- [`p3-conversation-probe.rs`](src/bin/p3-conversation-probe.rs)：隔离交互 owner 与合成会话场景，使用单独准备的本地无认证 faux SDK runtime；无 GUI 或远端 provider。

探针范围和已有历史收据各自独立，详见 [原生文档索引](../../docs/native/README.md) 与 [背景记录](../../docs/gpui-ui-background-reset.md)。原生目录及 Cargo 边界见 [上级导航](../README.md)。
