# GPUI P0：候选图许可与资源重点审查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

本记录是静态证据和可供后续审查的许可路径，**完整原文审查与发行审查均待完成**；它既非法律意见，也未对整体兼容性、实际分发或 G0 作通过结论。候选图见 [声明清单](gpui-p0-license-evidence.md)；图中出现、构建时使用、实际链接及最终分发各自独立。四个目标图由同一 Linux host 解析，host/build 单元和 target 单元可能合并。

## 证据身份与范围

仓库 `tests/fixtures/gpui-p0-probe/Cargo.lock` 的既有记录 SHA-256 为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。以下为本次读取的清单文件 SHA-256；包数为第三方不同名称和版本数：

| 清单 | 包数 | SHA-256 |
| --- | ---: | --- |
| `tests/fixtures/gpui-p0-probe/licenses-linux.json` | 504 | `f9fdb75c72a713356c2de067852a155eb43cabe3b13cfdcc5d18f2c2d027eb2b` |
| `tests/fixtures/gpui-p0-probe/licenses-windows.json` | 396 | `cba66ded7cfaaf5a242eba47df944aee2a29590785fce5c315964aef3b6855bd` |
| `tests/fixtures/gpui-p0-probe/licenses-macos-x64.json` | 403 | `29719c8c5c4102340c020f1b54770bb7b532647f4a10d305d096066f55fba7a9` |
| `tests/fixtures/gpui-p0-probe/licenses-macos-arm64.json` | 402 | `767a40cfbff2a84ad46150b16e31b78ce9c282a064fe769181ddb824a409bfc1` |

下文 `R` 表示 `/tmp/pion-gpui-p0.c2w4nWKX/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`，解压包路径为 `R/<包名>-<版本>/…`；对应归档位于同 registry 的 `cache/index.crates.io-1949cf8c6b5b557f/<包名>-<版本>.crate`。以下重点包的归档 SHA-256 本次读取后与四份清单所载值逐一对照一致；`self_cell` 与 `linux-raw-sys` 仅见 Linux 清单。此校验用于识别归档，解压目录中每个文件尚未逐一与归档对照；临时目录可能清理，发行前应保存对应来源和原文。

