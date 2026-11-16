# GPUI 当前 Rust 锁图许可静态盘点

本页与 `native/licenses/rust-selection.json` 对应 UI 库拆分前的 `native/gpui/Cargo.toml`、`Cargo.lock` 快照。锁图是跨平台、构建及开发依赖的保守上界；实际目标、特性、链接关系与发行构件仍须独立核定。未运行 Cargo、构建、测试、候选构件或 GUI。

UI 拆分新增本地 `pion-ui` path crate，沿项目 MIT，正文见 [`native/ui/LICENSE`](../../../native/ui/LICENSE)。背景重建仅调整本地 crate 依赖边；原 JSON、摘要和下列统计保留所属旧快照，当前目标图及实际发行 inventory 继续待 G7。本轮未运行 Cargo 解析或构建。

## 固定来源与当前结果

- 672 条锁包含本项目 1 条和 crates.io 671 条。671 个 registry 归档均已用 SHA-256 对照当前 lock checksum；583 个来自本地缓存，88 个来自 `https://static.crates.io/crates/NAME/NAME-VERSION.crate`。读取仅限归档内 manifest 与许可证、NOTICE 等文本，未解包源码树或执行归档内容。原来 88 项缺缓存 manifest 均已取得经校验归档内的 manifest。JSON 逐项保留精确 archive URL、checksum、manifest 成员路径和 SHA-256。
- 完整许可原文保存在 `native/licenses/rust/pkg/NAME-VERSION/`，JSON 对每份记录 SHA-256 和 archive 成员路径；部分包内缺文本的条目补充固定 GitHub commit 原文，commit 从对应已校验归档的 `.cargo_vcs_info.json` 取得，记录精确 URL 与 hash。该元数据建立版本与上游 revision 的关联，源码一致性和上游未列出的声明仍需发行审查。
- 637 个 registry 条目已有所选许可分支的完整文本候选，其中 634 条主要由文本内容检测，3 条直接核对固定版本来源；另 33 条现有版本声明和 SPDX 标准引用，`libfuzzer-sys` 另列为 MIT 原文候选加 NCSA 标准引用。识别是静态候选，版权归属、各文件的许可、嵌入源码、NOTICE 和选择的适用性都须人工复核。文件名本身未作为 MIT 全文证据；组合 `AND` 要求全部选定文本候选齐备。历史统计与本次分类口径不同，勿相加。
- `Unicode-3.0` 与 MIT 的复合项同时保存两份原文；`self_cell 1.3.0` 拟选 Apache-2.0，避免采用 GPL 分支。`dunce 1.0.5` 包内为 CC0 原文，拟选其声明的 CC0-1.0。斜线旧式表达式按上游双许可选项处理，发布前复核。所有选择均以 JSON 为准，并保留其他已发现的许可原文。

## 组合表达式与嵌入源码复核

复核全部含 `AND`/`WITH` 的锁包：`libfuzzer-sys` 拟选 `MIT AND NCSA`；`unicode-ident`、`unicode-properties` 拟选 `MIT AND Unicode-3.0`。`linux-raw-sys`、`rustix`、`rustix-openpty`、`wasi`、`wasip2`、`wit-bindgen` 的表达式均含独立 MIT OR 分支，拟选 MIT；具体文件声明仍须独立审查。JSON 的 `detected_full_text_candidates` 及文本匹配仅是机械识别候选；包括所选 MIT 在内，均仅表示所核文本范围，完整 package 许可、深层源码和版权通知仍须复核。

