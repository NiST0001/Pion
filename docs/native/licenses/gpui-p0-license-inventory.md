# GPUI P0：锁定候选图许可文件与资源路径普查

本记录配合 [重点审查](gpui-p0-license-review.md)，逐包静态列出四个目标图中已缓存 crate 的许可、通知及资源**候选路径**。完整逐项结果为 [`license-files.json`](../../../tests/fixtures/gpui-p0-probe/license-files.json)，按名称、版本、来源合并，`targets` 保留所属目标。该普查供后续原文、权属及发行审查使用，暂未完成这些审查，也未作法律或发行结论。

## 复现与证据

使用 Python 3.11+，已有四份 `licenses-*.json` 和隔离 registry，执行以下只读扫描；命令仅写指定的结果文件，未调用 Cargo 或网络：

```sh
python3 tests/fixtures/gpui-p0-probe/inventory_licenses.py \
  --registry /tmp/pion-gpui-p0.c2w4nWKX/cargo/registry \
  --output tests/fixtures/gpui-p0-probe/license-files.json
```

结果 SHA-256：`a4ec2f06e949c83f1bb7ad5c3ed75810303ca5038e7ac326887c851bf568e619`。JSON `inputs` 固定输入清单、目标、host、锁哈希及各输入哈希；若缓存或清单改变，结果及哈希相应改变。临时 registry 可能被清理，复现依赖保有同一输入和缓存，发行前需单独保存来源和原文。

各输入中的相同包版本按来源合并，共 576 个包版本：Linux 504、Windows 396、macOS arm64 402、macOS x64 403。目标图含 Linux host 的 build 单元；出现在图中与实际链接、分发各自独立。四图均采用 crates.io 来源，包级 `license`、`license_file` 和 `checksum_sha256` 来自输入清单；`extracted.manifest` 和 `archive.manifest` 分别来自两侧的 `Cargo.toml`。本次各包声明、名称及版本与两侧 manifest 一致；四图均无包级 `license_file` 声明。

## 扫描方法与结果

- 对每个包分别读取 `registry/src/index.crates.io-1949cf8c6b5b557f/<name>-<version>/` 和 `registry/cache/index.crates.io-1949cf8c6b5b557f/<name>-<version>.crate`。归档仅流式读取，未解压。每侧列出匹配文件相对于包根的完整路径、SHA-256 和候选种类；归档本身还与输入清单中的 checksum 比对。
- 文件名大小写无关匹配 `license`、`licence`、`copying`、`notice`、`copyright` 或 `unlicense`，包括嵌套路径与字体名称前缀。该规则也会选中同名代码文件；`no_license_notice_candidates_in_*` 只表示规则未命中，逐文件原文是否存在、有效及适用仍待核。它未搜索 README 正文、文件头、其他命名的许可文本或网络来源。
- 候选资源包含常见字体、图片/图标、shader 扩展名，以及 `asset(s)`、`icon(s)`、`font(s)`、`shader(s)` 目录内文件；`vendor`、`vendored`、`third-party`、`third_party`、`thirdparty`、`3rd-party`、`external`、`extern`、`deps` 等目录内文件标记为 vendored 候选。规则完整实现见脚本，候选含测试数据，未对内容、实际引用或最终产物作判断。其他名称、嵌入二进制、生成文件与构建时下载资源仍需另查。
- 576 个包的解压目录和归档均存在；576 个归档哈希均与清单匹配；两侧所选路径/哈希的差异数为 0，manifest 的解析结果也一致。这里的比较仅覆盖上述候选文件，未比较其他全部源文件。未发现特殊文件或扫描错误；未缓存、不可读、特殊条目和校验异常在 JSON 各包状态中保留，重新扫描时按实际情况记录。
- 每侧各有 968 个许可/通知命名候选、2,011 个图片/图标候选、12 个字体候选、35 个 shader 候选、13 个 vendored 路径候选和 1,913 个资源目录候选；类别可以重叠。完整逐项路径及哈希见 JSON，未截断。
- 各侧均有 49 个包版本未命中许可/通知文件名规则，具体包名、版本及所属平台由 JSON 的 `no_license_notice_candidates_in_extracted` 和 `no_license_notice_candidates_in_archive` 精确列出；对应清单仍有包级许可声明。须逐一追索固定上游许可原文、文件头和适用范围，特别注意包内部分资源可能有独立许可。一个包出现候选文件也须核查声明的每个分支和文件级来源。

后续仍须按实际 release features、构建单元和发行物审查完整 SPDX 表达式、文件原文、版权/NOTICE、vendored 来源、字体图标 shader 及其各自许可。系统组件、Node、npm、SDK、插件及其他非此 Cargo 图依赖仍按 [重点审查](gpui-p0-license-review.md) 另行核验。本次未执行构建、GUI、认证或下载；只运行授权的离线静态扫描。