| 包版本 | `.crate` SHA-256 |
| --- | --- |
| `option-ext 0.2.0` | `04744f49eae99ab78e0d5c0b603ab218f515ea8cfe5a456d7629ad883a3b6e7d` |
| `self_cell 1.3.0` | `2ab42ca02749e120097e328d91d415325bdf43b1c72c4c8badf37375fe40a813` |
| `rustix 1.1.6` | `e5e76742e5294153d4dde1207dbec5bdd81eef6fabdc0d2118babadabfd858aa` |
| `linux-raw-sys 0.12.1` | `32a66949e030da00e8c7d4434b251670a91556f4144941d37452769c25d58a53` |
| `encoding_rs 0.8.44` | `89253175e704ab869b04f9db224d38630e0211a53841a79181deae0889e169f5` |
| `unicode-ident 1.0.27` | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` |
| `unicode-properties 0.1.5` | `993ad287eb20e8ba755312801cfe1413e0f25d604075863acaddca10b04c1833` |
| `gpui-kit-assets 0.8.1` | `c214017b45e5654665f18faa551f58a2c2c8d25efe6632b1a443ba8edf365e96` |

## 高风险声明：逐项文本和候选路径

哈希均为 `R` 相对路径所指文件的 SHA-256。许可候选来自上游声明和已读取文本，仍需核对文件级来源、实际改动、构建与分发方式。

- **MPL**：`option-ext-0.2.0/Cargo.toml` 声明 `MPL-2.0`；`LICENSE.txt` 为 MPL 2.0 原文，SHA-256 `66a3107d5ad6a058aab753eaac2047ccb2ed0e39465dd0fe5844da3e300d5172`。原文 3.1–3.4 涉及 covered source 的 MPL 条款、可执行形式相应源码获取说明、Larger Work 及保留通知。候选路径是按实际 covered 文件和修改保留源码、许可证及获取方式，结合最终分发方案逐项审查；本次未界定产物内 covered software 或确认源码提供方式。
- **GPL 选项**：`self_cell-1.3.0/Cargo.toml` 声明 `Apache-2.0 OR GPL-2.0-only`；`LICENSE-APACHE` SHA-256 `c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4`，`LICENSE-GPLv2` SHA-256 `f9c375a1be4a41f7b70301dd83c91cb89e41567478859b77eef375a52d782505`。可供考虑的路径是选择作者声明的 Apache-2.0 分支并保留适用通知；GPL-2.0-only 为另一选项，其原文第 2、3 条涉及衍生作品和源码分发条件。该建议仅针对这一包，其他 GPL 或独立来源仍需逐项核验，尚未作最终许可选择。
- **Unicode 与代码双重条款**：`unicode-ident 1.0.27` 和 `unicode-properties 0.1.5` 均声明 `(MIT OR Apache-2.0) AND Unicode-3.0`。各包 `LICENSE-UNICODE` 的 SHA-256 分别为 `f7db81051789b729fea528a63ec4c938fdcb93d9d61d97dc8cc2e9df6d47f2a1`、`e7a93b009565cfce55919a381437ac4db883e9da2126fa28b91d12732bc53d96`，版权年份各异。前者 README 明确说明生成表同时涉及 Unicode 与代码许可。候选路径是为代码选择 MIT 或 Apache，并保留适用 Unicode 版权与许可通知；具体数据及生成文件来源仍须逐项核验。
- **Unicode 单独声明**：四份清单各含同样 18 个 `Unicode-3.0` 包：`icu_collections`、`icu_locale_core`、`icu_normalizer`、`icu_normalizer_data`、`icu_properties`、`icu_properties_data`、`icu_provider`（均 2.4.0），`litemap 0.8.3`、`potential_utf 0.1.6`、`tinystr 0.8.5`、`writeable 0.6.4`、`yoke`/`yoke-derive 0.8.4`、`zerofrom`/`zerofrom-derive 0.1.8`、`zerotrie 0.2.5`、`zerovec 0.11.9`、`zerovec-derive 0.11.7`。各自包根 `LICENSE` 哈希均为 `f367c1b8e1aa262435251e442901da4607b4650e0e63a026f5044473ecfb90f2`；该原文含 Unicode 版权许可通知与 ICU 来源提示。已核路径及文件哈希并读一份相同原文，包内数据及其他嵌入文件的逐项来源仍待核。
- **LLVM 例外**：`rustix 1.1.6`（四图）与 `linux-raw-sys 0.12.1`（Linux）声明 `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`。两包 `LICENSE-Apache-2.0_WITH_LLVM-exception` 哈希均为 `268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5`；原文将特定编译嵌入情形的 Apache 4(a)、4(b)、4(d) 与特定 GPLv2 组合情形分别处理。可考察普通 MIT 或普通 Apache 分支，也可在满足原文适用条件时审查例外分支；这些分支仍需核各文件及通知。
- **WHATWG 组合**：`encoding_rs 0.8.44` 声明 `(Apache-2.0 OR MIT) AND BSD-3-Clause`，包内 `LICENSE-WHATWG` SHA-256 `838118388fe5c2e7f1dbbaeed13e1c7f3ebf88be91319c7c1d77c18e987d1a50`，`COPYRIGHT` SHA-256 `11789f45bb180841cd362a5eee6789c68ddb573a11105e30768c308a6add0190`。README 说明非测试、非 WHATWG 生成代码采用 Apache 或 MIT，生成内容存在 WHATWG 许可变化。候选路径是选择代码许可并保留适用 BSD 条款、版权及免责声明；生成表逐文件来源和各版 notice 仍待核。

## 图标：包内容与实际发行待分开核验

`gpui-kit-assets-0.8.1/Cargo.toml` 包级声明 Apache-2.0，包根本次列出的许可文件仅 `LICENSE-LUCIDE`，**包内未发现代码 Apache 许可全文**；需从固定上游取得并核验相应原文及通知。`LICENSE-LUCIDE` SHA-256 `b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57`：含 Lucide 的 ISC 版权/许可文字及列名 Feather 派生图标的 Cole Bemis MIT 文字；ISC 与 MIT 的原文均包含保留声明条件。

包内 `lucide.json` SHA-256 `cb54d70fa92ab7229cf299fdb663a5f3e2cc2532aa3ca97056a73a036b25f91e` 声明 Lucide 1.43.0、上游 tarball SHA-256 `d57793fa27a720cf487249940c8d68544c7a0d2ed2a046baad65012a902536ed`、1,818 图标；上游归档本次未取得和对照。README 称另含 12 个 GPUI Kit 图标，本次计数实际 SVG 为 1,830。各 SVG 在 `assets/icons/`，示例 `check.svg` SHA-256 `7f33acc9a77a61659531044525fc008edebe215bf4dcf1c789c8674ad3277db0`，`arrow-left.svg` SHA-256 `c5f4b88076108eb1a0d95336e1aa7e7bb1419a3a92af96f6247d88cd3456f933`；逐图上游比对与 12 个 GPUI Kit 图标的权利来源待核。

`build.rs` SHA-256 `04792023e99a88319c1224a4f393c6c31dd3cabd67535c1782c06986ac699a90` 扫描 SVG，生成逐项 `include_bytes!` 常量，并按 `default-icons.txt` 生成默认 `RustEmbed`；后者 SHA-256 `2a9d9c3cbd277a50abe030b8127b041ad83e5677cf53b67aa7d2e83e11badf41`，实际含 106 个互异、均存在的路径，与包 README 的 101 数量文字有差异。按原文名称匹配，默认清单含 20 个 Feather 列名：`arrow-down`、`arrow-left`、`arrow-right`、`arrow-up`、`calendar`、`check`、`chevron-down`、`chevron-left`、`chevron-right`、`chevron-up`、`external-link`、`info`、`loader`、`maximize`、`minimize`、`minus`、`moon`、`plus`、`search`、`square`。`src/native_assets.rs` SHA-256 `da95489d20d0aa1bb17a4ee72ddc074eef786e569e610d0eef06291b4fc6673d` 还提供完整 `AllAssets`。这些为源码路径与候选资源；实际引用、链接裁剪及发行图标清单须依据最终构件确认。候选通知方案应同时保留相关 Lucide ISC、Feather MIT 及自有图标适用来源和条款。

## 字体：实物、许可与加载路径

- Linux 图有 `cosmic-text 0.19.0`，其 `fonts/` 内存在 Fira Mono、Inter、Noto Sans 共 7 个 TTF。分别附 `FiraMono-LICENSE`、`Inter-LICENSE`、`NotoSans-LICENSE`，声明 SIL OFL 1.1，SHA-256 依次为 `587dd9548304fd421cd254f7550bd101c1250ffc95417f2f7f92d55b44ecbe53`、`3c8d13d97ea5eb62868833a377034c6be6a9833e768d32abec2a767a8101e4bc`、`5ec4347054089def6904da61d04f0360968f9ef36634b1fe007a5b6ec2f7aa96`。原文涉及随副本保留许可与版权、单独出售、保留字体名及修改/再分发；子集化、重命名及发布方式须按具体字体文件再核。测试源码读取 `InterVariable.ttf`、`FiraMono-Medium.ttf`，该观察尚未证明发行使用或排除其他载入途径。
- 四图含 `fontdb 0.23.0`，包内测试 `tests/fonts/Tuffy.ttf` SHA-256 `b97cd5005278b24aabb69b8b6ead98860955599558f6e8119483b575a5fdce98`，对应目录 `LICENSE.txt` SHA-256 `b84fdd2c3da5db56385cdbb639795e90aa3e035c53bc3591135f18df3331451f`，其文本为版权人声明的公有领域及替代授权；`tests/add_fonts.rs` 以 `include_bytes!` 引入测试字体。
- 四图含 `ttf-parser 0.25.1`，测试目录有 `demo.ttf`、`colr_1.ttf`、`colr_1_variable.ttf` 等；`colr_1_LICENSE` SHA-256 `58d1e17ffe5109a7ae296caafcadfdbe6a7d176f0bc4ab01e12a689b0499d8bd` 为 Apache 2.0 文本，`tests/tables/colr.rs` 引入两个 colr 文件。`demo.ttf` 及其他测试字体具体来源与逐文件许可仍待核。

上述测试目录和包内字体均为实际存在的源码包资源；是否进入候选或未来发行构件尚未验证。系统字体、下载字体、其他 crate 的字体及产品自身资源尚待形成逐文件、带 hash 的清单。

## 未覆盖项与发行前操作清单

1. 四图其他 crate 的所有原文、版权、NOTICE、`/` 旧式表达式、源文件头、生成代码、vendored 代码和跨平台 feature 组合尚未逐项审核；metadata 无缺失仅表明有包级声明。
2. 所有图标、字体、图片、shader、Unicode 数据以及构建生成或下载资产的来源、原文、修改和实际入包情况尚未穷尽；对比固定上游归档与包内容，确认自有或附加资源的独立许可。
3. 系统动态库、系统字体、C/C++ 工具链与运行库、Windows SDK、macOS framework、平台二进制、动态加载/vendored 组件须按实际构建及分发边界单列。
4. Node 运行时、pi SDK、npm 生产依赖、`node-pty` 及其二进制、插件、sidecar、构建工具和未来终端引擎均在这份 Cargo 候选图之外；按锁定版本、目标平台与最终分发内容独立审查。
5. 最终需按每平台 release features、实际构建单元、链接和发行物重新生成 SBOM，保存固定源码/归档、各适用许可证与 NOTICE、MPL covered source 及获取方式，并记录最终许可选择、改动和第三方资源清单。确认这些工件真实可取得后再做独立发行审查。

本次仅只读检查仓库与隔离 registry、统计清单和计算 hash；未执行构建、测试、GUI、认证、模型调用、网络下载或用户数据操作。
