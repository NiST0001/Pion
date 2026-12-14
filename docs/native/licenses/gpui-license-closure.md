# 原生许可风险：当前处理与剩余签收

任务 #9 的资料、素材退出和候选防漏门禁已交付；**整体许可签收继续待定**。本次获准只读查询公开的固定版本上游许可证与源码元数据，未获新测试、构建、GUI 或安装授权。G7 的实际候选、目标依赖/链接图、对应源码和最终包收据仍待产生，当前无需以静态清单代替发行批准。

当前 #72 的离线补充、Wayland 文件级条款和最终构件交接见[随包审查](gpui-license-artifact-audit.md)。下文保留 #9 的历史材料与验收边界。

## 已完成的处理

| 风险 | 当前处理 | 证据 |
| --- | --- | --- |
| P0 的 GPUI Kit / Segoe 派生图 | 当前 manifest/lock 已退出 gpui-component 和 gpui-kit-assets；显式空 AssetSource，无默认/AllAssets 回退。 | [素材选择](gpui-license-current-assets.md) |
| 无完整权利链的诊断 PNG | ControlsLab 改用项目 MIT 的确定性 RGB 算法及内存 PNG 编码，移除旧 PNG 的活动编译引用；旧文件仅留历史，已知摘要始终拒入候选。 | `controls_lab.rs`、`native/licenses/assets-selection.json` |
| 字体、logo 与新增静态图 | GPUI 内嵌 Noto Color Emoji 和 [OFL-1.1 原文](../../../native/gpui/fonts/OFL.txt)，其余字体用宿主文件。候选门禁拒绝当前基线的全部独立 asset/font 输入，新素材须另行选定来源并修改受控策略。 | 空 AssetSource、`native-license.mjs` |
| Rust 许可表达式与原文 | 当前锁的 registry 归档均对照 checksum；保存全文候选、固定上游来源、NOTICE 与版本声明。缺包内全文者另保存明确标注的 SPDX 标准引用，版权不猜测。 | [Rust 记录](gpui-license-current-rust.md)与 `native/licenses/rust-selection.json` |
| 漏掉 AND 条款 | 修正 libfuzzer-sys 的 `MIT AND NCSA`，保存原声明、vendored 标头及 NCSA 引用；其 NCSA / LLVM 嵌入范围仍待审，当前禁止进入候选依赖。Unicode 复合条款分别保留。 | Rust 账本、候选 SPDX 分支验证 |
| SDK 1.4.0 根许可缺失 | 七个 pi 包核公开 tarball integrity、版本/仓库和固定 tag；保存 Mario Zechner 的 MIT 根许可与独立 MCP 文本。tag 与包 metadata 的关联范围明示。 | [Node/SDK 记录](gpui-license-current-node.md) |
| ConPTY 再分发来源 | 核固定 Microsoft release / nupkg / nuspec 与本地预编译文件的来源摘要，保存 Microsoft MIT 全文；未核其他文件继续排除。 | Node 账本及许可副本 |
| Node、MPL 与发行通知丢失 | 实际 Node 版本必须与 evidence runtime 绑定；每项候选代码需对应许可组件及已入包文本，MPL 额外要求 registry checksum 匹配的真实 source 归档、版本及来源取得说明。option-ext/dwrote 原始归档和取得说明已准备，cbindgen 归档的来源疑点保守暂缓分发。 | `metadata/license-evidence.json` 约束 |

上游全文、标准参考、原作者字段、原版权标头及实际发行物各有边界。标准许可模板本身提供正文，额外授权继续来自对应版本的真实上游声明；来源争议和缺少的第三方通知保持待审。

## 候选门禁

`native-package.mjs` 在 prepare/check 共用的 snapshotPlan 内调用纯 `verifyNativeLicenseEvidence`。schema 2 当前必需 `metadata/license-evidence.json` 和 `metadata/rust-dependencies.json`，并复用 `metadata/production-dependencies.json`。缺失输入的旧候选明确拒绝，历史通过收据保原快照。

- SPDX 括号、AND/OR、受限 WITH 与旧式 `/` 用显式语法计算可选分支；选用一个真实分支，AND 义务完整，未知/不支持许可直接拒绝。
- 每个选用原子条款须关联 `licenses/` 下真实入包的许可文本及摘要；引用校验实际 bytes，正文采用严格 UTF-8，来源 archive 可按原字节保留。
- GPUI、Node、SDK、service、native-module 和 asset 的文件逐项覆盖；Rust/npm 清单中的精确版本/表达式及实际 package.json 需与组件对应。Node runtime 版本与显式选定 identity 对齐。
- MPL 要求非空 source 及取得说明，说明引用真实 source 路径；缺实物不以网址或手填 passed 替代。
- 已知旧 PNG 摘要、未选定静态素材、libfuzzer-sys 未决嵌入范围、cbindgen 的来源待审、objc2 0.3.2 框架的 Apple SDK 派生风险均明确阻断，无 `riskAccepted` JSON 旁路。
- 门禁只检查证据一致性及携带条件，不判定真实链接闭包、上游权利链或法律批准；始终 `release: blocked`。

格式与范围详见 [构件文档](../history/gpui-p7-packaging.md)。未来工具输入需来自实际目标的收据，当前静态整锁上界直接作为发行依赖清单会保守命中未选平台/开发依赖，须先依实际生产者确定 scope。最终源码审查还修正包文件归属、Node 身份、素材重分类与许可正文冒充 MPL source 四处一致性缺口，并补回归源码，均尚未执行。

## #9 尚需的事实

1. 选定实际发行 Node / GPUI / SDK / PTY 字节，生成同一 snapshot 的 runtime、目标/feature 依赖和链接证据，逐项复核完整 notices、vendored 内容及系统库；当前整锁与 package-lock 均为上界。
2. 将相应 MPL covered source、实际修改与取得说明随包落地；核真正候选的 license 文件，而非仅有源仓库副本。
3. cbindgen 的 cppreference 标注和素材来源待审，原始归档暂缓分发，候选也拒其当前版本。Apple SDK 派生争议继续阻塞未来 macOS；当前 Linux Wayland 源码的直接目标条件有证据，完整传递目标仍待核。libfuzzer 只要进入实际候选清单便拒绝，后续确需分发时另核嵌入许可。
4. 核最终包、源包、调试/下载资产、平台签名与通知可获取性；用户另行批准发行。Node 系统许可副本仅覆盖其所属版本，其他 Node 二进制另核。

因此 #9 保留未完成项，与 #20 G7 的实际候选取证联合收口；本次没有将任务改名或把未决权利当作已批准。

## 本次检查边界

已做源码/文档阅读、公开固定来源许可研究、原始资料摘要核对、回归源码编写及静态 diff。未运行新的 types、测试、构建、目标程序、addon、GUI、真实 profile、认证/模型、安装或发布。原 main 暂存、用户改动和历史收据保持，未提交。
