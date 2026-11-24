# P7 离线数据迁移 foundation

**当前使用入口：** [#68 显式离线导入](../migration/gpui-offline-import.md)描述只读计划、确认执行和隔离文件系统验收。下文保留原基础实现历史；其中无确认字段的 import DTO 仅描述受信底层 API。**Electron 会话设置页的迁移快照面板已移除**，下文提到的面板导出仅为历史记录。CLI 仍接受此前保存的快照。

## 本轮范围与验证状态

新增源码提供显式 `export → import → inspect/reconcile`，独立于业务 UI、SDK 和 Chromium。仅编写源码与纯内存 mock 回归；未运行 tests、types、build、CLI、安装、网络或 GUI，未读取真实用户 profile。现有 staged main/P4/P5/P6 保持原样。实现基础与 G7 数据/平台/回退签收分别记账。

入口：

- `src/shared/native-data-migration.ts`：版本化 DTO。
- `src/host/native-data-migration.ts`：`createNativeDataMigration(ports?)`；返回 `exportData`、`importData`、`inspect`、`reconcile`、`drain`，默认绑定全部轻量文件 validator。
- `src/host/native-data-migration-entry.ts`：构件入口 `createMigrationTool(options?)`，默认带完整 validator 与纯布局 converter；成对显式 captureSourceProfile/captureSessionsRoot 可绑定实际 UsageLedger，不配置时账本保持 blocked。
- `src/shared/native-layout-migration.ts`：纯 Dock v1/v2→v3 normalize、类型与叶/split/ratio helper，供旧 renderer 与迁移共用；无 DOM/localStorage/Node。
- `scripts/native-data-migration.mjs`：源码维护入口，要求显式本地已构建 ESM `--adapter-module /absolute/built-adapter.mjs`；stdin 输入 JSON intent。导出 `runMigrationCli` 供纯 mock。此处未启动该入口。
- `tests/unit/native-data-migration.test.ts`：全内存 IO/参与式 marker mock，编写成功/部分失败、保源、全部默认 validator、六域坏 schema 预检、未知字段/版本、锁、源变化、usage capture pending、close unknown、共享布局转换与独立 receipt 失败回归；本轮均未执行。

构件已把 `src/host/native-data-migration-entry.ts` 加入六个 NATIVE_ENTRIES，按同一 ESM batch 保留 `createMigrationTool`；实际 capture 组合位于 `host/native-migration-usage.ts`。脚本使用标准 Node ESM dynamic import，通过绝对本地 `.mjs`/`.js` 路径加载已构建模块；裸 TypeScript 没有运行承诺。加载 adapter 会执行其代码，路径属于显式受信本地维护工具输入，bundle 内无模块路径/端口配置。文件迁移仍经显式维护 CLI；当时的 Electron 会话设置页曾提供只读显示快照导出入口；导入后的专用显示/阅读文件已接 GPUI 支持字段恢复链。

## 显式路径与 intent

所有路径要求当前平台的规范化绝对非根路径，拒绝 NUL、同路径、相互嵌套。实际 `realpath` 与指定路径须一致，源目录、bundle 直接目录、目标父目录和实际目标目录持身份；符号链接/别名拒绝。源须已存在，目标使用非 recursive `mkdir` 独占创建；已有目标目录（含空目录）、数据或锁均保留并拒绝导入。

示例 DTO（仅格式说明）：

```json
{"operation":"export","requestId":"explicit_export_1","sourceProfile":"/explicit/old-profile","bundlePath":"/explicit/exports/data.json","files":["pion-theme.json","pion-questions.json"]}
```

```json
{"operation":"import","requestId":"explicit_import_1","sourceProfile":"/explicit/old-profile","bundlePath":"/explicit/exports/data.json","targetProfile":"/explicit/new-profile"}
```

`inspect/reconcile` 与 import 使用相同字段，将 operation 改为相应值，并传原 import 的 requestId。它们只读实际目标、计划/结果和逐域 receipt；无 marker 创建、补写、清锁、重试、删除或回滚。

`requestId` 为 1–96 个 ASCII 字母、数字、`_`、`-`。它提供意图关联。真实 source proof 由 `ProfileWriter.acquire(sourceProfile)`、`assertOwned()`、源文件快照及 bundle sourceProfile 精确匹配建立。bundle 内自述 capture/source 字段单独无准入作用。没有默认根、HOME/SDK 根发现或确认 boolean 替代来源校验。

## 文件、schema 与预算

允许显式选择的文件严格为：

- `pion-settings.json`
- `pion-theme.json`
- `pion-questions.json`
- `pion-subagents.json`
- `pion-session-organization.json`
- `pion-capabilities.json`
- `projects.json`
- `pion-tool-permissions.json`
- `pion-provider-visibility.json`
- `pion-usage-ledger.json`

未知文件名、重复文件、坏 JSON、未知 envelope/schema 版本均在目标创建前拒绝。所有轻量文件默认可用：主题直接核 `isThemeId` 字符串；AppSettings、projects、provider visibility 和 tool permissions 仅新增原 parser 的 export；capabilities 直接复用原 `validateCapabilityPreferences`。tool permission parser 本身纯校验全部 owned 类别，无 FS、路径推导或补造 deny。main runtime 调用与坏读行为保持原样。usage envelope 的 `data` 复用原 `validateUsageLedgerDocument` 纯导出，未实例化 Store。

原 validator 返回值只用于验证，写入仍使用原始 JSON 文本；projection 严格覆盖已知字段并保留原始未知字段（包含 capabilities/defaults、provider visibility、subagent model 和组织嵌套字段）。动态 overrides、projects、权限类别和账本必需 identity/数值继续完整验证。版本字段出现时要求当前 v1，账本 data 同时沿所属 validator 核版本。无配置数字 clamp、默认覆盖、checksum 重算或未知数据填零。六域已知坏 schema 在 import 创建目标前拒绝，usage bundle 自述也须先过完整 schema。

账本要求实际 UsageLedger 所有者的 durable capture。CLI 可成对指定 `--capture-source-profile /absolute/old-profile --capture-sessions-root /absolute/existing-sessions`；实际源 ProfileWriter 证明与目录身份 callback 贯穿原事务、完整 required 解析、sync/close/flush，成功才返回 capture receipt。无配置仍 blocked，不启动 SDK/认证或后台 collector。

每个普通配置最多 4 MiB；提问另守原 4096 bytes。renderer snapshot 最多 8 MiB，CLI stdin intent 最多 16 MiB。账本、含账本 bundle 与 backup 无人为 aggregate 大小/receipt/lineage 上限，仍受真实内存/FS 能力影响。所有数字大小为 UTF-8 字节。

每个源文件采用 no-follow/nonblock FD，读前路径/FD stamp 和读后 FD/路径 stamp 比较（dev/ino/size/mtimeNs/ctimeNs），核真实读取长度及严格 UTF-8；源文件要求 regular、单链接。目录持实际 FD，重复核 dev/ino 与 realpath。导出所有文件预读完成后逐个重读；导入在目标创建前全量预检与当前源精确 hash 比较，每个配置发布前再读源。参与式准入假设与既有 ProfileWriter 一致，未接协议的外部 writer 仍属独立风险。

## writer、发布和保源

源根先只枚举一级名字，`lock` 或 `.tmp-` 名字保守拒绝；随后获取既有 `ProfileWriter`。现有/未知 marker 持原样，始终无 PID、年龄、超时清锁。目标另获自己的 ProfileWriter。原 profile 仅发生参与式 marker 的创建/正常释放；源数据、凭据及旧客户端所有权保持。

单个文件：同目录独占暂存 → 完整 write/sync → 私有暂存路径/FD身份 → exclusive hardlink no-replace 发布 → 正面身份核对后仅 unlink 自有暂存链接 → target/held FD 身份/size/mtime 核对 → 目录 sync → 实际 close。现有 `writeAtomicJson` 使用替换式 rename；此新目标事务采用独占发布，避免覆盖现有目标。普通失败保私有暂存用于观察；路径或 close 未知保原 handle、实例隔离与 marker，所有实际 Promise 等待原收口，无 deadline/自动 retry。

目标文件：

| 路径 | 作用 |
| --- | --- |
| `.pion-migration-plan.json` | 先发布不可变逐域计划，初始 not-published |
| `.pion-migration-source-bundle.json` | 完整原 bundle 备份，含原 unknown 字段与原配置文本 |
| 选择的配置 basename | 各自独立发布 |
| `pion-renderer-import-v1.json` | 显示专用 renderer snapshot/native layout 投影 |
| `.pion-migration-receipt-N.json` | 每个成功域在 sync/close 完成后独立发布正面回执 |
| `.pion-migration-result.json` | 最终结果快照，或部分失败结果 |

`MigrationManifest.receipts` 按域使用 `published/not-published/failed/unknown`，包含预期 sha256；可选 publication 独立保 link outcome、targetVerified、directorySynced、fileClosed 物理事实。域本身完成 sync/close 后，随后独立 receipt 文件失败仍保持该域 published；inspection 缺正面 receipt 继续观察为 unknown。未知 close 保原 handle，绝无再次 close。resourceState 独立反映资源关闭。中途失败停止后续域，保源、backup、已发布目标与暂存；结果文件失败由返回值报告。多文件无整体原子承诺。退出时 marker/FD 释放发生在最终结果文件之后，迟到关闭未知反映于返回值/保留 marker；磁盘结果可能早于该关闭事实。CLI 错误退出与 inspect 继续保守对待它。

inspect 对照计划/结果、目标 bytes 及逐域正面 receipt；仅匹配 bytes 时给 unknown，避免将崩溃后存在的文件当作原 sync/close 证明。它检查自身读取的真实收口，旧进程未知关闭持续按原资源边界保留；inspect 的 published 仅表示存在相符文件和历史逐域发布记录。目标 marker 存在时 inspection 将 resourceState 标为 unknown；原 marker/暂存留存应由操作者连同返回的资源状态审阅。续作/撤回仍需新的显式方案，当前 reconcile 与 inspect 同为只读，无自动重试。

## renderer 与布局承接

`rendererSnapshot` 必须来自旧版显式用户导出的 `version:1` envelope，包含真实 `origin` 及显式 entries：`key/version/kind/value`。kind 限 layout、visibility、reading、favorites、sort、display；layout entry 版本限 1/2/3，其余 entry 版本限 1，未知版本明确拒绝；value 保原存储文本；display 可为原始主题 ID 等非 JSON 文本，其余分类要求 JSON，key 沿合法 bundle 输入，库不内置或猜测 Chrome key，不读取 Chromium 数据库。

完整 sourceSnapshot 原样备份，阅读真实 entry/offset/origin、收藏、排序和非 browser 显隐保原值；只恢复显示，不恢复业务执行。layout 条目默认复用 `src/shared/native-layout-migration.ts` 的纯 `normalizeDockLayout`，并核 entry version 与原 layout version 一致。该文件提取原 normalize 及所需叶/split/clamp 工具，不迁入 UI geometry；旧 renderer 与迁移已共用同一 normalize，原重复 helper 已移除。v1 沿原 pixel-to-ratio 换算，v2/v3 ratio 越界直接拒绝；原树始终保留。库不导入包含 localStorage 函数的 React 工具模块。原始含 browser 树保在 sourceSnapshot，独立 v3 layouts 投影沿原 converter 剪枝；五叶多面板几何、顺序、比例及显隐已映射到常驻原生 pane；隐藏分支折叠而原树不变，聊天持续显示，Git/Terminal 与工具页共用实体。局部新选择限当前内存状态，不回写导入源；真实效果继续待 UI/G7。

当时的面板可显式生成只读快照；对已保存的快照，导入在目标 mkdir 前预检完整投影，再分别发布 `pion-native-display.json` 与 `pion-native-reading.json`，各有 receipt。Node `display.read {}` 与 `display.collections` 组成默认第9/10个只读方法，仅当前 profile 的固定文件；read 为64 KiB metadata，collections 对最近成功 read 的冻结快照按64项/实际32 KiB JSON分页，排序大数组拆成16 KiB片，完整收齐后合并一次采用，单个超预算字段明确拒绝而源数据保留；真实主题 Store 优先于导入缓存，坏主题读拒绝且不覆写。GPUI 在所属 Ready 后每连接读取一次，隐藏 Ready 后激活补读；所有分页核同一 snapshot/offset 与原 owner/selection/visibility/UI/workbench receipt，失败保最近已采用数据，不重挂载 pane/草稿。支持五个既有主题 ID、侧栏及被动业务页显隐，聊天持续可见；完整树/比例采用到五叶几何；收藏按真实 path 标记并优先列出，session-order 按真实 cwd、项目/分支序按原 scope 与实际 projectCwd 排序，仅重排实际发现项，不生成未知行。导航间距/窗口、耗时开关及预览密度由原实体消费；费用开关显示隐藏/未知，当前历史来源无核验金额，不补查询或伪造零。末尾阅读沿原 follow；非末尾保真实 entryId/signed offset 与 `legacy-user-anchor-v1`，待真实用户索引及当前 canvas paint/无遮挡布局回执后，按当前逻辑像素视口参考线定位，跨页/重排继续守布局/手势代际。完成恢复不自动覆盖原记录，用户新阅读再按 native viewport-top 写入。真实几何/重启目视仍待 G7。

## 账本、SDK 与排除

ledger 同时要求完整 schema validator 与 `captureUsage(sourceProfile, assertCurrent)` 正面回执 `{sourceProfile,captured:true}`。导出和导入均在实际源 ProfileWriter 内，先校验全部已选 schema 再等待该端口；capture 完成后重新读取并验证实际导出 bytes，不依据 bundle 的 captured 自述放行；capture 后源 ledger 若与 bundle 不同，导入明确拒绝并保源，需要用户显式重新导出。缺 capture 端口返回 `usageExcluded/blocked`，未选择账本时结果 `usageExcluded:true`。底层迁移库无 SDK/认证或隐式扫描；显式 capture 组合只读取所选 sessions 数据，未变证据不刷新 collectedAt/文件 bytes，普通已收口失败可显式重试，实际 pending 继续等待。

完整原账本文本保 checksum、unknown 字段、全部 receipt/alias/lineage，不截断、不重算。ledger validator、实际 capture 所有者与 CLI 已接。严格 `closeUnknown === true` 沿源读取/目录/ledger Store/迁移传播，保原 handle、Promise 与 marker，不重试关闭或清锁；普通 closed failure 保原恢复语义。独立 SDK CLI writer 不属于该 profile marker，源 JSONL 仍原样留存，采样未声称全账户停止。

以下始终留源：SDK JSONL、分支显示元数据、packages、SDK settings/auth/config、Browser partition/cookie/cache、未知 completed.sqlite、内存 task/tool/permission/queue。会话迁移沿既有 P4 dedicated copy/migrate/SDK stop/inode owner，无新 writer。snapshot 无执行恢复。没有复制/symlink auth、自动 merge、删源、自动 rollback 或默认客户端切换。

## G7 剩余门

- 完整旧 Dock 几何、分页收藏/排序、导航/耗时/预览偏好、真实 ledger capture 与阅读采用均已接源码，尚无执行收据；发现窗口、费用来源缺失及内存局部新选择保原限定范围。
- 实际旧客户端回退仍未演练；原源保留及离线 backup 属源码机制，尚无真实恢复/回退正面收据。
- 显式隔离 fixture 的实际文件系统/marker/目录 sync/no-replace/崩溃部分成功演练（本轮未授权执行）。
- 平台持久化与关闭收据、旧客户端回退、安装保配置和双端 writer 停止证据。
- 原计划包含真实 UI 快照导出；随面板移除，该项仅留历史。离线导入后仍待目视验证阅读和布局恢复；默认客户端、真实源/凭据与安装发布另行许可。

P7 的性能、发行、零 WebView 构件和 Electron 退役保父级独立范围；本基础源码交付未签收 G7。
