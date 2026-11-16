# P3 / G3 冻结范围签收

**结论：P3 按用户冻结的三个退出门完成，G3 签收。** 范围限本机 Linux Wayland、隔离数据、本地 faux 提供商与实际 pi SDK；完整产品对齐及发行继续沿 P4–P7。

## 三个退出门

- [x] **集成**：最新 Rust `build --bins`、`test --lib --bins` 通过（179 passed、2 ignored）；Node/test 两套 `--noEmit` 通过；25 文件 781 项定向回归通过，另补 4 文件 9 项 owner/profile/只读门回归。后者与主批部分重叠，分别记数。Rust ignored 维持原显式根要求，不算通过。
- [x] **主链路**：新根实际 SDK/faux 走通发送、流式、中止、A/B 现存后台隔离、真实 queue 身份移除/取回/发送、参考原文、两图原字节/顺序、独立 PNG 预览、history/live entry 身份及分支时间收据。GUI 分段确认引用/预览、两图发送、A/B/Tab/取回/停止后重发、分页阅读及同根跨重启恢复/时间显示；以实际请求与 SDK/provider 记录限定反馈范围。
- [x] **安全收尾**：deny/信任/计划/权限、旧 owner、回滚、未知队列原 ticket、裁剪 final/真实空 final、真实 pending/FD 与只读门定向回归通过。成功进程及 GUI 均有实际 close、stdio EOF/join、profile marker 释放收据；SDK 143 与 sidecar/native 0 分层记载。

## 本轮实际修复

- 引用插入使用缓存 GPUI 的 `is_editable` API；坏 CRC 测试图修正并保留损坏输入拒绝回归。
- PNG codec 返回分支显式拒绝，修类型收窄；测试 fixture 使用真实身份和 G1 预算。
- 实际双后台探针发现 A 中止已完成却缺 live settled：原 active-only 发布过滤了 A。新增组合入口私有 `nativeScopedEvents` opt-in，仅 interactive Node 启用；已准入的背景事件带所属真实 `_pionLive`，发布前再次核 owner/backend/client/capability epoch。Electron、默认和只读路径保原行为，不改 activeKey、不启动或打开后台，不扩私有 widget 出口。

## 构建与回归收据

持久缓存根：`$HOME/.cache/pion/gpui-migration/`。

| 收据 | 范围 |
| --- | --- |
| `rust/logs/p3-g3-final-rust-{build,test}.log` | 最终 Rust 构建、179 passed / 2 ignored；首失败另存 `.first-failure.log`。 |
| `node/logs/p3-g3-background-{tests,types-node,types-test,build}-final.log` | 25 文件 781 passed、两套 types、独立 bundle；首两轮断言失败日志保留。 |
| `node/logs/p3-g3-final-safety-tests.log` | 4 文件 9 passed：connection owner、profile writer、只读 pipe/service。 |
| `node/tmp/p3-g3-background-products-final/source-hashes.json` | 已验证业务构件及源码清单；运行时为同缓存固定补丁 SDK。 |

## 实际 SDK / 管道

通过根：`node/tmp/p3-g3-case-dabbf707-faf6-45bc-81a9-54f531f4c13b/fresh/`。

- `result.json` passed=true；`receipts.json`、`g1.json`、`run-store-snapshot.json`、`provider-input.jsonl`、`children.jsonl` 保留。
- metadata/reference prepare/preview 期间 SDK starts=0；显式 Send 才创建 SDK。
- 原图未跨 G1；两份独立派生 PNG 共 142 bytes，最大 G1 frame 为 14517 bytes。参考原文仅在显式发送后按正常有界用户文本投影。
- 两张 PNG 的原字节/顺序在 SDK JSONL、RunStore 和 faux provider 观测一致；预览仅 IHDR/IDAT/IEND，独立 CRC/解码及尺寸/预算核验。
- A/B 同 cwd、不同真实 SDK session path；查询/队列操作/中止 A 后 B 仍 streaming，无第三次 SDK start。
- 实际 queue remove/edit、retained 同 run 旧 revision 取回、未来 revision 拒绝、实际 queue.send、abort settled 后手动发送通过。transport unknown 未人为注入，真实 retained 路径与 unknown 回归分别记证据。
- history 用户 SDK timestamp、所属 branch turn receipt、live append identity 核对通过。两个 SDK close（143）、所有已 spawn 子进程 stdio destroyed、sidecar 0/双 EOF、marker 释放；原 SDK/固定补丁副本/构件树及隔离 auth 前后保持。

