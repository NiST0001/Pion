# GPUI P0：固定许可与额外图标来源续查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 范围与方法

本记录续查[缺失候选](gpui-p0-license-missing.md)及[补查](gpui-p0-license-followup.md)的未决项。此前文件提供包归档 checksum、VCS 信息、官方许可原文和具体未决边界；本次增量包括固定提交完整归档的文件名检查、12 个图标的项目内历史及部分图形匹配。前述记录中已找到固定原文的包仍保留逐文件版权、第三方内容与 NOTICE 审查余项。G0 继续待决；本文只记录证据，发行义务和法律审查由发行负责人处理。

只读使用隔离 registry 中的固定 `.crate`，与 HTTPS 固定提交原始文件、归档及 GitHub 文件历史 Atom 交叉检查；远程归档在内存中读取。GitHub API 返回 403，文件历史改查公开 Atom 与固定提交 patch。归档文件名筛选针对 `license`、`licence`、`copying`、`notice`、`copyright` 前缀，未声称穷尽全部正文或权利。已读取得的固定提交内容、声明、版权 notice 和适用于实际文件的许可应分别记录；作者、提交者和版权人各自含义不同。

## 包与版本的新增证据

| 固定版本 | 本次核查和仍缺项 |
| --- | --- |
| `block 0.1.6` | [tag 对应提交 `47178790cfc9d4a8b092051d8b413b78bd31254a` 归档](https://codeload.github.com/SSheldon/rust-block/tar.gz/47178790cfc9d4a8b092051d8b413b78bd31254a)文件名筛选无命中；归档 SHA-256 `41307468f6ea30759b6397441af749aa23666863c894a6cfbd996cda0e4056d3`。此前已核包内 `src/lib.rs` 与该提交一致。包声明 MIT，版本对应的完整版权 notice 与原文仍待确认。 |
| `malloc_buf 0.0.6` | [tag 对应提交 `a7811e5f4c6f9685dd57ad9bfe34e9bf6b0ba4f9` 归档](https://codeload.github.com/SSheldon/malloc_buf/tar.gz/a7811e5f4c6f9685dd57ad9bfe34e9bf6b0ba4f9)同样无筛选命中；归档 SHA-256 `9149a293334084c8adda5a139f3b882d0a564f6953d1b2ea5216a10974b21352`。此前包内 `src/lib.rs` 与该提交一致；MIT 对应版本版权 notice 与原文仍待确认。 |
| `mac 0.1.1` | [tag 对应提交 `66afc663b68a65633ea165c742b5a9c6734581c2` 归档](https://codeload.github.com/reem/rust-mac/tar.gz/66afc663b68a65633ea165c742b5a9c6734581c2)无筛选命中；归档 SHA-256 `83699c5c4760d37e0e6fbe2f3e02b807cafa81a678a0323c33e5770f79a6e04b`。包 README 称 Jonathan Reem 为主要作者及维护者，并写 `MIT/Apache-2.0, like rust itself`；这提供作者线索，仍需核旧式表达、适用原文与具体版权 notice。 |
| `seahash 4.1.0` | [包 VCS 提交 `94b632aeac099031c373599313d5b5f0acbbaec0` 的 GitLab 归档](https://gitlab.redox-os.org/redox-os/seahash/-/archive/94b632aeac099031c373599313d5b5f0acbbaec0/seahash-94b632aeac099031c373599313d5b5f0acbbaec0.tar.gz)无筛选命中，归档 SHA-256 `c94a735407fa35d3b4c999c910f4a0532a7f00b405b38c78ce2eebc42aee47b7`。包的原始 manifest 列 ticki 和 Tom Almeida 为作者、声明 MIT；此前源码单文件比对一致，具体版本版权 notice 与原文仍待确认。 |
| `pathfinder_geometry 0.5.1` | 包内 `.cargo_vcs_info.json` 指向 `a5e98fac00f433fe2ff4b2135383d82491b8bfc5`，未给仓库子路径；原始 manifest 声明仓库 servo/pathfinder。此次对该仓库和 pcwalton/pathfinder 对应提交页面及后者 `geometry/src/lib.rs` 的请求均为 404；公开 GitHub commit 搜索此完整 SHA 返回零项，搜索索引的覆盖范围未知。包 `src/lib.rs` 有 2019 Pathfinder Project Developers 版权头，并明确 MIT 或 Apache 2.0 任选及链接；完整对应上游提交、该版本许可文件和其他文件权利仍待追溯。 |
| `zune-core 0.4.12`、`zune-inflate 0.2.54`、`zune-jpeg 0.4.21` | 对各自 VCS 固定提交 [f8fbb12](https://codeload.github.com/etemesi254/zune-image/tar.gz/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f)、[69502ce](https://codeload.github.com/etemesi254/zune-image/tar.gz/69502ce83fdfecdd0beefd677e2abb3781b29d98)、[fa2c767](https://codeload.github.com/etemesi254/zune-image/tar.gz/fa2c767a01d7d9373911d0bf63e0588553d67e0e) 的整个归档做上述文件名筛选，均仅命中根 `LICENSE-ZLIB` 和 `LICENSE.md`。各包 manifest 声明 `MIT OR Apache-2.0 OR Zlib`，固定提交 Zlib 原文和通用 MIT/Apache 原文已在前文记录；三版本完整版权及第三方 notice 仍需核查。`zune-inflate` 包 README 说实现大量基于 libdeflate，`src/crc/crc_tables.rs` 说表取自 Eric Biggers 的 libdeflate；[对应固定版本文件](https://raw.githubusercontent.com/etemesi254/zune-image/69502ce83fdfecdd0beefd677e2abb3781b29d98/zune-inflate/src/crc/crc_tables.rs)和 README 应保留。该线索尚未定位被采用的 libdeflate 版本、具体文件及适用 notice。 |
| `svg_fmt 0.4.5` | 延续前文：固定提交 MIT 原文存在，manifest 的 `MIT/Apache-2.0`、Apache 选项的版本来源和具体文件 notice 仍需确认。 |
| `block2 0.6.2`、`objc2 0.6.5`、`objc2-encode 4.1.0`、`dispatch2 0.3.1` 及 13 个 `objc2-* 0.3.2` framework 包 | [补查](gpui-p0-license-followup.md)已列每组固定声明及官方原文；固定版本逐文件版权与 notice、Apple SDK 生成内容及实际平台边界仍待核。通用原文中的示例版权人仅作示例。 |

前三行的 tag 与单文件比对提供版本关联线索；这些包无包内 VCS 收据，其他文件与权利链还须核对。完整提交归档的筛选结果只针对读取到的归档及文件名。官方 MIT/Apache/Zlib 通用文本可辅助读取，须保留具体版本的声明及真实版权，避免用其他版本版权代填。

## 12 个额外图标：包内版本与项目历史

`gpui-kit-assets 0.8.1` 的 `.cargo_vcs_info.json` 指向 GPUI Kit 提交 [`99576db58ec8103417c41a092e891b4022d24e7e`](https://github.com/longbridge/gpui-kit/tree/99576db58ec8103417c41a092e891b4022d24e7e/crates/assets/assets/icons)，前文已核这 12 文件与该提交逐字节一致。本次查询固定版本之前每个文件的 Atom 历史及对应 patch，并读取相应固定提交 SVG 与包内字节比较。[`7de69d1dd134c2ddcf3ca9fa46e7c0b9317ccd45` 的 patch](https://github.com/longbridge/gpui-kit/commit/7de69d1dd134c2ddcf3ca9fa46e7c0b9317ccd45.patch)显示其中 11 个由 `assets/icons/` 以 100% rename 移至 `crates/assets/assets/icons/`；`star-fill.svg` 后来直接添加至新目录。

下表中的“首次出现”限定为本次所查 GPUI Kit 路径公开历史及 patch，未推定图形的最早创作者、外部导入路径或许可。每个提交前加 `https://github.com/longbridge/gpui-kit/commit/` 可读其 patch，固定 SVG 可在 `https://raw.githubusercontent.com/longbridge/gpui-kit/<提交>/<路径>` 读取。

| 图标 | 项目内首次出现提交与后续版本证据 |
| --- | --- |
| `close.svg` | [`8440df938ae445f13e74255448a3c88b0416ef3f`](https://github.com/longbridge/gpui-kit/commit/8440df938ae445f13e74255448a3c88b0416ef3f) 加入 `assets/icons/close.svg`；包字节与首次版本不同，与后续 [`0e3736e31256f8dcd6985ffbb526acec80f22f89`](https://github.com/longbridge/gpui-kit/commit/0e3736e31256f8dcd6985ffbb526acec80f22f89) 版本一致。 |
| `dash.svg` | 同 `8440df938ae445f13e74255448a3c88b0416ef3f`；首次版本与包逐字节一致。 |
| `github.svg` | [`f496c241d71efda4a5975c88efd94c59ed7c81ae`](https://github.com/longbridge/gpui-kit/commit/f496c241d71efda4a5975c88efd94c59ed7c81ae)；首次版本与包逐字节一致。原始外部图形权利和 GitHub 商标规则仍待核。 |
| `inspector.svg` | [`1c11b5fb554488744f2bb298440c469e260b3b32`](https://github.com/longbridge/gpui-kit/commit/1c11b5fb554488744f2bb298440c469e260b3b32)；首次版本与包逐字节一致。下文另有 Lucide 图形对应证据。 |
| `resize-corner.svg` | [`5874c6974f330fb12b1272f89f4b2d75c6aae077`](https://github.com/longbridge/gpui-kit/commit/5874c6974f330fb12b1272f89f4b2d75c6aae077)；首次版本与包逐字节一致。原始设计来源仍待核。 |
| `sort-ascending.svg`、`sort-descending.svg` | [`15e9804f0864be9ac236b52ca46b17c179c3b832`](https://github.com/longbridge/gpui-kit/commit/15e9804f0864be9ac236b52ca46b17c179c3b832) 首次出现；两个首次版本与包字节均不同，各自与 [`e658aeee96bf4c004f41e31440ac86ad125ef77b`](https://github.com/longbridge/gpui-kit/commit/e658aeee96bf4c004f41e31440ac86ad125ef77b) 的版本一致。下文有 Lucide 图形对应证据。 |
| `star-fill.svg` | [`52424615538e6cce0a5d29b671f03966b4e18874`](https://github.com/longbridge/gpui-kit/commit/52424615538e6cce0a5d29b671f03966b4e18874) 加入 `crates/assets/assets/icons/`；首次版本与包逐字节一致。下文有早期 Lucide/Feather 图形匹配。 |
| `window-close.svg`、`window-maximize.svg`、`window-minimize.svg`、`window-restore.svg` | 四个均由 [`fdca75d5a7c09a8fd09bc84e9c27886f4a80afd1`](https://github.com/longbridge/gpui-kit/commit/fdca75d5a7c09a8fd09bc84e9c27886f4a80afd1) 加入；首次版本与包各自逐字节一致。原始设计来源仍待核。 |

### Lucide / Feather 图形对应

- `inspector.svg` 的 class 写 `lucide-square-dashed-mouse-pointer`，其 10 个 path 的 `d` 值和顺序与 Lucide 固定提交 [`915e8b5b6d34dcb522f354b460220379d1627653` 的同名图标](https://raw.githubusercontent.com/lucide-icons/lucide/915e8b5b6d34dcb522f354b460220379d1627653/icons/square-dashed-mouse-pointer.svg)以及包内 `square-dashed-mouse-pointer.svg` 一致；SVG 包装、class、格式不同。该 Lucide 提交早于 GPUI Kit 加入日期。
- 两个 sort 图标 class 写 `lucide-chevrons-up-down`，路径几何与 Lucide 固定提交 [`4cf59708416ff334601e9200a30efd8f8d3af0d3` 的图标](https://raw.githubusercontent.com/lucide-icons/lucide/4cf59708416ff334601e9200a30efd8f8d3af0d3/icons/chevrons-up-down.svg)和包内同名图标对应；排序图在各自一个 path 上添加 opacity，属于经过修改的图形。
- `star-fill.svg` class 写 `lucide-star`，polygon 的 points 与 Lucide 固定提交 [`433bbae4f1d4abb50a26306d6679a38ace5c8b78` 的旧 star](https://raw.githubusercontent.com/lucide-icons/lucide/433bbae4f1d4abb50a26306d6679a38ace5c8b78/icons/star.svg)及 Feather 固定提交 [`593b3bf516087d07d362280b34ec1a5383e71572` 的 star](https://raw.githubusercontent.com/feathericons/feather/593b3bf516087d07d362280b34ec1a5383e71572/icons/star.svg)一致，包内额外图填充 `currentColor`。同一 polygon 同时存在于两个项目，图形匹配尚未证明 GPUI Kit 实际拷贝路径。两固定提交的许可分别为 [Lucide 当时的 MIT 原文](https://raw.githubusercontent.com/lucide-icons/lucide/433bbae4f1d4abb50a26306d6679a38ace5c8b78/LICENSE)与 [Feather MIT 原文](https://raw.githubusercontent.com/feathericons/feather/593b3bf516087d07d362280b34ec1a5383e71572/LICENSE)；版权年份有差异，须结合实际来源保存，勿当作包固定版本授权已完成的证明。
- 此次公开 `git ls-remote` 返回 Lucide `refs/tags/1.43.0` 的完整提交 `ba95e4c988b1e1b39cf5544e73b25a74b76816ee`，与前文固定归档前缀 `ba95e4c` 对应。此前已逐字节核该归档 `LICENSE` 与 crate `LICENSE-LUCIDE`，其 ISC 与列名 Feather 图标的 MIT 声明须按实际来源核对；上列图形匹配和旧提交原文并未独立证明所有图标的完整权利链。

以上 12 项已定位 GPUI Kit 内引入提交及固定版本的字节关系，`inspector`、两个 `sort` 和 `star-fill` 有更早公开图形匹配；其他图标的原始作者、外部来源和逐图许可仍待维护者确认。即使几何匹配，具体导入来源、修改历史和对应 notice 也需确认。实际产品纳入的图标、构建 feature、链接裁剪及最终产物尚未核验。

## 后续与检查边界

- 向相关维护者确认 `block`、`malloc_buf`、`seahash`、`mac` 的固定版本版权和 notice，追索 `pathfinder_geometry` 的原始仓库与提交，以及 `svg_fmt` 的旧式表达。针对 zune 对照确切的 libdeflate 来源版本和文件；对 objc2 框架代码单独核 Apple SDK 衍生内容。
- 向 GPUI Kit 维护者确认 12 图的原始素材、修改及逐图授权，优先处理 `github.svg` 商标和外部图形来源；按实际发行物保留相应版权及 notice。
- 本次只读研究公开来源、隔离 registry 和本项目文档，新增本文；未运行构建、测试、类型检查、安装或 GUI，未进行认证、模型请求或用户数据操作。来源匹配、归档筛选与法律合规各属独立事项。
