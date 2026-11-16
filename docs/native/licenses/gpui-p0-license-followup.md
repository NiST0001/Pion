# GPUI P0：许可原文与图标来源补查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

本次只读补查 [49 个候选](gpui-p0-license-missing.md)的未确定项及[重点审查](gpui-p0-license-review.md)中的图标。包身份沿用两文的固定版本、归档 SHA-256 和源码比对记录；只补充本次实际取得或比对的证据。此文未完成全部源码、资源和发行合规审查，G0 许可门继续待决。上游许可文本存在、版本声明选择某许可、该选择覆盖具体文件，以及最终发行满足义务，各是独立判断。

## 原文取得与固定版本关联

- **`gpui-kit-assets 0.8.1` 代码 Apache 原文已找到**：[固定提交 `99576db` 的 `LICENSE-APACHE`](https://raw.githubusercontent.com/longbridge/gpui-kit/99576db58ec8103417c41a092e891b4022d24e7e/LICENSE-APACHE)，SHA-256 `d1b0449e5478c574ba4f686c2656df7fe77d66821a61f8b6ed3378a58ed9a811`，含 Longbridge 2024–2026 版权声明及 Apache 2.0 第 1–9 条。归档的 `.cargo_vcs_info.json` 指向该提交和 `crates/assets`；[固定提交的 assets manifest](https://raw.githubusercontent.com/longbridge/gpui-kit/99576db58ec8103417c41a092e891b4022d24e7e/crates/assets/Cargo.toml)与发布包 manifest 均声明 Apache-2.0，包 README 明确将此声明用于 crate 代码。该证据解决原文位置与包级代码声明的关联；具体文件、附带 notice 和资源权利仍须核查。
- **Apache 2.0 官方全文**：[Apache 官方文本](https://www.apache.org/licenses/LICENSE-2.0.txt)，本次读取 SHA-256 `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30`。对于 `lyon 1.0.19`、`lyon_path 1.0.19`、`lyon_algorithms 1.0.22`、`lyon_geom 1.0.20`、`lyon_tessellation 1.0.23`，此前对应固定提交的短声明明确指向 Apache 2.0 官方地址并带 Nicolas Silva 版权；官方全文现可取得，固定版本原声明也须保留。各 crate 的 Apache 选项及文件级第三方来源和 notice 仍按实际发行核查。
- **objc2 系列官方许可文本与固定声明**：[OSI MIT 原文](https://opensource.org/license/mit)、[zlib 官方许可页面](https://zlib.net/zlib_license.html)和上列 Apache 原文均可取得。[`block2 0.6.2`](https://raw.githubusercontent.com/madsmtm/objc2/b4167b582b2f75f9a1be75495c41b765344fd03c/LICENSE.md)、[`objc2 0.6.5`](https://raw.githubusercontent.com/madsmtm/objc2/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md)、[`objc2-encode 4.1.0`](https://raw.githubusercontent.com/madsmtm/objc2/8d214f5477365ffcbcbb7de058c86ed9a518efb7/LICENSE.md)的固定提交说明列各自 MIT；[`dispatch2 0.3.1`](https://raw.githubusercontent.com/madsmtm/objc2/8852b424193ca41602281b3d7540d7c8ed51e49a/LICENSE.md)和[下述 framework crates](https://raw.githubusercontent.com/madsmtm/objc2/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md)的固定说明列 Zlib、Apache-2.0 或 MIT 选项并链接官方原文。五份说明的 SHA-256 均为 `7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54`。这补齐通用许可原文的公开位置，固定版本逐文件版权、notice 和三方来源仍未知；官方模板中示例版权人不得替代真实版权人。上游也明确提示 Apple SDK 派生及 Xcode 许可问题，须独立审查。
- 上项 framework crates 均为 `0.3.2`：`objc2-app-kit`、`objc2-cloud-kit`、`objc2-core-data`、`objc2-core-foundation`、`objc2-core-graphics`、`objc2-core-image`、`objc2-core-services`、`objc2-core-text`、`objc2-core-video`、`objc2-metal`、`objc2-quartz-core`、`objc2-security`、`objc2-user-notifications`。按各包和具体生成文件核验来源及适用性，实际平台构建、链接和发行边界单独确认。

## 固定版本仍待确认

| 版本 | 现有线索及余项 |
| --- | --- |
| `block 0.1.6`、`malloc_buf 0.0.6`、`seahash 4.1.0` | 包 manifest 均声明 MIT，[此前记录](gpui-p0-license-missing.md)提供固定版本单文件对应及未找到原文的范围。上列 OSI 模板可供读取；适用于各版本的版权 notice、具体文件权利和完整来源仍待确认。 |
| `mac 0.1.1` | 包 manifest 写 `MIT/Apache-2.0`，README 写 `MIT/Apache-2.0, like rust itself`；两个官方原文现可查。旧式斜线的具体含义、适用许可和版权仍待作者/版本来源证据。 |
| `svg_fmt 0.4.5` | [固定提交 MIT 原文](https://raw.githubusercontent.com/nical/rust_debug/93f414cd572b5c2781df93dbdc068ed13443d05a/LICENSE)已由此前记录取得；manifest 写 `MIT/Apache-2.0`。本次请求该提交的 `LICENSE-APACHE` 得到 404；官方 Apache 原文存在，旧式表达含义、此版本该选项的文件级适用性和 notice 仍待确认。 |
| `zune-core 0.4.12`、`zune-inflate 0.2.54`、`zune-jpeg 0.4.21` | 三包 manifest 写 `MIT OR Apache-2.0 OR Zlib`，先前已取得各固定提交 Zlib 原文。三个提交的根 `LICENSE-MIT` 和 `zune-core` 提交的根 `LICENSE-APACHE` 本次请求均为 404；官方 MIT/Apache 文本存在。`zune-core` 的[固定提交 `LICENSE.md`](https://raw.githubusercontent.com/etemesi254/zune-image/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE.md)仅提 MIT/Apache，包内源码头另提三种许可；须核不同声明覆盖的文件及版权/notice，勿将通用原文当成已证明的完整版本 notice。 |
| `pathfinder_geometry 0.5.1` | 包 VCS 记载 `a5e98fac00f433fe2ff4b2135383d82491b8bfc5`，未记载路径。本次尝试该提交的 [servo/pathfinder 归档](https://api.github.com/repos/servo/pathfinder/tarball/a5e98fac00f433fe2ff4b2135383d82491b8bfc5)返回 404；原项目位置、该提交源码及固定版本对应仍未知。邻近 `pathfinder_simd` 版本许可仅作调查线索。 |

对上表中的 404，其含义限于本次请求的精确地址；其他位置和权利来源仍需继续寻找。此前已找到固定原文的 AccessKit、harfrust、lyon、旧版 objc、pathfinder_simd、profiling、pulp、rust-i18n、spirv 和 taffy，继续按[原记录](gpui-p0-license-missing.md)保留范围、生成内容及文件级审查余项。

## Lucide 固定归档与 GPUI Kit 资源比对

`gpui-kit-assets 0.8.1` `.crate` SHA-256 本次复核为 `c214017b45e5654665f18faa551f58a2c2c8d25efe6632b1a443ba8edf365e96`，与[重点审查](gpui-p0-license-review.md)一致。包内 `lucide.json` 固定 [Lucide 1.43.0 归档](https://api.github.com/repos/lucide-icons/lucide/tarball/1.43.0)及 SHA-256 `d57793fa27a720cf487249940c8d68544c7a0d2ed2a046baad65012a902536ed`；本次 HTTPS 只读取得归档，实际哈希一致，归档路径标识为 `lucide-icons-lucide-ba95e4c`。上游 tag 链接与归档摘要一起记录，后续取得时继续核摘要。

在内存中直接比较两个归档：Lucide 的 `icons/` 顶层 **1,818 个 SVG 全部存在于 crate，逐文件字节相等**，无缺失或差异；上游根 `LICENSE` 与 crate 的 `LICENSE-LUCIDE` 字节相等，SHA-256 `b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57`。该原文载 Lucide ISC 和列名 Feather 派生图标的 Cole Bemis MIT 声明；精确名单以该文件为准。固定提交的 [sync-lucide.ts](https://github.com/longbridge/gpui-kit/blob/99576db58ec8103417c41a092e891b4022d24e7e/script/sync-lucide.ts)也记录固定摘要、逐图同步和保留其他图标的方法；本次直接比对独立于执行该脚本。

crate 中其余 12 个文件是 `close.svg`、`dash.svg`、`github.svg`、`inspector.svg`、`resize-corner.svg`、`sort-ascending.svg`、`sort-descending.svg`、`star-fill.svg`、`window-close.svg`、`window-maximize.svg`、`window-minimize.svg`、`window-restore.svg`。这 12 个均与 [GPUI Kit 固定提交的对应资源](https://github.com/longbridge/gpui-kit/tree/99576db58ec8103417c41a092e891b4022d24e7e/crates/assets/assets/icons)逐字节相等，也均列在包的 `default-icons.txt`；包 README 称其为 12 个保留的 GPUI Kit 图标，固定同步脚本说明会保留自定义及退役名称。此证据确定包与该项目版本之间的来源，具体原始作者、历史派生和逐图许可仍待追溯，尤其 `github.svg` 还须核查第三方图形及商标规则，切勿仅凭文件名推定独立授权。

默认清单 106 个路径与 README 所称 101 个存在差异；106 个包含上述 12 个，也包含此前记录的 20 个 Feather 列名。`build.rs`/`AllAssets` 是潜在嵌入路径，实际 release 的 feature、引用、链接裁剪和产物资源清单仍待核；1,818 个源文件一致并未证明每个 SVG 的完整独立权利链或最终全部分发。

## 发行前操作

1. 固定并保存每个平台实际发布依赖、完整上游源码与哈希、具体原文、版权、NOTICE、选择分支、修改及对应资源清单；按文件核对第三方、生成内容、Apple SDK、字体和 Unicode 数据。向维护者追问缺失版本 notice、旧式表达与 12 个附加图标来源。
2. 依据 release features、构建单元、实际链接和发行物复核图标与字体；按入包文件保留 Lucide ISC、适用 Feather MIT、其他第三方权利和 notices。单独审查商标及资产修改。
3. 根据实际分发方式审查 MPL covered source、获取方式和许可证要求；核对 Unicode/WHATWG 组合、GPL 选项和其他文件级条件。最终选择和法律审查由发行负责人记录。
4. 将 Node、pi SDK、npm 生产依赖、`node-pty`、平台 SDK/库、构建及生成资源和已选 `alacritty_terminal` 的固定版本与传递图纳入独立审查；本次候选 Cargo 图之外的内容仍未知。最终按平台重生成 SBOM 并核对实际产物。

本次仅静态读取仓库、隔离 registry 和公开来源，内存中核对归档及哈希；新增本记录。未执行构建、测试、类型检查、GUI、认证、模型调用或用户数据操作，未安装或发行。