追加定向：`node/tmp/p3-g3-case-fbc40468-acd6-4d98-b441-c56b01a042cf/fresh/` 验 SDK 分配后新 selection 预览与有符号/小数阅读；`node/tmp/p3-g3-case-e94bd411-338d-42a4-84d1-abb7ea6b2e45/fresh/` 验已有长历史发送、预览/page/index/reading，均正常实际收口。

## GUI、恢复及无逐请求日志复核

根：`node/tmp/p3-g3-gui-7co8n4v7/`；Wayland scale=1、1714×1382、RTX 5090/Vulkan，无截图或剪贴板操作。

1. 首次诊断入口：用户确认引用与 PNG 预览/阅读。实际记录仅一条引用发送与一次预览，最初宽泛反馈未用于签收未执行的图文/队列。
2. 正面正常退出后同根重开：用户确认阅读位置与时间显示。随后分步实际发送两图、A stream、B manual、Tab queue、取回、Stop A、原图文手动重发；SDK/provider 两图原 hash/顺序一致，有真实 queue.edit、abort、persisted aborted，用户确认完成后退出。
3. 最后使用无逐请求日志入口，在已有长历史发送 `P3 G3 manual` 后打开 PNG 预览，用户确认正常并退出。该 `agent-sidecar.mjs` 与已验证正常构件逐字节一致；仅私有测试 wrapper/child trace 提供隔离环境及分启动收据。

`postcheck.json`、`reopen-postcheck.json`、`normal-final-postcheck.json` 全部通过：exit0、stdio EOF/join、immutable inputs、各次实际 children close、marker 缺失；最终正常入口还核 products hash 和合成历史原前缀不变。向合成历史发送的新增条目按业务数据增长记录。

`g3-gui-qualified-evidence.json` passed=true。原 `g3-gui-evidence.json` 的“重开后继续操作仍要求整条阅读 position 不变”断言为 false，原文件保持；用户确认恢复正常后确有 16 次阅读保存，entry 仍 reading-0152，offset 由 0 更新为 -192。最终签收区分恢复反馈与后续明确阅读动作，不重标旧断言。

本轮相关 supervisor、GUI、sidecar 及 SDK 实例均结束，无新增后台实例。

## 失败记录保留

- 首探针过早读取尚未 debounce 落盘的 RunStore 得 ENOENT；修等待真实持久收据，新根重验。失败根保留。
- `p3-g3-case-8a0d025c-92aa-4921-bccf-b28ee83fbc50` 暴露背景 settled 发布缺口；原失败及双 SDK/stdio/marker 收尾保留，产品修复后 dabb 新根通过。
- 首 GUI `p3-g3-gui-graew942` 曾业务 sidecar 非零退出，原因未确定；原 postcheck 失败保持。该轮向合成阅读历史实际发送，原历史前缀保持、附加 SDK 条目导致整文件 immutable 断言失败。后续新会话、已有长历史及无逐请求日志正常入口均完成对应复核，旧根、日志与失败状态保留，不作历史通过。
- 已有历史定向首版 probe 错将首条旧用户消息与新增参考消息比较，修为真实新增条目再用新根复核；原断言保留。

## 移交与硬门

JPEG 预览、图片双击编号引用、远程图片/通用资源加载、跨重启草稿持久化、扩展 Markdown/动效、复杂几何/异常/跨后台完整矩阵继续留 P4/P7。单次未复现故障的诊断记录随异常加固保留。真实模型、认证/费用兼容性、跨平台、字体/素材许可、生产构件及发行独立验收。本次无下载、安装、原认证访问/迁移、真实模型或付费调用、提交、推送或发布。
