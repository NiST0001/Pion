# GPUI P0：Linux 联合图许可来源续查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 范围

续查[来源记录](gpui-p0-license-resolution.md)和[缺失候选](gpui-p0-license-missing.md)，以 [GPUI + alacritty 联合图](gpui-p0-terminal-license-evidence.md)的 `x86_64-unknown-linux-gnu` 已保存 normal + build 节点为范围。图和归档状态取自 [`licenses-summary.json`](../../../tests/fixtures/gpui-p0-terminal-probe/licenses-summary.json)，当时联合锁 SHA-256 为 `36235e752a9e47bcaae942e0f28a2ccab6344bcc4835f5c896cfb21b60b0a0ac`；后续加入测试依赖边后的当前锁及差异见[直接回放记录](../history/gpui-p0-terminal-replay-evidence.md)。此图包含 host/build 节点；图中出现、实际目标编译、链接、资源嵌入和发行分别待核。

`pathfinder_geometry 0.5.1`、`seahash 4.1.0`、`zune-inflate 0.2.54`、`svg_fmt 0.4.5`、`gpui-kit-assets 0.8.1` 均在该图。`zune-core 0.4.12` 和 `zune-jpeg 0.4.21` 在保存的 Windows 图，Linux 图对应版本分别是 `0.5.3` 和 `0.5.15`；本次针对上述固定缺口的续查未将 Windows 版本归为 Linux 节点。Linux 图的 23 个无常规许可文件名候选包还包括 `mac 0.1.1` 和 `pulp-wasm-simd-flag 0.1.1`；节点本身保留上述 host/build 边界。其余既有固定原文及逐文件余项沿用前文，G0 许可门继续待决。

本次读取隔离 registry 包、保存的联合图及公开固定来源；远程归档在内存比对。散列识别所读字节；对应版本、具体文件适用范围、实际分发和法律判断各自独立。作者、提交者与版权持有人分别记录。

## `seahash 4.1.0`：直接后继补充 MIT 正文

