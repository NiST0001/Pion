# GPUI P0：49 个包的逐项许可原文与 notice 核查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 范围与方法

本表覆盖 [`license-files.json`](../../../tests/fixtures/gpui-p0-probe/license-files.json) 中归档按许可/notice **文件名筛选**无候选的 49 个固定包版本；该标记的含义限于文件名，源码内可能有声明甚至许可原文。逐项重读隔离 Cargo registry 中对应 `.crate`，重新计算 SHA-256，49 项均与该文件记录的锁定 checksum 相符；静态扫描包内非二进制文件的版权关键词，进一步读取下文明确列出的源文件。关键词扫描有限，未证明其他文件或第三方内容无 notice。包校验值及准确版本见上述 JSON；`.crate` 获取地址为 `https://static.crates.io/crates/<name>/<name>-<version>.crate`，取得后应重新核 checksum。

平台列由四份保存的 [Linux](../../../tests/fixtures/gpui-p0-probe/licenses-linux.json)、[Windows](../../../tests/fixtures/gpui-p0-probe/licenses-windows.json)、[macOS x64](../../../tests/fixtures/gpui-p0-probe/licenses-macos-x64.json)、[macOS arm64](../../../tests/fixtures/gpui-p0-probe/licenses-macos-arm64.json) 联合图的 `targets` 投影：`L` = x86_64 Linux、`W` = x86_64 Windows、`X` = x86_64 macOS、`A` = arm64 macOS。四图均由 Linux host 解析，含 normal + build 边，host 构建工具和目标单元可能合并；出现于图中仅表明候选依赖，feature、源码分发、实际链接及最终发行另核。锁和清单身份见[重点审查](gpui-p0-license-review.md)。

“固定原文”指对应版本包内或其已关联固定提交可读取的许可文件；“通用原文”指官方发布的许可文本，须结合该版本的声明、真实版权行及具体文件使用。版权 notice、作者字段与许可原文分开记录，作者姓名不直接当版权人。固定提交对应、原文范围和此前比对边界沿用[缺失候选核查](gpui-p0-license-missing.md)、[补查](gpui-p0-license-followup.md)、[续查](gpui-p0-license-resolution.md)、[Linux 再追索](gpui-p0-license-linux-evidence2.md)；其中包含逐版本源码路径和固定提交链接。下表的“待核”还包括未完成的逐文件第三方来源、notice、修改及实际分发判定，均无发行法律结论。

## 新核出的文件级原文和差异

### AccessKit 的 Chromium 衍生文件

此前包级 MIT/Apache 原文仍需同时核文件级声明。本次包内关键词扫描发现以下源文件明确指向 `LICENSE.chromium`，并带 Chromium 版权头：

| 归档 | 文件及源码版权行 |
| --- | --- |
| `accesskit 0.24.1` | `src/lib.rs`，2018 The Chromium Authors |
| `accesskit_atspi_common 0.19.1` | `src/adapter.rs`、`src/node.rs`，2017 The Chromium Authors |
| `accesskit_consumer 0.38.0` | `src/iterators.rs`、`src/node.rs`，2018 The Chromium Authors |
| `accesskit_macos 0.26.3` | `src/node.rs`，2018 The Chromium Authors |
| `accesskit_windows 0.34.0` | `src/node.rs`，2018 The Chromium Authors |

`accesskit 0.24.1/src/geometry.rs` 另指向 kurbo 并载 `Copyright 2018 The kurbo Authors`，以及 AccessKit 2023 版权和 MIT/Apache 指向。这些源码版权行分别保留，勿用包 manifest 代替。

