# GPUI P0：Linux 许可证固定来源再追索

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

## 范围与方法

续查 [Linux 记录](gpui-p0-license-linux-followup.md)，范围沿用其保存的 `x86_64-unknown-linux-gnu` normal + build 联合图和固定锁。依赖图出现、实际 feature、编译、链接、资源嵌入及发行分别核验；本次未查看最终产物。本文补充直接版本证据与相似资料，未作法律结论；G0 许可门继续待决。

只读获取公开 crate、固定提交原始文件、归档、patch、文件历史 Atom、crates.io 索引和公开 tag 引用；归档在内存比对。SHA-256 识别本次读取字节；可变 tag 的解引用结果与固定提交分开记录。GitHub API 查询遇 403，历史结果仅限对应路径和查询时返回的内容。

## `zune-inflate 0.2.54`：引入时间、候选上游和 gzip 门

- [CRC 表引入 patch](https://github.com/etemesi254/zune-image/commit/7cd3315dc54f37c8bde28ea13b18d744cd3e962a.patch) 显示提交 `7cd3315dc54f37c8bde28ea13b18d744cd3e962a` 同时新增 `src/crc.rs` 和 `src/crc/crc_tables.rs`，标题为 `inflate/crc: Add table crc`，patch 日期为 2022-12-28 00:41:25 +0300；[固定发布提交处该文件的历史 Atom](https://github.com/etemesi254/zune-image/commits/69502ce83fdfecdd0beefd677e2abb3781b29d98/zune-inflate/src/crc/crc_tables.rs.atom) 返回该引入项。[引入时的表](https://raw.githubusercontent.com/etemesi254/zune-image/7cd3315dc54f37c8bde28ea13b18d744cd3e962a/zune-inflate/src/crc/crc_tables.rs)与[固定发布提交的表](https://raw.githubusercontent.com/etemesi254/zune-image/69502ce83fdfecdd0beefd677e2abb3781b29d98/zune-inflate/src/crc/crc_tables.rs)逐字节相等，SHA-256 均为 `6d6c5063e7c66cdd9c179c4ad302eefeb6dfd45e8ee78b21d7026efefeeb1ec3`。文件文字指向 Eric Biggers 的 libdeflate，未标明具体版本。
- 此前比较的 libdeflate v1.20 提供数字匹配；本次找到时间上更接近的候选：公开 `v1.15` tag 对象 `72c884e09c6719c3fdfde140578043816a189d31` 解引用为提交 `020133854ff73b8506fe59f92a9b5b622d360716`，其[版本提交 patch](https://github.com/ebiggers/libdeflate/commit/020133854ff73b8506fe59f92a9b5b622d360716.patch)日期为 2022-12-04。该提交 [`lib/crc32_tables.h`](https://raw.githubusercontent.com/ebiggers/libdeflate/020133854ff73b8506fe59f92a9b5b622d360716/lib/crc32_tables.h)的 2,304 个十六进制字面量按出现顺序与 zune 表一致，文件 SHA-256 `43f0a8a29ad89e533f3cf1cfa801d894dbae458d37ce53b5798c4e98f067e6b5`；文件自身声明由 `gen_crc32_tables.c` 生成。Rust 与 C 包装及文件字节不同。
- 同样读取 v1.14 固定提交 [`0d1779a071bcc636e5156ddb7538434da7acad22`](https://raw.githubusercontent.com/ebiggers/libdeflate/0d1779a071bcc636e5156ddb7538434da7acad22/lib/crc32_tables.h)、v1.16 固定提交 [`7e11d509789df468151b52f7ed64ca4e566996c4`](https://raw.githubusercontent.com/ebiggers/libdeflate/7e11d509789df468151b52f7ed64ca4e566996c4/lib/crc32_tables.h)，表文件与 v1.15 逐字节相等；v1.20 的同一哈希见前文。多个版本共用表，匹配本身无法识别实际取用版本；v1.16 的[版本提交](https://github.com/ebiggers/libdeflate/commit/7e11d509789df468151b52f7ed64ca4e566996c4.patch)日期为 2023-01-12，晚于上述 zune 引入提交作者日期。版本标签与作者日期均保留各自证据边界，实际取用版本和完整代码来源仍待维护者确认。
- v1.15 的 [COPYING](https://raw.githubusercontent.com/ebiggers/libdeflate/020133854ff73b8506fe59f92a9b5b622d360716/COPYING) SHA-256 `5d246dd2537307b80fed9ba5fdddf5d0fe7a8f023393a071182b9daed56b40fe`，含 `Copyright 2016 Eric Biggers` 与 MIT 原文，和此前所读 v1.20 COPYING 字节相同。v1.15 [`scripts/gen_crc32_tables.c`](https://raw.githubusercontent.com/ebiggers/libdeflate/020133854ff73b8506fe59f92a9b5b622d360716/scripts/gen_crc32_tables.c) SHA-256 `3f594da7ecf7791f013709cca2dcd29f3ffeaebed27c283aa3fe58823292fae6`，文件头有同一版权及许可正文，代码生成 slice1 和 slice8 表。该生成器及许可是可核对的固定上游资料；表及其他移植代码具体权利和 notice 适用范围仍须审查。
- [发布包](https://static.crates.io/crates/zune-inflate/zune-inflate-0.2.54.crate) manifest 将 `gzip` 列为默认 feature 之一；包内 `src/crc.rs` 的文件级 `#![cfg(feature = "gzip")]` 控制 CRC 模块，模块引用两张表。默认声明与保存图中的包节点尚未证明该 Linux 构建最终启用 gzip 或表进入发行物；源码分发与二进制裁剪也需分别核验。保留 zune 自身固定提交 Zlib 等声明及 libdeflate 原文，交由发行审查结合实际材料和确认后的来源处理。

## `svg_fmt 0.4.5`：固定提交源码与 MIT 版权行

- [发布包](https://static.crates.io/crates/svg_fmt/svg_fmt-0.4.5.crate) SHA-256 `0193cc4331cfd2f3d2011ef287590868599a2f33c3e69bc22c1a3d3acf9e02fb`，与 [crates.io 索引](https://index.crates.io/sv/g_/svg_fmt)此版本 checksum 一致；包内原始 manifest 的作者字段列 Nicolas Silva，许可字段为 `MIT/Apache-2.0`。
- 固定提交 [`93f414cd572b5c2781df93dbdc068ed13443d05a`](https://github.com/nical/rust_debug/tree/93f414cd572b5c2781df93dbdc068ed13443d05a/svg_fmt) 的[归档](https://codeload.github.com/nical/rust_debug/tar.gz/93f414cd572b5c2781df93dbdc068ed13443d05a) SHA-256 `23f0e32a1579979005938239909dd3750af09e3b72a566f67becb3be90bbaff9`。包内 `README.md`、`src/layout.rs`、`src/lib.rs`、`src/svg.rs`、`tests/display.rs` 与归档对应文件逐字节相等；包的生成 manifest 和根 `Cargo.lock` 另行处理，未以其差异否定上述文件对应。
- 该固定提交根 [LICENSE](https://raw.githubusercontent.com/nical/rust_debug/93f414cd572b5c2781df93dbdc068ed13443d05a/LICENSE) SHA-256 `7e98bed7f100747aaae7d82ab94fbe6b76fd6b84b09a3aaa413bff8196d0fbb1`，含 `Copyright (c) 2019 Nicolas Silva` 和 MIT 全文；上游归档按文件名筛选的许可/notice/copyright 候选仅此文件。包内容对应、根文件及作者字段提供该版本原文和版权线索；旧式斜线表达、Apache 选项来源、所有文件的权利及实际分发范围仍待确认。作者字段与许可中的版权行分别记录。

## `mac 0.1.1`：完整包文件与 tag 对应

- [发布包](https://static.crates.io/crates/mac/mac-0.1.1.crate) SHA-256 `c41e0c4fef86961ac6d6f8a82609f55f31b05e4fce149ac5710e439df7619ba4`，与[索引](https://index.crates.io/3/m/mac)该版本 checksum 一致，索引记载发布于 2017-02-17。此前定位的 tag 提交 [`66afc663b68a65633ea165c742b5a9c6734581c2`](https://github.com/reem/rust-mac/tree/66afc663b68a65633ea165c742b5a9c6734581c2) [归档](https://codeload.github.com/reem/rust-mac/tar.gz/66afc663b68a65633ea165c742b5a9c6734581c2) SHA-256 `83699c5c4760d37e0e6fbe2f3e02b807cafa81a678a0323c33e5770f79a6e04b`。
- 本次比对包内所有 12 个常规文件：`.gitignore`、`.travis.yml`、`Cargo.toml`、`README.md` 及八个 `src/*.rs` 均与该归档同路径逐字节相等。该包无 VCS 收据，完整内容一致强化 tag 与发布版本的关联；归档许可类文件名筛选仍无命中。README 指出 Jonathan Reem 是主要作者和维护者，并写 `MIT/Apache-2.0, like rust itself`；具体版权 notice 及此包版本的原文仍待向维护者核实，作者身份单独保留。

## 余项与检查边界

`pathfinder_geometry 0.5.1` 原 VCS 提交与完整许可文件、`seahash 4.1.0` 的发布版权 notice、zune 的具体 libdeflate 来源和文件级 notice，以及 GPUI Kit 附加图标权利链，延续[前文](gpui-p0-license-linux-followup.md)待核；上述新增证据未替代这些余项。`svg_fmt` 和 `mac` 旧式表达、各项目第三方文件及具体产物范围也须单独复核。

本次执行公开只读查询、归档哈希和文件/字面量静态比对；未运行构建、测试、类型检查、安装或 GUI，未认证、调用模型或读取用户数据。来源对应、实际发行与法律判断各自独立。