- [发布包](https://static.crates.io/crates/seahash/seahash-4.1.0.crate) SHA-256 `1c107b6f4780854c8b126e228ea8869f4d7b71260f962fefb996b8959ba6b`，包内 VCS 为 [`94b632aeac099031c373599313d5b5f0acbbaec0`](https://gitlab.redox-os.org/redox-os/seahash/-/commit/94b632aeac099031c373599313d5b5f0acbbaec0)，上游提交标题 `release: v4.1.0`；原始 manifest 声明 `MIT`。
- 上游直接子提交 [`3088c5c912b70b586d27bf553fbe964e025a2c89`](https://gitlab.redox-os.org/redox-os/seahash/-/commit/3088c5c912b70b586d27bf553fbe964e025a2c89) 的父提交为上述发布提交，标题为 `fix: add missing MIT license text`；[固定提交 diff](https://gitlab.redox-os.org/api/v4/projects/redox-os%2Fseahash/repository/commits/3088c5c912b70b586d27bf553fbe964e025a2c89/diff)只新增 `LICENSE`。[该提交的 MIT 原文](https://gitlab.redox-os.org/redox-os/seahash/-/raw/3088c5c912b70b586d27bf553fbe964e025a2c89/LICENSE) SHA-256 `23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3`，以许可段落开头；文字要求保留上方版权和许可声明，文件本身未列版权人。
- 此子提交[固定归档](https://gitlab.redox-os.org/redox-os/seahash/-/archive/3088c5c912b70b586d27bf553fbe964e025a2c89/seahash-3088c5c912b70b586d27bf553fbe964e025a2c89.tar.gz) SHA-256 `8d5329dd514f3538d1f9b9e562b0542379455d75c66f192c7cebc692b1586138`。包中除 Cargo 生成的 `Cargo.toml`、`.cargo_vcs_info.json` 外的 14 个常规文件，包含原始 manifest、全部六个 `src/` 文件、测试、README 和 logo，均与该归档对应文件逐字节相等。
- 直接父子关系、单文件 diff 和包内容比对提供版本关联及后补原文的强线索；固定发布归档自身的完整版权 notice 和逐文件第三方来源仍未知。manifest 作者名单及后补提交作者均单独保留，勿据此填充版权 notice。

## `pathfinder_geometry 0.5.1`：邻近提交与包的逐文件关系

- [发布包](https://static.crates.io/crates/pathfinder_geometry/pathfinder_geometry-0.5.1.crate) SHA-256 `0b7b7e7b4ea703700ce73ebf128e1450eb69c3a8329199ffbfb9b2a0418e5ad3`；包 VCS 记录 `a5e98fac00f433fe2ff4b2135383d82491b8bfc5`，原始 manifest 的仓库为 `servo/pathfinder`，版本 `0.5.1`、license 字段 `MIT/Apache-2.0`。原提交和路径仍如[此前记录](gpui-p0-license-resolution.md)所述未定位。
- 另取已知 `pathfinder_simd` 上游提交 [`6c3c0466f451c5bd2007087728cd168798cd64e8`](https://github.com/servo/pathfinder/tree/6c3c0466f451c5bd2007087728cd168798cd64e8)的[归档](https://codeload.github.com/servo/pathfinder/tar.gz/6c3c0466f451c5bd2007087728cd168798cd64e8)，SHA-256 `0c5980540a825aa64aae17af04f9f218d1cf3290a896571accc48e073f0a392d`。其 [`geometry/Cargo.toml`](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/geometry/Cargo.toml)也写 `0.5.1`，license 字段为 `MIT OR Apache-2.0`。比较包内全部九个 `src/` 文件：`angle.rs`、`lib.rs`、`transform3d.rs`、`unit_vector.rs`、`util.rs` 五个与该提交逐字节相等；`line_segment.rs`、`rect.rs`、`transform2d.rs`、`vector.rs` 四个不同。包 `Cargo.toml.orig` 与该提交 manifest 也不同，其中许可表达存在上述差异。
- 此邻近提交的 [MIT 原文](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/LICENSE-MIT) SHA-256 `0621878e61f0d0fda054bcbe02df75192c28bde1ecc8289cbd86aeba2dd72720`，署名 Rust Project Developers；[Apache 2.0 原文](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/LICENSE-APACHE) SHA-256 `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2`。与包相等的 [`geometry/src/lib.rs`](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/geometry/src/lib.rs)注明 2019 Pathfinder Project Developers 版权及 MIT 或 Apache 2.0 任选。
- 同版本号与部分文件一致提供精确调查线索；四个源码差异、原始提交归属、包版本的完整许可文件和文件级版权仍待核。邻近提交的 Rust 版权行与包源码头的 Pathfinder 版权行应分别保留。

## `zune-inflate 0.2.54`：libdeflate CRC 表对应

- [发布包](https://static.crates.io/crates/zune-inflate/zune-inflate-0.2.54.crate) SHA-256 `73ab332fe2f6680068f3582b16a24f90ad7096d5d39b974d1c0aff0125116f02`，包内 VCS 为 `69502ce83fdfecdd0beefd677e2abb3781b29d98`、路径 `zune-inflate`。固定版本 [README](https://raw.githubusercontent.com/etemesi254/zune-image/69502ce83fdfecdd0beefd677e2abb3781b29d98/zune-inflate/README.md)称实现大量基于 Eric Biggers 的 libdeflate；[CRC 表](https://raw.githubusercontent.com/etemesi254/zune-image/69502ce83fdfecdd0beefd677e2abb3781b29d98/zune-inflate/src/crc/crc_tables.rs)注明表来自该项目，文件 SHA-256 `6d6c5063e7c66cdd9c179c4ad302eefeb6dfd45e8ee78b21d7026efefeeb1ec3`。
- 对照 libdeflate v1.20：公开 tag 的解引用提交为 `275aa5141db6eda3587214e0f1d3a134768f557d`（tag 对象 `131d7c1b092e1d0b36b5f57459a9a47172aefb4c`）。其固定 [`lib/crc32_tables.h`](https://raw.githubusercontent.com/ebiggers/libdeflate/275aa5141db6eda3587214e0f1d3a134768f557d/lib/crc32_tables.h) SHA-256 `43f0a8a29ad89e533f3cf1cfa801d894dbae458d37ce53b5798c4e98f067e6b5`，注明表由 `gen_crc32_tables.c` 生成。两文件全部十六进制字面量各 2,304 个，按出现顺序逐项相同；语言、包装和文件字节不同。
- 该 libdeflate 提交的 [COPYING 原文](https://raw.githubusercontent.com/ebiggers/libdeflate/275aa5141db6eda3587214e0f1d3a134768f557d/COPYING) SHA-256 `5d246dd2537307b80fed9ba5fdddf5d0fe7a8f023393a071182b9daed56b40fe`，含 `Copyright 2016 Eric Biggers` 和 MIT 正文。数字表对应及源码内来源说明尚未确定实际引入的 libdeflate 版本、完整移植文件或 notice；生成表也可能跨版本一致。zune 固定提交的 Zlib 原文和其他许可声明继续按[此前记录](gpui-p0-license-missing.md)分别保存。

## GPUI Kit 附加图标：窗口图标来源声明和两项图形对应

`gpui-kit-assets 0.8.1` 包 SHA-256 `c214017b45e5654665f18faa551f58a2c2c8d25efe6632b1a443ba8edf365e96`，VCS 指向 [`99576db58ec8103417c41a092e891b4022d24e7e`](https://github.com/longbridge/gpui-kit/tree/99576db58ec8103417c41a092e891b4022d24e7e/crates/assets)。[此前逐字节比对](gpui-p0-license-followup.md)已建立 12 个额外 SVG 与该提交的对应，及 Lucide 1.43.0 上游归档、包内 `LICENSE-LUCIDE` 关系；实际产物资源仍待核。

- [`fdca75d5a7c09a8fd09bc84e9c27886f4a80afd1` 的固定 patch](https://github.com/longbridge/gpui-kit/commit/fdca75d5a7c09a8fd09bc84e9c27886f4a80afd1.patch)一次加入 `window-close.svg`、`window-maximize.svg`、`window-minimize.svg`、`window-restore.svg`，提交说明明确称 Windows 和 Linux 的 SVG 图标基于 Segoe Fluent Icons，并链接 [Microsoft 图标说明](https://learn.microsoft.com/en-us/windows/apps/design/style/segoe-fluent-icons-font)和[字体下载页](https://learn.microsoft.com/en-us/windows/apps/design/downloads/)。此前已核四个首次版本与包逐字节相等。该说明是重要的上游来源线索；具体字体版本、图形转换过程、适用于这四个 SVG 的授权原文和 notice 仍未知，需向权利人及维护者核实。上述 Microsoft 页面随时间更新；固定 patch 保存当时声明，当前页面仅作来源指向。
- 包内 `close.svg` 的两个 path `d` 值及顺序与包内 Lucide `x.svg` 一致；`dash.svg` 的单个 path `d` 与包内 Lucide `minus.svg` 一致。前者包装和格式不同，后者另将 stroke 设为黑色；两者分别带 `lucide-x`、`lucide-minus` class。`dash.svg` 的[最初引入 patch](https://github.com/longbridge/gpui-kit/commit/8440df938ae445f13e74255448a3c88b0416ef3f.patch)也保留该 class；`close.svg` 在后续提交的包对应关系见[来源记录](gpui-p0-license-resolution.md)。几何对应及 class 提供线索，实际导入路径仍待确认。
- 包对应的 Lucide 1.43.0 固定提交 [`ba95e4c988b1e1b39cf5544e73b25a74b76816ee` 的 LICENSE](https://raw.githubusercontent.com/lucide-icons/lucide/ba95e4c988b1e1b39cf5544e73b25a74b76816ee/LICENSE)含 Lucide ISC 和明确列名 Feather 图标的 Cole Bemis MIT 原文，其中列有 `x`、`minus`。这些原文和图形对应仍需结合额外图标的实际来源及修改确认。
- [`github.svg` 引入 patch](https://github.com/longbridge/gpui-kit/commit/f496c241d71efda4a5975c88efd94c59ed7c81ae.patch)称加入 GitHub 图标并展示 SVG，未在该说明定位外部授权；图形原始来源、版权及商标规则继续待核。`resize-corner.svg` 的[引入 patch](https://github.com/longbridge/gpui-kit/commit/5874c6974f330fb12b1272f89f4b2d75c6aae077.patch)提供项目内引入证据，其外部来源及许可仍未知。`inspector`、两个 `sort` 与 `star-fill` 的图形对应和局限保留[此前记录](gpui-p0-license-resolution.md)。

## 检查与余项

本次完成固定归档哈希、文件和数字表静态比对，以及上述公开来源读取；未执行构建、安装、测试、类型检查、GUI、认证或模型请求，未读取用户数据。公开 GitHub API 查询遇到 403；404 和未命中均限定于已尝试地址。未检查最终构件或实际运行。

继续向维护者追索 `pathfinder_geometry` 原提交与各文件许可、`seahash` 发布版权 notice、`zune-inflate` 的具体 libdeflate 来源，以及附加图标实际来源与授权。`svg_fmt` 的旧式许可表达和原文适用范围仍待确认；其他文件级、生成内容、资源和 NOTICE 余项沿用前文。本文只汇报证据，最终法律与发行审查另行完成。
