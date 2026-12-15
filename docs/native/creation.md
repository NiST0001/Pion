# Oneiron 创作工作台

从顶栏「创作」开始。用自己的素材即可剪辑、预演、录入字幕并导出。想试一次完整流程，跟着[三镜六帧《雨停了》](creation-quickstart.md)制作 15 秒短片。

[选装与关闭](creation-build.md) · [生成服务与费用确认](creation-providers.md) · [OTIO 交换](creation-exchange.md) · [离线验收与待实测项](creation-verification.md)

## 工程与协作

- **第一次编辑**：点「新建工程」，指定名称和独立的父目录；或点「导入工程」，选择已有的 `project.oneironproj`。导入素材会复制原件到工程的 `assets/`。聊天项目和创作工程分别选择。
- **换工程**：左键「创作」回到跨工程首页，点击最近影片、图片或实体直达原对象。右键「创作」或进入工程后展开「实体／图像／视频」。点击工程名可在「最近打开」与「全部工程」间切换。「设置 → 创作 → 最近工程数量」默认 8，只影响工程选择器。
- **协作**：在「协作授权」选择已保存的普通会话或智能体。可同时授权多个工程，工具用工程名指定目标，重名时用 ID。普通编辑直接写入，工程栏显示修订、来源和撤销／重做。「保存工程」保存当前修订，编辑表单请先点对应的保存按钮。播放头、所选轨道和缩放随保存或时间线编辑记在本机。
- **生成**：在实体页创建类型、设定字段和变体。图像、分镜和配音可引用 `@小满·雨衣`。一条 AI 轨的一次生成对应一项任务。普通会话和智能体可建草案；请在窗口逐项或分批核对实际请求、外发原件、时长和已知报价。即梦视频与音频目前从画布导出再关联；音效可建本地草案并导入素材。详见[按类型划分的支持范围](creation-providers.md#按生成类型看支持范围)。

### 移动、复制还是打包？

| 目的 | 操作 | 结果 |
| --- | --- | --- |
| 继续原工程 | 移动**整个目录**，在「管理 → 重定位」选择新位置的入口 | 保留工程 ID、任务和原件；只移动入口文件会丢失相对路径指向的素材 |
| 派生另一个工程 | 「复制工程」，或「打包工程」生成 `.oneironpack` 后「解包工程」 | 新工程 ID。保留已完成版本、实际引用和镜头；未完成任务、旧报价、远端提交身份留在原工程。工程包省去可重建缓存 |
| 把部分内容交给另一个工程 | 「发送到其他工程」选择已登记目标 | 复制依赖、重建 ID。只发一条轨时连同原声、版本、裁掉的标记和关联素材一起复制；会话和智能体需要两端授权 |
| 交给其他剪辑软件 | [导出 OTIO](creation-exchange.md)，另附原件和调色表 | 嵌套和多机位按已保存选择展平，AI 轨按已选结果交接。要保留最终观感，另附成片 |

本机登记、开关、授权、撤销历史和剪辑位置存放在 `userData/creation/`，随工程交接的是工程内容与原件。原工程有待确认或结果未知的生成任务时，请保留原目录并核对原任务。

## 时间线与监看

先在「视频」创建短片，填写尺寸、帧率分子／分母和采样率。插入有声视频后，每路声流在下方有一条普通音轨。默认联动剪辑，解除关联后可独立调整。波形按所选声流、源入点和播放方向显示。

| 操作 | 用法 |
| --- | --- |
| 定位、预览 | 输入帧号、`HH:MM:SS.mmm` 或非丢帧 `HH:MM:SS:FF`。时间线聚焦时，左右键逐帧，Shift 加左右键约一秒，空格播放／暂停，`S` 切开，`−` / `+` 缩放，`0` 适配整片 |
| 精剪与成组操作 | 普通片段单选：`Q/W` 波纹、`E/R` 滚动、`Z/X` 滑移、`C/V` 滑动，每组为 −1 / +1 帧。Ctrl 点击多选，拖动、Ctrl+C/V 或 Delete 整组处理 |
| 调整画面 | 在监视器拖动平移，Shift 上下缩放，Ctrl 左右旋转，Ctrl+Shift 上下调不透明度。松开提交，Esc 取消。已做动画的参数改对应关键帧 |
| 变速与效果 | 「变速与倒放」支持分段倍率，负值倒放。源入点为所用区间的最低边界，属性栏显示播放头对应的源帧或音频时间。动画和效果支持保持、线性、平滑；入场转场显示实际范围和下层空白帧数 |
| 分镜与版本 | 「放入本镜头」添加定时图，切刀或「切镜并放图」划分镜头。左右裁边可拉回隐藏内容，Ctrl 拖边等比伸缩。可同帧对比版本，把已选版本拖到普通轨，配对原声跟随，原分镜和版本保留 |
| 多机位 | 「嵌套与多机位」加入短片和机位，设偏移；声音随画面、固定机位或静音。「实时切台」下点播放，再点机位即时切换并记切。声音沿用已保存的混音。暂停后可改切，点「保存全部切点」或「放弃记切」 |
| 调色与跟踪 | 可使用三段色轮、RGB 曲线、Hald CLUT PNG、蒙版、抠像和混合。「画面示波与运动跟踪 → 测当前帧示波」查看直方图、亮度波形和矢量图。「取当前帧框选」后跟踪平移，按需写入 X/Y 关键帧并手调。遮挡、缩放或快速运动可能引起漂移 |
| 声音与字幕 | 各轨可静音、独奏，片段可调音量、声像、低高频和降噪；总线可归一、增益和限幅。响度读数来自已编码播放文件。录音只在点「开始录音」时使用本机默认麦克风。字幕可烧入成片，或单独交换 SRT/VTT |

**播放与导出**：「播放」可从已保存剪辑直接合成，有声时跟随音频时钟，静音或无声音轨时按单调时钟推进。「预渲染」生成整片播放缓存，适合反复跳转；「精确预览」用原件合成当前帧。素材库点「检查离线与代理」，按需生成视频代理、开启「代理播放」或批量重连离线原件。失联期间有可用代理仍可播放。导出始终使用原件。

「导出成片」可选整条短片或入点至出点、尺寸、帧率、H.264 / H.265 / MPEG-4 / ProRes 和默认色彩或 SDR · BT.709。界面包含所标出的末帧，命令用 `[start, end)`。BT.709 转换适用于标签完整的受支持 SDR 平面 YUV 源；未知标签和透明视频保留原路径，HDR 色调映射另行支持。请使用新文件路径并核对[本机编解码器](creation-build.md#媒体与服务)。

## 组件边界

基础版保留模块设置、已安装状态和安装说明。创作选装版由同一份 GPUI 源码启用 `creation` 功能，Node 构建按同一选择保留创作服务的延迟加载入口。程序与组件随同一版本构建；选择基础版或选装版重新安装只替换程序。运行时开关独立于安装选择。

| 状态 | 顶栏与工具 | 资源 |
| --- | --- | --- |
| 未安装 | 设置里显示选装方式 | 只读开关，不打开工程 |
| 已安装、关闭 | 隐藏创作入口，停止接受创作操作 | 保留用户偏好、工程、授权和已提交任务记录，已接纳的本地操作按原归属收尾 |
| 已安装、开启（默认） | 左键进入跨工程首页，右键展开实体、图像、视频 | 首次进入或经授权调用时加载工程服务，媒体与生成服务按操作使用 |

- `native/gpui/src/creation/` 负责编辑界面和本地预览。复用顶栏、原生输入、玻璃、焦点、业务票据和工作台。主窗口只有一个聊天选择，创作工程与它独立。
- `src/host/native/business/creation.ts` 接入 `business.request` 的全局 `creation` 域，`target:null`。窗口和会话工具复用同一份工程服务。调用人沿原连接、会话或智能体身份取得；工程授权存本机配置，跟工程内容分开。
- `src/main/creation/` 负责工程入口、素材和索引、编辑历史、引用解析、生成任务与媒体处理。工程内使用稳定 ID 及相对路径，原件在工程目录内，媒体原件和连续帧留在本地，业务消息只传操作、元数据与预览定位。
- `src/shared/creation.ts` 定义工程内容与操作。时间线以工程帧定位；分镜和参考帧使用轨道内时刻。普通视频导入和生成视频共用音画配对。AI 轨的每次生成只提交一项，原分镜和历次结果分别保留。
- 服务适配器负责模型能力、请求转换、报价和结果取回。即梦外发询价与付费提交分步确认；Codex 明示无预报价。模型的切镜时间只作文字引导，实际遵循度待实测。凭据归原服务。

## 工程命令约定

窗口的 `creation` 请求使用全局目标。`settings`、`configure {enabled?,recentLimit?}` 返回 `{settings:{installed,enabled,recentLimit}}`。其余命令使用 `args.projectId` 指定工程；涉及内容修改时同时提交读取时的 `revision`。读取 `home` 或 `open {projectId}` 获取 `{entries:ProjectEntry[],recent,entry?,project?,grants?,canUndo?,canRedo?}`，`recent` 各项含 `{projectId,projectName,id,name,kind,updatedAt,thumbnail?}`，类型 `image|video|entity`，展示预览路径为本机绝对路径。`project` 的字段见 `src/shared/creation.ts`，展示用 `asset.thumbnail` 同为本机预览路径。写入后更新所属工程快照。错误用 `error`，结果提示用 `notice`。

- `create {directory,name}` 在指定父目录创建工程子目录，`import {file}` 登记入口，`open` 进入工程，`rename {name}`、`copy {directory,name}`、`forgetRecent`、`relocate {file}`；`pack {file}`、`unpack {file,directory}`；`save`、`undo`、`redo`。`lastEdit` 记录原编辑来源、动作和修订；无编辑记录的窗口快照以 `null` 清除上一工程的显示。
- `assets.import {paths}`；`assets.update {ids,name?,folder?,tags?}`；`assets.relink {id,path}`；`transfer {targetId,assetIds?,entityIds?,sequenceIds?,jobIds?}` 或 `transfer {targetId,sequenceId,trackId}`。授权通过 `people` 获取 `{people:CreationActor[]}`，`grants.set {grants:CreationActor[]}` 由窗口管理。
- `types.save {type}`、`entities.save {entity}`、`entities.remove {id}`。创建时可省 ID 和更新时间。实体输入支持 `@名称·变体`。`generate.prepare {inputs:GenerationInput[]}` 生成本地草案；`generate.confirm {ids}`、`generate.cancel {ids}` 只来自用户操作，`generate.status {ids}` 查询原任务。
- `sequences.save {sequence}` 以帧为单位整体提交一次编辑；`sequenceId` 标明短片。`timeline.edit {sequenceId,edits}` 批量提交结构化编辑。`render {sequenceId,file}` 输出本地成片。生成任务用 `sequenceId`、`trackId` 跟踪所属 AI 轨道。

- `playback.live {sequenceId,useProxies,compositionId?}` 仅向窗口返回本机合成配方，`playback` 生成播放缓存。`frames.analyze {sequenceId,frame,scopes?,region?,end?}` 读合成帧直方图，可选亮度波形、矢量图和跟踪位移；`mix.analyze` 读响度。报告带工程、修订和短片身份。`proxies.list/build/clear` 管理缓存，`proxies.relink` 作为一次工程编辑。
- `oneiron_creation` 只接受[工具操作清单](../../src/shared/capabilities.ts)。`batch` 在同一修订上合并实体、素材元数据及时间线编辑。工程授权、录音、播放配方、上传确认、付费和手动关联由窗口管理。详见[工具声明](../../src/main/agent/creation-tool.ts)与[功能约束](../feature-contracts.md#gpui-创作工作台)。