`libfuzzer-sys 0.4.13` 根 README 将 `libfuzzer/` 声明为 NCSA，归档中该目录含嵌套源文件的 SPDX `Apache-2.0 WITH LLVM-exception` 标头。全部 56 个 vendored 文件的限定字面扫描及源路径、hash 记于 `native/licenses/rust/pkg/libfuzzer-sys-0.4.13/VENDORED-REVIEW.md`；原校验归档保持为源证据。包内未发现独立 NCSA 全文；另存固定 SPDX v3.26.0 [NCSA.txt](https://raw.githubusercontent.com/spdx/license-list-data/v3.26.0/text/NCSA.txt)，SHA-256 `b31bbfd06e221b39e1a877fb3f91b32fe9e88c87c1b46d11cd2bd5c822ec71e3`。该标准模板保留占位符；README 与源码标头的关系、真实版权和适用义务均留待发行复核，原源码声明继续保留。

## 33 个锁包：版本声明与标准引用

`block@0.1.6`、`block2@0.6.2`、`dispatch@0.2.0`、`dispatch2@0.3.1`、`mac@0.1.1`、`malloc_buf@0.0.6`、`objc-foundation@0.1.1`、`objc2@0.6.5`、`objc2-app-kit@0.3.2`、`objc2-cloud-kit@0.3.2`、`objc2-core-data@0.3.2`、`objc2-core-foundation@0.3.2`、`objc2-core-graphics@0.3.2`、`objc2-core-image@0.3.2`、`objc2-core-text@0.3.2`、`objc2-core-video@0.3.2`、`objc2-encode@4.1.0`、`objc2-foundation@0.3.2`、`objc2-io-surface@0.3.2`、`objc2-metal@0.3.2`、`objc2-quartz-core@0.3.2`、`objc2-security@0.3.2`、`objc2-ui-kit@0.3.2`、`objc2-user-notifications@0.3.2`、`objc_exception@0.1.2`、`objc_id@0.1.1`、`pathfinder_geometry@0.5.1`、`r-efi@5.3.0`、`r-efi@6.0.0`、`seahash@4.1.0`、`simd_helpers@0.1.0`、`winapi-i686-pc-windows-gnu@0.4.0`、`winapi-x86_64-pc-windows-gnu@0.4.0`。

这 33 个版本的归档经 lock checksum 校验后，从内存读取各自 `Cargo.toml` 原件并保存至 `pkg/NAME-VERSION/version-evidence/`。JSON 逐项保留原始 `license = ...` 行、manifest SHA-256、authors 和源文件标头摘录的路径与 SHA-256；authors 仅作作者字段记录。33 个版本均声明 MIT 单选或可选分支，暂选 MIT；此组无 AND 表达式。`source-headers.json` 原样记录各归档内指定源码扩展名、前 120 行中包含 copyright/license/SPDX 的注释行及邻近注释；没有版权行时标注该限定扫描范围内 `upstream notice absent`。该扫描仅提供标头线索，其他文件、深层文本及第三方来源仍待审阅。未发现版权行的条目保留空结果，未添加推测版权人。

标准正文是固定 SPDX license-list-data `v3.26.0` 的 [MIT.txt](https://raw.githubusercontent.com/spdx/license-list-data/v3.26.0/text/MIT.txt)，保存在 `native/licenses/rust/spdx-v3.26.0/MIT.txt`，SHA-256 `6d7c9e9d7d12c8d3753bdb24417b84819ba4d6c2f025c37948113d86dc81eef9`；JSON 中各条的 `standard_reference` 均明确标注引用，已有包自带或固定 commit 原文另保原记录。标准模板中的版权占位符仅属模板，须结合实际权利通知审查；标准引用只准备携带许可正文，license grant 依具体版本上游 manifest/source 声明，引用自身不创造授权。完整文本候选、版权通知充分性、嵌入源码和法律审核分别记账，33 项仍待发行审查。

### 未来 macOS 许可阻塞 / 当前 Linux 未选目标

固定 `objc2` 框架 commit `7b1abfd750a2cacaea71d6a56ecfb83cb7de560b` 的 `LICENSE.md` 链接 SPDX 正文并说明 Apple SDK 派生风险；补充记录位于相关 `upstream/LICENSING-REVIEW.md`。该风险独立保留为未来 macOS 许可阻塞，标准引用仅提供正文。当前项目 `native/gpui/Cargo.toml` 第 11 行选择 `gpui-pre-platform` 的 `wayland`；已核 checksum 的 `gpui-pre-platform 0.3.10` 归档 manifest 保存在 `native/licenses/rust/pkg/gpui-pre-platform-0.3.10/target-evidence-Cargo.toml`（SHA-256 `6739856ff2c337f8903f9c17f7c2771a5908eb28f9e3934a3145e136d39df409`），其第 60 行将 wayland 指向 `gpui_linux/wayland`，第 88 行限定 Linux/FreeBSD 平台依赖，第 110–113 行将 `gpui-pre-macos` 依赖限定 `target_os = \"macos\"`。另经 checksum 校验的 `gpui-pre 0.3.10` 归档 manifest 第 581、585 行将 objc2 Core Foundation/Core Video 限定 macOS/iOS，第 638、642 行将 objc2/Metal 限定 macOS；精确归档 URL 与 checksum 见 JSON。上述证明对应直接平台依赖条件，完整传递目标图及实际构件仍须核定。当前产品范围为 Linux Wayland，Windows/macOS 支持仍属 G7 后续门。

## 本次已核对的三项与范围

`screencapturekit` 与 `screencapturekit-sys` 0.2.8 的校验归档均含同一 VCS commit `77c7b58a3602fec64d8f981fb62665f4cc984ed9`，对应仓库 MIT 全文与版权声明已保存；许可要求复制许可及版权声明。`zune-inflate 0.2.54` 由归档 homepage 和 VCS commit 定位仓库，拟选固定 commit 的 Zlib 全文；须保留来源、标记修改且在源码分发中保留 notice，其 README 所述 libdeflate 渊源另待审查。上述均为许可文本候选，文件级和发行适用性仍待核实。

上述三项全文已直接核对；634 条既有检测结果、33 项版本声明加标准引用以及 `libfuzzer-sys` 的混合分类仍为候选，尚待人工归属与嵌入依赖审查。锁文件给出跨目标上界，Linux Wayland 完整实际目标图和最终构件仍待发行证据确定。

## MPL 覆盖源码准备

`option-ext 0.2.0`、`dwrote 0.11.5`、`cbindgen 0.28.0` 的选定分支包含 MPL-2.0，具体是否进入发行由目标图确定。`dwrote` 的校验归档及固定 commit 根目录缺少 MPL 全文，归档内 `src/lib.rs` 标头声明 MPL 2.0 并指向标准文本；账本明确记录使用另一个经校验锁包 `option-ext 0.2.0` 的 MPL 原文副本，来源未冒称 dwrote 自带。适用 MPL 发行时，应按 3.1–3.3 节提供与实际发行版本和修改完全对应的 covered source、保留文件通知及许可证，并向接收者提供取得说明。准确的原始来源分别为 `https://static.crates.io/crates/option-ext/option-ext-0.2.0.crate`、`https://static.crates.io/crates/dwrote/dwrote-0.11.5.crate` 和 `https://static.crates.io/crates/cbindgen/cbindgen-0.28.0.crate`，checksum 见 JSON。未来发行应准备本地随包的对应 covered source 和修改，并校验来源、通知与分发布局；当前链接和许可副本仅为准备资料，尚无源码随包或发行履约收据。

## 发行余门

锁图内各包的文件级版权、深层嵌入依赖和素材、全部适用 NOTICE、系统库、工具链、Node、SDK、PTY、字体和图标均须结合实际平台与发行物复核。G7 需要最终 SBOM、构件及链接图、对应源代码与最终包内许可核验。`docs/native/licenses/gpui-p0-license-evidence.md` 保留当时候选范围，当前账本仅覆盖上述锁文件快照；当前工作未完成实际发行审查。
