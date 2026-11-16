# GPUI P0：终端联合图新增依赖许可原文核查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 结论和边界

以已保存的 GPUI-only 和 GPUI + `alacritty_terminal` 四目标 normal/build 图之差为范围，核查 **9 个新增名称/版本**，并对被替换的 `unicode-script 0.5.8` 做对照。已从经锁文件 SHA-256 验证的 registry `.crate` 直接读取许可文件及相关源文件，记录版权、例外与通知；四目标差异覆盖 Linux x86_64、Windows x86_64、macOS arm64/x86_64。**发现需处理的文件级条款和来源缺口，尚无发行许可签收。** 共同图中其余包、资源及最终发行物均未由本报告审核；G0 完整许可门继续待完成。

本报告是工程证据和待办，法律判断、最终许可证选择、链接及分发义务须结合实际产品另行审查。`OR` 表示包级可选声明；文件级特别声明和第三方内容须另看，禁止用包级字段覆盖其原文。

## 身份、比对方法

- 输入为 [`licenses-summary.json`](../../../tests/fixtures/gpui-p0-terminal-probe/licenses-summary.json)，SHA-256 `10eeefcc17256d1f89e2592051101709833efb45727f14826b01111adc1fe6de`；原 GPUI 锁 SHA-256 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。summary 的旧联合锁 `36235e752a9e47bcaae942e0f28a2ccab6344bcc4835f5c896cfb21b60b0a0ac` 保存在隔离探针 `project/Cargo.lock`；仓库当前联合锁为 `2c463016ff215f8542c41756aee210c9ad1d70cdbb09af79578d66bc9c2adcbb`。逐项解析两个联合锁，唯一变化是探针根包依赖数组增加既有 `serde_json`；所有第三方锁条目相同。此前 normal/build 图仍以旧锁及其保存的树为证据，当前 dev 边和最终发布特性另查。
- 已重新校验 summary 所列四份原树、四份 metadata、四份 GPUI-only 清单文件的 SHA-256，均与 summary 相符。新增集合沿 summary 对应目标的 name/version 差集；共同节点的 feature、实际编译单元、链接、分发及其文件级变化未重新审计。
- registry 为隔离目录 `/tmp/pion-gpui-p0.c2w4nWKX/terminal-probe/cargo/registry/`。以下每个归档完整 SHA-256 与相应旧/当前 Cargo.lock 的 crates.io source、checksum 核对相符；旧版 `unicode-script` 核原 GPUI 锁。归档经 tar 直接读取，逐项散列所列许可/版权原文，并与该隔离 registry 解压文件逐字节哈希对照相符；`cursor-icon/src/lib.rs` 等文件直接读取自归档。临时目录可能消失；表内包名链接指向相应公开固定版本归档，哈希用于再验。
- 查阅包根实际许可文本、版权文件和下述文件级声明；扫描归档常规文件名及文本中的 copyright、SPDX 和许可线索。命名匹配和关键词扫描用于定位，仍需对生成数据、测试录屏和潜在第三方材料作来源核验。9 个新增归档没有独立 `NOTICE` 命名文件；这项观察涵盖归档文件名，正文中明确存在的 W3C NOTICE 另列下文。

## 目标差集与归档校验

`L` = `x86_64-unknown-linux-gnu`，`W` = `x86_64-pc-windows-msvc`，`A` = `aarch64-apple-darwin`，`X` = `x86_64-apple-darwin`。这是 Linux host 保存的目标图，含 host/build 节点；节点出现与实际发布成分分别核验。