本次读取两个已关联上游固定提交的 `LICENSE.chromium`：[accesskit 0.24.1 对应 a55d3e1](https://raw.githubusercontent.com/AccessKit/accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969/LICENSE.chromium)、[其他五个 AccessKit 包对应 c88605b](https://raw.githubusercontent.com/AccessKit/accesskit/c88605b96d04431f9c3c792464a0f2f253480e94/LICENSE.chromium)，两文件 SHA-256 均为 `845022e0c1db1abb41a6ba4cd3c4b674ec290f3359d9d3c78ae558d4c0ed9308`。两文件字节哈希一致，包含 2015 The Chromium Authors 版权、三项 BSD 风格条件及免责声明；源文件头的不同年份需分别保存。此证据补齐引用的固定提交原文位置，具体文件权利链、所有衍生文件及产物范围仍待核。`accesskit_unix` 本次扫描未发现此文件名引用，仍须审阅其他来源，勿推断该包无第三方内容。

### lyon 测试资源中的 ISC 原文

`lyon_tessellation 1.0.23/src/earcut_tests.rs` 声明测试来自 Mapbox Earcut fixture，文件自含 ISC 许可段落，要求保留上述版权 notice，但该段落本身未给出版权人。文件与[固定提交 db98d26 的对应文件](https://raw.githubusercontent.com/nical/lyon/db98d26a1a90076a7a894262dcb51117eef643c8/crates/tessellation/src/earcut_tests.rs)逐字节一致，SHA-256 `619d31fea097c6fe6dc351e07edb6e59a5e9f85e304c30bd927e20b83f1e5e7c`；归档 `src/lib.rs` 以 `#[cfg(test)]` 引入。源码包包含该文件，实际 release 测试编译、入包和发行边界待核；Earcut 精确上游版本和版权 notice 待追索，勿将文件里的通用 ISC 条款当作已确认版权人。其余 lyon 固定声明与官方 Apache 原文的关联见[补查](gpui-p0-license-followup.md)。

## 49 个固定版本逐项结果

表中 `MIT+Apache`、`Zlib` 为本次前文已获取的原文分支，保留原始 manifest 表达式于 JSON；`通用` 表示原文可查但包/提交中相应全文未定位。旧式斜线表达保留，未在此推定选项。逐行没有标记为已完成发行审查。

| 包版本 | 图 | 原文与版权/notice 状态 |
| --- | --- | --- |
| `accesskit 0.24.1` | L W X A | 固定 MIT+Apache；`src/lib.rs` Chromium、`src/geometry.rs` kurbo 和 AccessKit 版权，Chromium 固定原文见上；逐文件待核。 |
| `accesskit_atspi_common 0.19.1` | L | 固定 MIT+Apache；两个 Chromium 衍生文件与固定 BSD 原文见上，其他 notice 待核。 |
| `accesskit_consumer 0.38.0` | L W X A | 固定 MIT+Apache；两个 Chromium 衍生文件与固定 BSD 原文见上，其他 notice 待核。 |
| `accesskit_macos 0.26.3` | X A | 固定 MIT+Apache；Chromium 衍生 `src/node.rs` 和原文见上，其他 notice 待核。 |
| `accesskit_unix 0.22.1` | L | 固定 MIT+Apache；包内 AccessKit 版权头，具体文件及第三方 notice 待核。 |
| `accesskit_windows 0.34.0` | W | 固定 MIT+Apache；Chromium 衍生 `src/node.rs` 和原文见上，其他 notice 待核。 |
| `block 0.1.6` | X A | 包声明 MIT；固定 tag 归档无许可文件名候选，通用 MIT 可查；该版本版权 notice 与具体原文待维护者确认。 |
| `block2 0.6.2` | X A | 固定提交声明 MIT 并指向通用原文；版本版权及逐文件 notice 待核。 |
| `dispatch2 0.3.1` | X A | 固定提交声明 Zlib/Apache/MIT 选项并指向通用原文；具体版权及第三方 notice 待核。 |
| `harfrust 0.5.2` | L | 固定 MIT 原文含 HarfBuzz developers 和 Yevhenii Reizner 版权；文件级来源与其他 notice 待核。 |
| `lyon 1.0.19` | L W X A | 固定 MIT 原文；固定 Apache 短声明指向官方全文并含 Nicolas Silva 版权；逐文件 notice 待核。 |
| `lyon_algorithms 1.0.22` | L W X A | 固定 MIT、Apache 声明及官方全文；算法文件外部来源与 notice 待核。 |
| `lyon_geom 1.0.20` | L W X A | 固定 MIT、Apache 声明及官方全文；逐文件 notice 待核。 |
| `lyon_path 1.0.19` | L W X A | 固定 MIT、Apache 声明及官方全文；逐文件 notice 待核。 |
| `lyon_tessellation 1.0.23` | L W X A | 固定 MIT、Apache 声明及官方全文；源码包测试文件另含 ISC，原始版权与来源待核，详见上节。 |
| `mac 0.1.1` | L W X A | 包与 tag 全部 12 个文件已比对，README `MIT/Apache-2.0`；通用原文可查，旧式表达及该版本版权 notice 待确认。 |
| `malloc_buf 0.0.6` | X A | 包声明 MIT；固定 tag 归档无许可文件名候选，通用 MIT 可查；版本版权 notice 和具体原文待确认。 |
| `objc-sys 0.3.5` | X A | 固定 MIT 原文可取；具体文件及其他 notice 待核。 |
| `objc2 0.5.3` | X A | 固定 MIT 原文可取；具体文件及其他 notice 待核。 |
| `objc2 0.6.5` | X A | 固定提交声明 MIT 并指向通用原文；版本版权及逐文件 notice 待核。 |
| `objc2-app-kit 0.2.2` | X A | 固定 MIT 原文可取；生成的 Apple SDK 衍生文件及 notice 须另核。 |
| `objc2-app-kit 0.3.2` | X A | 固定声明 Zlib/Apache/MIT、通用原文可取；框架生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-cloud-kit 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-data 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-foundation 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-graphics 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-image 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-services 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-text 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-core-video 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-encode 4.1.0` | X A | 固定提交声明 MIT 并指向通用原文；版本版权及逐文件 notice 待核。 |
| `objc2-metal 0.3.2` | X A | 固定声明 Zlib/Apache/MIT、通用原文可取；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-quartz-core 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-security 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `objc2-user-notifications 0.3.2` | X A | 同固定声明及通用原文；生成代码、Apple SDK 来源及版权 notice 待核。 |
| `pathfinder_geometry 0.5.1` | L | 源码头含 2019/2020 Pathfinder Project Developers 版权和 MIT/Apache 指向；通用文本可取，包 VCS 提交对应仓库和版本原文未定位。 |
| `pathfinder_simd 0.5.6` | L | 固定 MIT+Apache；源码头为 Pathfinder Project Developers，MIT 文件署名 Rust Project Developers，具体文件版权来源待核。 |
| `profiling 1.0.18` | L W X A | 固定 MIT+Apache；具体文件版权及 notice 待核。 |
| `profiling-procmacros 1.0.18` | L W X A | 固定 MIT+Apache；具体文件版权及 notice 待核。 |
| `pulp-wasm-simd-flag 0.1.1` | L W X A | 固定 MIT 原文；具体文件版权及 notice 待核。 |
| `rust-i18n-macro 4.2.4` | L W X A | 固定 MIT 原文；具体文件版权及 notice 待核。 |
| `rust-i18n-support 4.2.4` | L W X A | 固定 MIT 原文；具体文件版权及 notice 待核。 |
| `seahash 4.1.0` | L W X A | 包声明 MIT；固定 VCS 归档无许可文件名候选，通用 MIT 可查；版本版权 notice 和具体原文待确认。 |
| `spirv 0.4.0+sdk-1.4.341.0` | L | 固定 Apache 原文；生成的 SPIR-V 定义、源数据与具体版权待核。 |
| `svg_fmt 0.4.5` | L W X A | 固定 MIT 原文含 2019 Nicolas Silva 版权；包声明 `MIT/Apache-2.0`，旧式表达及 Apache 分支适用与 notice 待核。 |
| `taffy 0.15.1` | L W X A | 固定 MIT 原文列 Visly 和 Taffy Authors；具体文件及第三方 notice 待核。 |
| `zune-core 0.4.12` | W | 固定 Zlib 原文；MIT/Apache 通用文本可取，源码 2023 版权头未列版权人，完整版权和文件范围待核。 |
| `zune-inflate 0.2.54` | L W X A | 固定 Zlib 原文；MIT/Apache 通用文本可取；源码含 2023 未列人版权头，libdeflate 来源版本及 notice 待核。 |
| `zune-jpeg 0.4.21` | W | 固定 Zlib 原文；MIT/Apache 通用文本可取，源码有 2023 和 2025 未列人版权头；完整版权和文件范围待核。 |

## 尚待闭合的明确缺口

- `block`、`malloc_buf`、`seahash` 的对应版本 MIT 全文及版权 notice，`mac` 的版本具体版权和旧式表达，须追溯发布者或更直接的固定来源；通用模板仅供阅读。`pathfinder_geometry` 的原 VCS 仓库/提交仍未知，邻近 `pathfinder_simd` 原文保留为线索。
- lyon 的 Apache 官方全文已按固定声明链接取得，仍须保留声明及各文件版权；`svg_fmt` 的 Apache 分支适用和旧式表达待核。objc2 当前版本声明链接了官方模板，实际版权、notice 和 Apple SDK 生成内容须分别追溯。
- zune 的 Zlib 固定原文可取，源码版权头未列明版权人；`zune-inflate` 的 CRC 文件指向 libdeflate，多个版本表一致，具体来源版本仍未知，gzip feature 和发行边界另核，详见[Linux 再追索](gpui-p0-license-linux-evidence2.md)。上文 AccessKit Chromium 和 lyon ISC 衍生内容也需保留各自来源与版权证据。
- 本记录只逐项覆盖 49 个文件名候选及相关明确缺口；其他 Cargo 包、图标、字体、平台 SDK、Node、pi SDK、npm、PTY 和最终分发产物仍依[重点审查](gpui-p0-license-review.md)及[续查](gpui-p0-license-resolution.md)处理。特别是 GPUI Kit 12 个附加图标的原始来源仍待确认。G0 许可门保留待决。

本次为只读源码、固定公开原文、隔离缓存和静态哈希核查，新增本文；未执行类型检查、测试、构建、安装或 GUI，未认证或读取用户资料/凭据。未验证最终产物或作法律判断。
