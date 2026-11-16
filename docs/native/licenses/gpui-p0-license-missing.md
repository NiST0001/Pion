# GPUI P0：49 个缺少许可文件候选的来源核查

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 范围与方法

本记录针对 [`license-files.json`](../../../tests/fixtures/gpui-p0-probe/license-files.json) 中 `no_license_notice_candidates_in_archive: true` 的 **49 个包版本**。该标记仅表示原先按文件名/路径筛选时未发现候选；它并未扫描所有正文，也未判断许可证是否缺失。依赖图、平台范围和发行边界见[许可证据](gpui-p0-license-evidence.md)及[重点审查](gpui-p0-license-review.md)。本文是未穷尽的来源调查，保留后续人工审查，亦无发行法律结论。

只读检查隔离 registry `/tmp/pion-gpui-p0.c2w4nWKX/cargo/registry/cache/index.crates.io-1949cf8c6b5b557f/` 中 49 个 `.crate`，逐项重新计算 SHA-256，均与清单 checksum 一致。读取包内 manifest、`.cargo_vcs_info.json`、README 和部分源码；对正文做有限关键词扫描。公开固定上游以 HTTPS 只读取文件或归档；GitHub API 的树查询遇到 403 限流，改用固定提交 raw 文件和一个固定提交归档。`block`、`malloc_buf`、`mac` 无包内 VCS 元数据，以公开版本 tag 指向的提交为候选并比对 `src/lib.rs`；tag 与单文件相等只提供关联证据。其他有 VCS 元数据且 GitHub/GitLab 可取的条目，已将其 `src/lib.rs` 与固定提交逐字节比较一致；`spirv` 比较包根 `lib.rs`。例外为 `pathfinder_geometry`：包记载的提交上，尝试的源码路径和根许可文件未取得。单文件一致、包中 VCS 声明和项目根许可的共同存在，均不足以证明整个发布归档与上游完全一致或证明每个文件的权利来源。

下文的固定提交链接均为本次实际读取成功的地址；包内固定版本归档亦可通过 `https://static.crates.io/crates/<name>/<name>-<version>.crate` 获取，其确定身份仍以清单 checksum 为准。代码来源链接若为目录，可在固定提交下按所列路径查看。本次来源读取和原文位置证据与最终选择、适用范围分开。以下“待核”包括相应版本具体代码、生成内容、版权人、第三方文件和 NOTICE；跨平台构件及最终分发仍待单独核验。

## 已找到固定上游原文，仍需确认具体适用范围