| 精确包与版本 | 新增于 | 包级 license 原文 | `.crate` SHA-256 |
| --- | --- | --- | --- |
| [alacritty_terminal 0.26.0](https://static.crates.io/crates/alacritty_terminal/alacritty_terminal-0.26.0.crate) | L W A X | `Apache-2.0` | `bda177466b9524d59f1b12f0dd30b68696788e9992a7e959021c4a0ed96fcf59` |
| [cursor-icon 1.2.0](https://static.crates.io/crates/cursor-icon/cursor-icon-1.2.0.crate) | L W A X | `MIT OR Apache-2.0 OR Zlib` | `f27ae1dd37df86211c42e150270f82743308803d90a6f6e6651cd730d5e1732f` |
| [home 0.5.12](https://static.crates.io/crates/home/home-0.5.12.crate) | L W A X | `MIT OR Apache-2.0` | `cc627f471c528ff0c4a49e1d5e60450c8f6461dd6d10ba9dcd3a61d3dff7728d` |
| [miow 0.6.1](https://static.crates.io/crates/miow/miow-0.6.1.crate) | W | `MIT OR Apache-2.0` | `536bfad37a309d62069485248eeaba1e8d9853aaf951caaeaed0585a95346f08` |
| [rustix-openpty 0.2.0](https://static.crates.io/crates/rustix-openpty/rustix-openpty-0.2.0.crate) | L A X | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | `1de16c7c59892b870a6336f185dc10943517f1327447096bbb7bb32cd85e2393` |
| [signal-hook 0.4.6](https://static.crates.io/crates/signal-hook/signal-hook-0.4.6.crate) | L A X | `MIT OR Apache-2.0` | `49f7447afd772ca79ad17ae0a3972a6b0df0cb4b80990fd82707593e9e012a74` |
| [unicode-script 0.5.9](https://static.crates.io/crates/unicode-script/unicode-script-0.5.9.crate) | L W A X | `MIT OR Apache-2.0` | `aa04c955db05429d464c74d495c1ee677e1866e783a4c3747f9c0cef7756cabf` |
| [vte 0.15.0](https://static.crates.io/crates/vte/vte-0.15.0.crate) | L W A X | `Apache-2.0 OR MIT` | `a5924018406ce0063cd67f8e008104968b74b563ee1b85dde3ed1f7cb87d3dbd` |
| [windows-sys 0.59.0](https://static.crates.io/crates/windows-sys/windows-sys-0.59.0.crate) | W | `MIT OR Apache-2.0` | `1e38bc4d79ed67fd075bcc251a1c39b32a1776bbe92e5bef1f0bf1f8c531853b` |

四目标各新增七个名称/版本，均移出 `unicode-script 0.5.8`；其归档 SHA-256 `383ad40bb927465ec0ce7720e033cb4ca06912855fc35db31b5755d0de75b1ee`。Windows 的 `windows-sys 0.59.0` 与原有 `0.61.2` 并存；本报告只核查前者。此差集包含独立重解析造成的版本变化，归因须结合依赖边。

## 实际原文与版权

路径均相对于上表固定版本 `.crate` 根目录；散列是文件原始字节 SHA-256。Apache 和 MIT 原文按各包分别识别，避免将通用模板替代含作者版权的实际文件。

| 包 | 已读取原文路径及 SHA-256 | 原文中的版权或注意事项 |
| --- | --- | --- |
| `alacritty_terminal` | `LICENSE-APACHE` `8884289e3969c089cd556c53fa1d3f51d86b29e52a8c1d660a55ce8292986910` | Apache 2.0，附录实际写有 `Copyright 2020 The Alacritty Project`。`README.md` 声明 Apache 2.0。 |
| `cursor-icon` | `LICENSE-APACHE` `b59affd015e517ed998dd735757f9a3693643cd389609947ed54074234a10784`；`LICENSE-MIT` `c138726a726ac37bae09d0f8a48e74e8e3aa8a8952fcd10fae0fb224cc1c05f1`；`LICENSE-ZLIB` `01e533bd94e8f1c32b2c2531e2c398de7d35d7804add3d574b4e1fe581d53537` | 三份均指明 2023 Kirill Chibisov；源码含独立 W3C 许可与两项版权声明，见下节。Zlib 原文要求保留来源说明且标识修改。 |
| `home` | `LICENSE-APACHE` `8ada45cd9f843acf64e4722ae262c622a2b3b3007c7310ef36ac1061a30f6adb`；`LICENSE-MIT` `23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3` | MIT 正文引用“above copyright notice”，文件自身无版权人一行；Apache 附录仍为 `[yyyy] [name of copyright owner]` 占位符。manifest 的作者是 Brian Anderson，作者字段不足以确认全部版权人。须追溯固定上游版权声明。 |
| `miow` | `LICENSE-APACHE` `7cfd738c53d61c79f07e348f622bf7707c9084237054d37fbe07788a75f5881c`；`LICENSE-MIT` `29c9533fc9a32ee529e928bcb12308f0745d237fdea80d83c0258f23243d65d1` | MIT 写有 `Copyright (c) 2014 Alex Crichton`；Apache 附录为占位符。 |
| `rustix-openpty` | `COPYRIGHT` `27292f8969032a60051bbb7501e6114428b8f4a566f2e9b6bb7dc771afc9352b`；`LICENSE-APACHE` `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2`；`LICENSE-Apache-2.0_WITH_LLVM-exception` `268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5`；`LICENSE-MIT` `23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3` | `COPYRIGHT` 明示版权由贡献者保留，部分文件源自 Rust libstd；MIT 文件本身无具名版权行，保留该 COPYRIGHT 及各文件来源。LLVM exception 涉及符合条件的编译嵌入及 GPLv2 组合，适用范围须依原文确认。 |
| `signal-hook` | `LICENSE-APACHE` `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2`；`LICENSE-MIT` `503558bfefe66ca15e4e3f7955b3cb0ec87fd52f29bf24b336af7bd00e946d5c` | MIT 写有 `Copyright (c) 2017 tokio-jsonrpc developers`；该原文应原样保留，版权来源的完整性待上游核实。 |
| `unicode-script` 0.5.8、0.5.9 | 两版 `LICENSE-APACHE` 同为 `7cbb56d1b5d83d735056b363ab20958524120afafc4ad8206e6be98cdec5d737`；`LICENSE-MIT` 同为 `7ad3ea8ca3caf894db98c3f31d5d4949173ffa93c883ef19a9e529ad48960f8c` | Apache 附录写有 `Copyright 2021 The Unicode-rs Developers`；MIT 写有 `Copyright (c) 2019 Manish Goregaokar`。生成表另有 Rust 版权和 Unicode 数据来源，见下节。 |
| `vte` | `LICENSE-APACHE` `62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a`；`LICENSE-MIT` `e4c9b06fa850cb9b540a5e400e9f6394cf15efcf4098144de477d1d3dae10150` | MIT 写有 `Copyright (c) 2016 Joe Wilm`；`src/ansi.rs` 单独标注 Apache-2.0，见下节。 |
| `windows-sys` | `license-apache-2.0` `c16f8dcf1a368b83be78d826ea23de4079fe1b4469a0ab9ee20563f37ff3d44b`；`license-mit` `c2cfccb812fe482101a8f04597dfc5a9991a6b2748266c47ac91b6a5aae15383` | 两份均写有 `Copyright (c) Microsoft Corporation.`；Windows SDK、系统 DLL 和其他 `windows-*` 包须分开盘点。 |

Apache 2.0 原文第 4 条涉及分发时提供许可证、标记修改、保留相关源形式版权/专利/商标/归属声明；上游包含 NOTICE 时还须处理相关归属。MIT 原文要求在副本或实质部分保留版权与许可通知。以上是候选分发工作项，具体适用性沿原文和实际文件确认。

## 文件级发现与未闭合事项

1. **`cursor-icon` 的 W3C 条款独立于包级三选一。** `src/lib.rs` SHA-256 `2f649887b91d2ea059fcf64ef8512a16c0bde72e38ff0aeb14df0f119a9885cb` 第 34–101 行说明 `CursorIcon` 枚举变体与文档取自 CSS Basic User Interface Module Level 3；写有 `Copyright © 2018 W3C® (MIT, ERCIM, Keio, Beihang)`，并完整嵌入 W3C license 与 `Copyright © 2023 World Wide Web Consortium, (Massachusetts Institute of Technology, European Research Consortium for Informatics and Mathematics, Keio University, Beihang)` short notice。其原文要求在向用户可见位置提供完整 NOTICE、保留既有知识产权免责声明/通知/条款，并按文本要求标识修改。发行前须按实际使用保留原文、short notice 和修改标识，核对具体适用范围。
2. **`vte` 的文件级单独许可。** `src/ansi.rs` SHA-256 `2ce81d9282575b0f79d7a127463c177d966d1da13eea32d5ecbc0dc35f392b13` 开头明确 `SPDX-License-Identifier: Apache-2.0`，并说明来自 Apache 2.0 的 `alacritty_terminal`。包级 `Apache-2.0 OR MIT` 声明需与该文件分别处理；须按实际 feature/入包核实并准备 Apache 2.0 文本与适用归属，单选 MIT 的全包结论待澄清。
3. **Unicode 生成数据。** `unicode-script 0.5.9/src/tables.rs` SHA-256 `f1a4a2499377a0e41bd7da2a1cc5bf67fd068966ee99b4e0f9a937e72d0297b0` 含 `Copyright 2012-2018 The Rust Project Developers` 和 MIT/Apache 双选头，注明由 `scripts/unicode.py` 生成；脚本 SHA-256 `00950a315ea3fb4aa01dc400d39810227b4341e250acd4d5f06b2fd8e1ec8728` 声明使用 `PropertyValueAliases.txt`、`ScriptExtensions.txt`、`Scripts.txt`，脚本自身为 `Copyright 2011-2015 The Rust Project Developers`。脚本和表引用顶层 `COPYRIGHT`，两版归档均无该文件。两版许可文件字节相同，脚本与生成表发生变化；0.5.9 表声明 Unicode 18.0.0。实际输入的固定 Unicode 来源、版本及数据适用通知须另核，现有包级 MIT/Apache 声明不足以关闭这项数据来源审查。
4. **版权归属未完全落地。** `home` 的 MIT 正文缺具体版权行；`rustix-openpty` 需连同贡献者版权与 libstd 来源处理；`signal-hook` 许可中的 tokio-jsonrpc 归属沿原文保存并追查。归档 manifest 的 authors 只记录作者字段，暂作线索。
5. **归档其他材料。** `alacritty_terminal` 包含 45 个 `tests/ref/**/alacritty.recording` 和 136 个 JSON；部分录屏含 Apache 源代码文字。其上游来源、素材与最终分发关系尚待核验；`vte` 的状态机参考及生成/测试材料也须沿实际使用追踪。未检查所有文件的实质来源，亦未核实归档外依赖。

## 后续发行与 P0 门

- 固定上游并保存原始归档、上述实际许可证原文、W3C 完整 notice、版权及修改记录；追查缺失的 `home` 版权、Rust `COPYRIGHT`、Unicode 数据、`signal-hook` 归属、libstd 来源及录屏素材。按最终所选许可分支和文件级条件形成逐平台第三方通知，并由负责人复核。
- GPUI-only 及联合图**共同的其他包均超出本次核查范围**，包括现有 MPL、GPL 可选分支、Unicode、字体、图标及其他历史待办；此前的有限证据参见 [重点审查](gpui-p0-license-review.md)和[终端图声明盘点](gpui-p0-terminal-license-evidence.md)，逐项实际状态以各文为准。最终 release features、构建工具、系统库、Node/PTY、npm、资源及各平台实际构件仍需完整 SBOM、源码/许可和分发核查。
- 本次仅执行隔离 registry 和仓库的只读哈希、归档/源码检查与静态对照，新增本报告；未运行构建、测试、安装、GUI、认证或模型，未访问用户数据/凭据，也未联网。原探针曾执行的验证与本次检查分开记录。
