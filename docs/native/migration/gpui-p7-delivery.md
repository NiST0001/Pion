# P7：当前实现进度与剩余交付门

P6 实现任务 #7 已完成，G6 保留联合验收。P7 迁移、布局与交付工具源码已补齐，任务 #8 按实现范围收敛；G7 统一验证与发行签收另由任务 #20 跟踪，许可任务 #9 保留。以下记录 P7 源码范围，实际效果与正式发行继续保门。GPUI 已是唯一源码开发前端；当前入口与旧宿主边界见[切换台账](../gpui-transition-ledger.md)。候选与发行保持阻断。

## 已实现

| 范围 | 源码与边界 |
| --- | --- |
| 显式离线导出/导入 | `src/host/native/migration/data-migration.ts`、共享 DTO 与默认 schema adapter；参与式 ProfileWriter、独立目标、原样备份、逐域发布/物理 receipt、只读核对、失败/未知保源。默认轻量配置有 validator，账本须实际 owner durable capture。见[当前离线导入指南](gpui-offline-import.md)。 |
| 旧显示快照 | Electron 会话设置页的迁移快照面板已移除。CLI 仍支持此前保存的 `rendererSnapshot` 及已有 bundle；原始快照保留，布局继续沿 renderer 与迁移共用的 converter 转换。普通会话 HTML/JSONL 导出保持原样。 |
| 候选构件 | 独立 schema 2 layout、显式 Node/SDK/原生模块/hash/许可声明、单批 ESM splitting 与六入口（含 data-migration）；无覆盖暂存及 manifest 校验，与开发构建及系统默认启动器分开。见[候选构件](../history/gpui-p7-packaging.md)。 |
| 候选启动/安装维护 | 显式 manifest/字节检查后传确定程序路径；默认只规划。新增 `native-install.mjs/-cli.mjs`：Linux 并列安装/升级、仅移除所选版本程序文件；wx 维护锁、原 inode/hash、真实 sync/close、未知持槽，保旧版/配置/认证及原默认入口。实际执行须独立授权，release blocked。见[启动与维护](../history/gpui-p7-launch-install.md)。 |
| 四层零 WebView | 活动源码/历史/删除回归/Electron 对照分类，候选依赖/构件/显式运行证据分别调查；unknown/pending 不作通过。 |
| 性能取证 | 惰性显式实例采样、held stat/祖先/代际、PSS 与 RSS 分开、实际 CPU 时窗、真实 marks/分位值/同条件对照；缺测不补零，无性能验收阈值与全资源释放推断。见[性能工具](../history/gpui-p7-performance.md)。 |
| CI 源码 | P7 独立手动 native-candidate workflow 源码，依赖下载须显式输入授权；旧 Electron quality/release 仅归历史快照。无安装、推送、标签或发布资格，所有收据范围独立。 |

## 本轮补齐的核心接线

- 实际 UsageLedger capture 与成对显式 CLI 根已接；原 ProfileWriter/目录证明进入完整 required 采集、事务 durability 与 flush。未变证据保原 bytes，严格 closeUnknown 标签沿读取/目录/账本/迁移保留原 handle/Promise/marker，普通已收口失败仍沿原重试语义。
- 显示/阅读投影在任何目标写入前预检，独立发布/receipt；`display.read {}` 接入 Node/第9只读方法/GPUI Root，64 KiB metadata，主题实际 Store 优先，五个既有 theme ID 与支持显隐按真实 UI 代际采用。
- 非末尾阅读保原 entryId/offset/reference，复用当前用户索引和 viewport canvas paint 回执，排除认证/子会话/图片遮挡后按新逻辑视口参考线定位；跨页/字体尺寸/手势继续守原定位屏障，无猜测 raw scroll、业务执行或自动覆写。源码接线与实际恢复效果分层。

- `p7_dock.rs` 保留五叶树、顺序、双轴比例及隐藏支折叠；真实 projects/chat/review/terminal/gitCommitTree 采用相对几何，Git/Terminal 复用同一常驻实体，聊天持续显示，工具页避免重复挂载。新增独立停靠显隐动作；此阶段局部新选择仍为内存状态，导入源及原快照不被回写。
- `display.collections` 为第10个只读方法：最近成功 read 的冻结快照、64项/32 KiB 实际 JSON 分页，排序大数组进一步分片并在完整收齐后一次合并。Root 全程核原 owner/epoch/selection/visibility/UI/workbench receipt；收藏只按真实路径标记，排序只作用实际发现项，未知项留源，发现窗口边界保原范围。
- 历史导航间距/窗口上限、原时钟耗时开关与预览密度已有实体消费者；费用开关显示隐藏/未知，当前历史来源无核验金额，不补 SDK 查询或虚构费用。只读新设置读取失败不清最近成功快照，隐藏 Ready 后激活补读且无重复请求；自动首会话选择等待显示读取/采用完成，避免内部选择抢占恢复 receipt，Shell 明确拒采用后解除该等待。
- 候选复制已补逐文件 sync→原 close 与目录 sync，维护锁与 unlink 均核原身份，卸载保原安装清单并追加正面移除收据。并列安装 ID 全新且永久保记录，失败留局部文件、未知留原对象/Promise/锁，无自动清理或回滚。

## 剩余验收与授权门

1. 源码开发入口已切至 GPUI；系统默认启动器切换和候选维护实证仍留 G7/发行准入。SDK JSONL/auth/包配置留原源。新本地维护入口只实现参与式已绑定 profile 与协作命名空间范围，无跨账户/非协作进程沙箱证明。
2. 新源码统一 types/回归/Rust/构建及候选路径/模块 identity/实际 ABI/关闭回归；P4 冻结通过计数未扩签到 P5–P7。
3. G4–G6 UI 门、真实数据回退演练、同机完整进程树性能、四层零 WebView/平台与最终发行布局实证。
4. 完整依赖/字体/素材许可、来源与签名；固定上游原文/标准引用、MPL 源码准备、原创诊断图和候选防漏门禁已有新增源码，#9 整体签收仍待真实候选/链接/随包证据，详见[许可处理](../licenses/gpui-license-closure.md)；安装/升级/卸载/默认切换与实际发行分别获准。认证、真实模型/收费、联网、系统调用和 Git 副作用仍独立准入。#86 独立工作流已退役，旧数据保持原地，不加入交付迁移或清理。

## 本轮检查

仅阅读、源码/回归编写、静态 diff 与新增文件空白检查；未运行 types/测试/构建/候选哈希、Node probe、真实 profile/进程采样、GUI、系统能力、目录联网、安装或发布。原暂存 main 同步及所有既有改动保留，未提交。脚本命令为后续显式执行入口，不是本轮执行收据。

源码、unit/mock、实际构件、运行/GUI、外部服务与收费资格分别记账。当前工具固定 release blocked，无以手填通过 JSON 替代 G7/许可的发布入口。