| 包版本（逐项列出） | 关联源码、实际原文和余项 |
| --- | --- |
| `accesskit 0.24.1` | [提交 a55d3e1 的 MIT 原文](https://raw.githubusercontent.com/AccessKit/accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969/LICENSE-MIT)、[Apache 2.0 原文](https://raw.githubusercontent.com/AccessKit/accesskit/a55d3e1a18bb9ef0e4bccc9083fb13c3e0ad8969/LICENSE-APACHE)，包对应 `common/src/lib.rs`。MIT 文件以许可段落开头，包源码头另有 AccessKit 作者版权，须结合保留。 |
| `accesskit_atspi_common 0.19.1`、`accesskit_consumer 0.38.0`、`accesskit_macos 0.26.3`、`accesskit_unix 0.22.1`、`accesskit_windows 0.34.0` | [提交 c88605b 的 MIT 原文](https://raw.githubusercontent.com/AccessKit/accesskit/c88605b96d04431f9c3c792464a0f2f253480e94/LICENSE-MIT)、[Apache 2.0 原文](https://raw.githubusercontent.com/AccessKit/accesskit/c88605b96d04431f9c3c792464a0f2f253480e94/LICENSE-APACHE)。对应源码分别为 `platforms/atspi-common`、`consumer`、`platforms/macos`、`platforms/unix`、`platforms/windows` 下的 `src/lib.rs`。包内源码头含版权和许可指向。 |
| `harfrust 0.5.2` | [提交 efdae31 的 MIT 原文](https://raw.githubusercontent.com/harfbuzz/harfrust/efdae3142ab76a2f1524d72cff9e3dfdc5afd7ca/LICENSE)，对应 `harfrust/src/lib.rs`；原文列 HarfBuzz developers 和 Yevhenii Reizner。 |
| `lyon 1.0.19`、`lyon_path 1.0.19` | [提交 56219c9 的 MIT 原文](https://raw.githubusercontent.com/nical/lyon/56219c95c658d4f39de7b190d98e57d5773ba241/LICENSE-MIT)；[LICENSE-APACHE](https://raw.githubusercontent.com/nical/lyon/56219c95c658d4f39de7b190d98e57d5773ba241/LICENSE-APACHE) 为带版权的许可声明与链接，**非 Apache 2.0 全文**。对应 `crates/lyon`、`crates/path`。Apache 分支全文及适用通知仍需取得和核验。 |
| `lyon_algorithms 1.0.22`、`lyon_geom 1.0.20`、`lyon_tessellation 1.0.23` | [提交 db98d26 的 MIT 原文](https://raw.githubusercontent.com/nical/lyon/db98d26a1a90076a7a894262dcb51117eef643c8/LICENSE-MIT)、[Apache 声明](https://raw.githubusercontent.com/nical/lyon/db98d26a1a90076a7a894262dcb51117eef643c8/LICENSE-APACHE)；后者同样只有声明和链接。分别对应 `crates/algorithms`、`crates/geom`、`crates/tessellation`。算法源码中的外部来源与具体 notice 仍需逐文件核查。 |
| `objc-sys 0.3.5` | [提交 4fc083f 的 MIT 原文](https://raw.githubusercontent.com/madsmtm/objc2/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt)，源码 `crates/objc-sys`。 |
| `objc2 0.5.3` | [提交 5237cbf 的 MIT 原文](https://raw.githubusercontent.com/madsmtm/objc2/5237cbf081d04ef75a1f6a207b4018e7c1ae7438/LICENSE.txt)，源码 `crates/objc2`。 |
| `objc2-app-kit 0.2.2` | [提交 e282618 的 MIT 原文](https://raw.githubusercontent.com/madsmtm/objc2/e282618be4c3a3b9542957e0c8540e9588472ce8/LICENSE.txt)，源码 `framework-crates/objc2-app-kit`；生成的 Apple SDK 衍生内容还须独立审查。 |
| `pathfinder_simd 0.5.6` | [提交 6c3c046 的 MIT 原文](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/LICENSE-MIT)、[Apache 2.0 原文](https://raw.githubusercontent.com/servo/pathfinder/6c3c0466f451c5bd2007087728cd168798cd64e8/LICENSE-APACHE)，源码 `simd/src/lib.rs` 有 Pathfinder 作者版权头；MIT 文件的版权署名为 Rust Project Developers，具体版权和文件级来源仍需核实。 |
| `profiling 1.0.18`、`profiling-procmacros 1.0.18` | [提交 8271551 的 MIT 原文](https://raw.githubusercontent.com/aclysma/profiling/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-MIT)、[Apache 2.0 原文](https://raw.githubusercontent.com/aclysma/profiling/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-APACHE)。分别对应 `profiling` 和 `profiling-procmacros`。 |
| `pulp-wasm-simd-flag 0.1.1` | [提交 5eb07fd 的 MIT 原文](https://raw.githubusercontent.com/sarah-quinones/pulp/5eb07fd7b68edf0a5e19f71737d315f72a510295/LICENSE)，源码 `pulp-wasm-simd-flag`。 |
| `rust-i18n-macro 4.2.4`、`rust-i18n-support 4.2.4` | [提交 5f3ea5b 的 MIT 原文](https://raw.githubusercontent.com/longbridge/rust-i18n/5f3ea5ba03395f2f2908e3587e01788cfdfd3555/LICENSE)，分别对应 `crates/macro`、`crates/support`。 |
| `spirv 0.4.0+sdk-1.4.341.0` | [提交 8afc3d0 的 Apache 2.0 原文](https://raw.githubusercontent.com/gfx-rs/rspirv/8afc3d0ac8e158128cd1410bb2e4b4c26ab11bb4/LICENSE)，包对应 `spirv/lib.rs`；生成的 SPIR-V 定义、源数据和具体版权仍需核查。 |
| `taffy 0.15.1` | [提交 0064bd5 的 MIT 原文](https://raw.githubusercontent.com/DioxusLabs/taffy/0064bd54cbe38bf1d8bcd6ec6ab0704d45fb048a/LICENSE)，源码 `src/lib.rs`；原文列 Visly 和 Taffy Authors。 |

上表原文的实际例子：AccessKit 两提交 MIT 文件 SHA-256 均为 `23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3`，Apache 文件均为 `62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a`；lyon 的 `LICENSE-APACHE` 仅 554 字节，其 SHA-256 为 `216486f29671a4262efe32af6d84a75bef398127f8c5f369b5c8305983887a06`。哈希只识别本次读取的文件，未把文字声明升级为全文。

## 全文、特定选项或对应版本仍待核

| 包版本（逐项列出） | 已确认的线索与后续处理 |
| --- | --- |
| `block 0.1.6` | [公开 tag 指向的提交 4717879 的 `src/lib.rs`](https://raw.githubusercontent.com/SSheldon/rust-block/47178790cfc9d4a8b092051d8b413b78bd31254a/src/lib.rs) 与包内相等；尝试该提交根目录常见 LICENSE/COPYING 名称未取到原文。待找这一版本的 MIT 原文和版权 notice。 |
| `malloc_buf 0.0.6` | [tag 指向提交 a7811e5 的 `src/lib.rs`](https://raw.githubusercontent.com/SSheldon/malloc_buf/a7811e5f4c6f9685dd57ad9bfe34e9bf6b0ba4f9/src/lib.rs) 与包内相等；尝试根目录常见许可名未取到原文。待找这一版本的 MIT 原文和版权 notice。 |
| `mac 0.1.1` | [tag 指向提交 66afc66 的 `src/lib.rs`](https://raw.githubusercontent.com/reem/rust-mac/66afc663b68a65633ea165c742b5a9c6734581c2/src/lib.rs) 与包内相等；包内 README 写 `MIT/Apache-2.0, like rust itself`，属于简短声明。尝试根目录常见许可名未取到全文；待追溯适用原文、旧式斜线表达及版权。 |
| `block2 0.6.2` | [提交 b4167b5 的项目许可说明](https://raw.githubusercontent.com/madsmtm/objc2/b4167b582b2f75f9a1be75495c41b765344fd03c/LICENSE.md) 将其列为 MIT 并引用外部许可网页；本次未定位该固定提交内 MIT 全文及版权 notice。源码 `crates/block2`。 |
| `objc2 0.6.5` | [提交 d7d2fa2 的项目许可说明](https://raw.githubusercontent.com/madsmtm/objc2/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md) 将其列为 MIT；本次未定位该固定提交内 MIT 全文及版权 notice。源码 `crates/objc2`。 |
| `objc2-encode 4.1.0` | [提交 8d214f5 的项目许可说明](https://raw.githubusercontent.com/madsmtm/objc2/8d214f5477365ffcbcbb7de058c86ed9a518efb7/LICENSE.md) 将其列为 MIT；本次未定位该固定提交内 MIT 全文及版权 notice。源码 `crates/objc2-encode`。 |
| `dispatch2 0.3.1` | [提交 8852b42 的项目许可说明](https://raw.githubusercontent.com/madsmtm/objc2/8852b424193ca41602281b3d7540d7c8ed51e49a/LICENSE.md) 描述其他 crate 的 Zlib、Apache-2.0 或 MIT 选项及外链；本次未定位该提交内对应全文与版权 notice。源码 `crates/dispatch2`。 |
| `objc2-app-kit 0.3.2`、`objc2-cloud-kit 0.3.2`、`objc2-core-data 0.3.2`、`objc2-core-foundation 0.3.2`、`objc2-core-graphics 0.3.2`、`objc2-core-image 0.3.2`、`objc2-core-services 0.3.2`、`objc2-core-text 0.3.2`、`objc2-core-video 0.3.2`、`objc2-metal 0.3.2`、`objc2-quartz-core 0.3.2`、`objc2-security 0.3.2`、`objc2-user-notifications 0.3.2` | 均对应提交 `7b1abfd750a2cacaea71d6a56ecfb83cb7de560b` 下的 `framework-crates/<包名>/src/lib.rs`。[固定提交许可说明](https://raw.githubusercontent.com/madsmtm/objc2/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md) 给出 Zlib、Apache-2.0 或 MIT 选项及外链，并指出 Apple SDK 派生与 Xcode 许可问题；它是说明而非三个原文。只读列举该提交归档的许可文件名时，项目许可说明为唯一命中项；待取得选项原文、各版权/notice，另审查生成的 Apple SDK 派生文件及具体平台边界。 |
| `pathfinder_geometry 0.5.1` | 归档 VCS 记载 `a5e98fac00f433fe2ff4b2135383d82491b8bfc5`，未列 `path_in_vcs`；包 `src/lib.rs` 有 Pathfinder 作者版权及 MIT/Apache 文件指向。尝试该提交的仓库根许可和 `geometry/src/lib.rs` 未取得；暂缺该版本固定上游原文与源码对应。较新 `pathfinder_simd` 提交的原文属于邻近证据，尚未证明适用于此版本。 |
| `seahash 4.1.0` | [GitLab 提交 94b632a 的 `src/lib.rs`](https://gitlab.redox-os.org/redox-os/seahash/-/raw/94b632aeac099031c373599313d5b5f0acbbaec0/src/lib.rs) 与包内相等；尝试根目录常见许可名未取到原文。待找该版本 MIT 原文与版权 notice。 |
| `svg_fmt 0.4.5` | [提交 93f414c 的 MIT 原文](https://raw.githubusercontent.com/nical/rust_debug/93f414cd572b5c2781df93dbdc068ed13443d05a/LICENSE)，对应 `svg_fmt/src/lib.rs`；包声明为 `MIT/Apache-2.0`，Apache 分支原文及旧式表达含义尚待核实。 |
| `zune-core 0.4.12` | [提交 f8fbb12 的 Zlib 原文](https://raw.githubusercontent.com/etemesi254/zune-image/f8fbb123d5ed04441e8324a555bfcda0cb1bd28f/LICENSE-ZLIB)，包对应 `crates/zune-core`；包源码头含版权与三种许可声明。MIT、Apache 分支及全部 notice 待核。 |
| `zune-inflate 0.2.54` | [提交 69502ce 的 Zlib 原文](https://raw.githubusercontent.com/etemesi254/zune-image/69502ce83fdfecdd0beefd677e2abb3781b29d98/LICENSE-ZLIB)，包对应 `zune-inflate`；MIT、Apache 分支及全部 notice 待核。 |
| `zune-jpeg 0.4.21` | [提交 fa2c767 的 Zlib 原文](https://raw.githubusercontent.com/etemesi254/zune-image/fa2c767a01d7d9373911d0bf63e0588553d67e0e/LICENSE-ZLIB)，包对应 `crates/zune-jpeg`；MIT、Apache 分支及全部 notice 待核。 |

三个 zune 的固定版本 `LICENSE.md` 为短声明，Zlib 原文 SHA-256 均为 `7fa429541e55b1509909e058f2d21a37467e4958ec713b357f6e0cf9dc4ee352`；包内 `src/lib.rs` 的版权头是附加线索，并非全文。`zune-core`、`zune-inflate` 的 repository 字段为空，关联仓库取自包内 homepage、VCS 提交及上述源码比对，需保留这一证据链。

## 误报与后续

- 对“包内完全没有版权或许可 notice”这一宽泛说法，原文件名筛选有可确认的误报：六个 `accesskit` 包、`pathfinder_geometry`、`pathfinder_simd`、三个 `zune-*` 包的源文件头实际含版权和许可指向或声明。原先字段限定文件名候选，这一字段本身仍准确表达其扫描方法；源文件头也未补齐全部许可全文。`mac` 的 README 有许可声明，亦未提供全文。
- 全文已找到的项目仍需保存固定版本原文和具体版权 notice，按实际构建/分发及所选分支逐文件复核。对未取到全文、仅找到一个选项、或版本来源尚未确认的各行，继续查询固定版本上游归档、发布者和权威版本许可，明确记录无法取得与选择；不得以 manifest 或其他版本代填。
- Apple SDK 衍生文件、生成表、vendor 代码、字体和资源需独立追踪；此表覆盖候选包版本，未逐行穷尽所有代码或三方权利。最终许可清单、源码保存、NOTICE、平台构件及发行审查仍待完成；G0 许可门保持待决。

本次未运行构建、类型检查、测试或 GUI；来源核查使用隔离 registry 和清空环境，未主动读取用户资料、配置或凭据，未进行认证、安装或发行。
