# GPUI 日常行为门槛清理（源码）

## 对照范围

以 `main@fd97ac5c` 的日常行为为基线，清除迁移新增的操作门槛；保留现有玻璃界面、项目与真实会话、项目信任、工具权限和实际进程／文件收尾。现有用户配置、历史和旧恢复文件保持原样。

## 当前源码收敛

以下十三项均为 **SOURCE ONLY**，回归已编写、未执行；实现状态与运行验收分别记录。

1. **队列接管**：队列 DTO 保留未知图片尺寸的 `0×0` 与旧来源缺省尺寸；编辑接管一次点击完成，绑定真实队列项和原选择。
2. **草稿保存进度**：stage／ACK 后的 bind 与恢复读取在事务保护期间继续推进，保留编辑与选择屏障，解除自身等待环。自动保存为尽力执行，普通 Send 无须等待 journal 保存成功。
3. **草稿失读隔离**：坏读保留对应源文件及来源错误，隔离所属草稿／blob；健康来源继续处理。未知实际事务仍由原 owner 持有。
4. **追加后的阅读位置**：正常 append 引起历史版本变化时续接所属阅读 scope，停止旧恢复，以实测位置重建保存基线，后续滚动继续保存；保留坏读与失败写门。历史 `sourceInvalidated` 继续按所属 SDK 锚点刷新持位。
5. **真实发送与队列回执**：Enter／steer／queue 调用复用实际 `AgentBridge`，以真实调用与 acceptance callback 记录接纳；实际 pending 期间阻止重复调用，unknown 保原事实及草稿，清稿仅随所属接纳回执。
6. **接纳后的编辑与关闭**：accepted 只退休实际发送版本的媒体及仍匹配的旧文字，发送期间新文字、媒体和 IME 归属保留。移除工作区关闭否决、`close_pending_action`、IME 关闭门、关闭 flush 和 `close_notice`；一次关闭请求即由返回 unit 的 `begin_close` 退休业务 owner。无额外草稿读取、保存、清理、回执等待或再次点击要求；已接纳事务与 Node 操作由原 owner shutdown 收尾。
7. **模型选择**：当前模型退出可用目录时保留其信息，仍可选择其它有效模型；可选目录、提供商及子代理设置读取失败仅影响所属状态。直接点击模型与思考等级，候选随回执累计，内部页目标 32 行并按真实 G1 投影预算缩页；冷态目录读取保持冷态，明确打开主模型选择器沿原流程准备 runtime。
8. **斜杠应用**：精确斜杠动作按实际执行回执 apply-once，核对原后台与选择；pending、迟到或重复回执沿所属操作收口。
9. **认证输入**：API-key 认证复用通用遮罩输入与所属认证提交路径；凭证留在专用通道，显示与提交结果分开。
10. **普通文本引用**：普通文件及父目录符号链接沿原引用流程读取；解码对齐 `File.text()`，正文可含 NUL，派生正文按 UTF-8 字节计预算。已存快照的 BOM 原样保留，避免恢复时再次解码改变内容；路径与身份校验及私有快照归属保持。
11. **终端默认入口**：普通开发入口默认复用原 `TerminalService` 的惰性 `import('node-pty')`；显式 `nodePtyRoot` 覆盖才使用私有 ABI loader。打开终端时才加载，实际 Node ABI 与 PTY 可用性另行验收。
12. **Linux 通知**：普通交互入口默认复用 PATH 中的 `notify-send` 命令，显式 helper 配置可覆盖；保原通知设置、所属事件及真实 child／stdio 收尾。命令可用性与实际桌面投递待验。
13. **选择器与关窗**：窗口一次关闭即退休选择器 UI 准入；原请求留在 App owner，以同一实际 Future 完成屏障收尾。普通窗口关闭与 App 最终等待分别处理，未知保原请求，无自动重试；Portal 在关窗后的实际行为另行验收，GPU 收尾独立保留。

