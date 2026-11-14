# libfuzzer-sys 0.4.13 vendored 声明线索

来源：`https://static.crates.io/crates/libfuzzer-sys/libfuzzer-sys-0.4.13.crate`，SHA-256 `a9fd2f41a1cba099f79a0b6b6c35656cf7c03351a7bae8ff0f28f25270f929d2`，与 Cargo.lock 一致。此记录为机械摘录，保留原始归档及各源码文件作为权威证据。

- 根 `README.md` SHA-256 `a994ed6bf3124ec743b359e4f75417daa19dfe52d85583270ae47a3ae000651a`，第 105 行：“All files in the `libfuzzer` directory are licensed NCSA.”；第 107 行：`Everything else is dual-licensed Apache 2.0 and MIT.`
- 归档内所有路径名（含嵌套目录）检查仅发现根 `LICENSE-MIT`、`LICENSE-APACHE`，未发现独立 NCSA LICENSE 文件。`libfuzzer/README.txt` SHA-256 `f1d3f05793b5ea2993be318f882afba3d4035442ed8fdffee841603ae3ea944d`，内容链接 `http://llvm.org/docs/LibFuzzer.html`。
- 对 `libfuzzer/` 下全部 56 个普通文件的原始字节搜索，55 个含 `SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception`，包括嵌套 `afl/`、`dataflow/` 与 `tests/`；56 个均无 `Copyright`、`copyright` 或 `NCSA` 字符串。例如 `libfuzzer/afl/afl_driver.cpp` SHA-256 `9bd8a0213c2e57edc8b3940c02f45dee724fe3d0f5f4f225a17d7c139fc5d975` 第 3–5 行声明 LLVM 项目、Apache-2.0 WITH LLVM-exception 及 `https://llvm.org/LICENSE.txt`。该扫描限上述字面字符串，并非版权与许可穷尽审查。
- 根 README 的 NCSA 声明与文件 SPDX 标头并存，适用关系、完整上游版权通知与发行义务待进一步复核。NCSA 模板只作标准引用；模板占位符保留，未填造任何源码版权人。