## 继续沿用的源码行为

- **正文**：移除独立 12k／48k 门，长文沿原连接透明分段；发送、草稿、队列编辑及接管正文共用私有传输。详见[文字边界](gpui-message-text-boundaries.md)。
- **历史**：普通交互复用原 `AgentBridge.resolveListedSession` / `openCurrentSessionManager`、SDK `SessionManager.open` 及既有缓存；旧格式与迁移沿原 SDK，包含 v1。原始 SDK 数据留在 Node，`NativeHistoryReader` 负责 GPUI 历史、索引及私有预览投影；普通路由绕过迁移新增的 procfs、nofollow、bucket/header、整树解析校验及并发拒绝。显式只读／诊断保留 v2/v3 只读适配，SDK open 写盘路径保持关闭。Rust 验证器已补索引 `cursor` / `limit` 与刷新锚点字段；用户实际文件原始触发点仍未取证。
- **完整历史新方案（用户已批准）**：旧 main 默认最近 160 条；现固定一次原 Bridge／SDK 源快照，经原 `session.history.page` 自动按 G1 单帧分块。请求 `transfer` 为 `{snapshotId, offset, baseRevision}`，响应七字段为 `snapshotId/baseRevision/prefix/offset/next/total/done`；Root 沿原 wire ticket、未读与媒体接线续传，滚动无历史 RPC。Rust 完成后原子接纳全量缓存及索引，刷新复用公共前缀并从受影响轮次替换后缀；指纹覆盖真实 SDK ID、时间状态与工具内容，保缺省和显式空值语义。集合无额外总条数／总字节截断，保实际帧、单条显示、隐私及预览预算。实测行高与占位虚拟化复用稳定 ScrollHandle／Composer／IME；跳转、回底与阅读恢复走本地缓存，普通刷新保现有正文与轮次卡片。协议及冻结收据见[历史读取记录](gpui-history-read-compatibility.md#用户批准的新方案完整历史快照)。
- **环境与外链**：交互业务继承完整宿主环境，保留明确业务路径注入；诊断继续最小环境。Linux 外链默认通过 PATH 的 `xdg-open`，显式覆盖仍可用；原窗口、明确激活与 HTTP(S) 校验保持。
- **继续会话**：`/resume` 使用当前项目完整已保存会话集合，移除 first-64 截断。
- **图片**：选择、本地文件粘贴、私有快照、journal 与恢复接受旧 Composer 的 AVIF、BMP、GIF、HEIC、ICO、JPEG/JPG、PNG、SVG、TIFF/TIF、WebP，原字节私有并原样发送。预览复用锁定 image codec 的七类栅格及 GPUI 本机 SVG；历史用户／普通工具图片共用该路径。SVG 内部引用可用，外部资源继续拒绝。预览保留 8 MiB 输入、512 px／边、96 KiB 派生 PNG 与独立 helper 资源／实际退出边界。内建生图与 ComputerUse 的各自输入门保持原范围。

## 单独保留的缺口

- **#128**：AVIF／HEIC 预览按用户选择延后；原文件发送接线保留。
- **#130**：含孤立 UTF-16 surrogate 的遗留 JS 正文尚无无损 native 表示，传输明确拒绝并保源。
- 显式只读／诊断的历史适配限 SDK v2/v3；普通交互的 v1 与旧格式迁移已复用原 SDK 打开流程。
- 运行时 Node ABI／PTY、`notify-send` 可用性与投递、Portal 关窗后收尾、GPU 和真实 SDK 行为分别待验；整体功能对齐继续按迁移清单跟踪。

## 验证与交接

本轮仅源码、回归编写与静态 diff 检查；用户自行启动。未执行测试、类型检查、构建、实际 UI／GPU／性能、源格式／codec 或平台运行验证；未读取真实用户资料，未执行网络、提供商或凭证操作，未提交或推送。源码收敛保持 SOURCE ONLY，原历史收据继续守所属快照。
