# GPUI P0：终端联合图许可证声明与归档文件名盘点

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](../history/gpui-p0-decision-record.md)。

本记录对照 [GPUI-only 图](gpui-p0-license-evidence.md)、[macOS 图](../history/gpui-p0-macos-evidence.md)与 [GPUI + alacritty 联合探针](../history/gpui-p0-terminal-probe-evidence.md)当时的锁；后续仅加入已有 `serde_json` 版本的测试依赖边，当前锁见[直接回放记录](../history/gpui-p0-terminal-replay-evidence.md)。这是 Linux 主机上的四个 Cargo 目标解析视图，保留 normal + build 边；本地探针根包排除。完整逐包结果、各目标增减、版本集合、原始输入哈希及归档候选路径见 [`licenses-summary.json`](../../../tests/fixtures/gpui-p0-terminal-probe/licenses-summary.json)，SHA-256 `10eeefcc17256d1f89e2592051101709833efb45727f14826b01111adc1fe6de`。

## 结果与风险判断

| 目标 | GPUI-only 第三方包版本 | 联合图 | 联合图新增版本 | 移出版本 | 归档未找到许可或通知文件名候选 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux x86_64 | 504 | 510 | 7 | 1 | 23（原图 23） |
| Windows x86_64 | 396 | 402 | 7 | 1 | 20（原图 20） |
| macOS arm64 | 402 | 408 | 7 | 1 | 40（原图 40） |
| macOS x86_64 | 403 | 409 | 7 | 1 | 40（原图 40） |

四图合并去重后有 584 个第三方名称/版本；49 个归档无文件名候选，与原有 49 个包版本集合一致，详见[既有来源核查](gpui-p0-license-missing.md)。每个目标联合图的第三方 `license` 字段均非空，`license_file` 均为空；后者仅为 metadata 的字段状态。共同名称/版本的 license 声明相比对应原图均未变化。

**初步风险：声明层面未发现新的强制 copyleft 许可类别，也未发现新增的无许可文件名候选包。仍有实质待办：**新引入 Apache-2.0 声明及 LLVM exception 等选项需要结合实际许可证原文、版权、NOTICE、适用文件与发行方式审核；文件名命中只提供候选，本次未读原文。联合图并未消除原 GPUI 的 MPL-2.0、GPL 可选分支、Unicode/组合条款、资源与原文缺口等已知风险。此判断限定本次图和元数据，完整依赖或最终发行风险仍未知。

## 完整新增包版本及声明

下表是四个目标各自联合图减去对应 GPUI-only 图后取并集；目标缩写 L=Linux、W=Windows、A=macOS arm64、X=macOS x86_64。版本变更导致的新增版本也保留在表中。许可证字符串为 Cargo metadata 原文，`OR` 与 `WITH` 保留原样，未作许可选择。

| 包版本 | 新增于目标 | license 原文 | 归档中的文件名候选 |
| --- | --- | --- | --- |
| `alacritty_terminal 0.26.0` | L W A X | `Apache-2.0` | `LICENSE-APACHE` |
| `cursor-icon 1.2.0` | L W A X | `MIT OR Apache-2.0 OR Zlib` | `LICENSE-APACHE`, `LICENSE-MIT`, `LICENSE-ZLIB` |
| `home 0.5.12` | L W A X | `MIT OR Apache-2.0` | `LICENSE-APACHE`, `LICENSE-MIT` |
| `miow 0.6.1` | W | `MIT OR Apache-2.0` | `LICENSE-APACHE`, `LICENSE-MIT` |
| `rustix-openpty 0.2.0` | L A X | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | `COPYRIGHT`, `LICENSE-APACHE`, `LICENSE-Apache-2.0_WITH_LLVM-exception`, `LICENSE-MIT` |
| `signal-hook 0.4.6` | L A X | `MIT OR Apache-2.0` | `LICENSE-APACHE`, `LICENSE-MIT` |
| `unicode-script 0.5.9` | L W A X | `MIT OR Apache-2.0` | `LICENSE-APACHE`, `LICENSE-MIT` |
| `vte 0.15.0` | L W A X | `Apache-2.0 OR MIT` | `LICENSE-APACHE`, `LICENSE-MIT` |
| `windows-sys 0.59.0` | W | `MIT OR Apache-2.0` | `license-apache-2.0`, `license-mit` |

各候选均仅按归档文件名命中，尚未知其是否包含完整适用原文、版权及所需通知。上表各包均未发现名称匹配 `notice` 的常规文件；嵌入正文或其他名称下的通知仍未知，也未判断是否需要独立 NOTICE。每个归档的 SHA-256 已与联合锁校验一致。

### 版本集合变化

- 四目标均由 `unicode-script 0.5.8` 变为 `0.5.9`；两版本的 metadata 声明均为 `MIT OR Apache-2.0`。这是独立重解析带来的版本变化，全文和资源差异尚待核验。
- Windows 原图有 `windows-sys 0.61.2`，联合图同时有 `0.59.0` 和 `0.61.2`；并非替换。两版本声明均为 `MIT OR Apache-2.0`。
- 四目标各自移出版本仅为 `unicode-script 0.5.8`。差集按目标计算，并非声称所有新增包都单独由终端直接引入。

## 方法和边界

1. 联合锁 `tests/fixtures/gpui-p0-terminal-probe/Cargo.lock` SHA-256 为 `36235e752a9e47bcaae942e0f28a2ccab6344bcc4835f5c896cfb21b60b0a0ac`；原锁 `tests/fixtures/gpui-p0-probe/Cargo.lock` 为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。两个锁的名称+版本在各自锁内唯一。原图使用仓库现有四份 `licenses-*.json`，其目标与原锁哈希逐项核对。
2. 从 `/tmp/pion-gpui-p0.c2w4nWKX/terminal-probe` 已保存的 `tree-<target>.log` 与 `metadata-<target>.json` 读取数据；Windows 树使用成功的 `tree-x86_64-pc-windows-msvc-online.log`，此前离线树为空且失败。此处只读取既有文件，未发起网络请求或运行 Cargo。树每行以名称、精确版本去重，忽略重复及 proc-macro 等后缀；按树筛 metadata，而非把 metadata 的所有解析包视为目标图。
3. 每个包按名称、版本关联 metadata 与联合锁，核对 registry source 和非空锁 checksum；跨目标声明须一致。macOS arm64 树中的 host 依赖 `core_detect 1.0.0` 在该目标过滤 metadata 中缺失，使用同一联合探针 Linux metadata 的精确名称/版本、source 匹配项；这与[原 macOS 盘点](../history/gpui-p0-macos-evidence.md)的 host 补项边界一致。每个包的实际 metadata 来源记入 JSON。树节点去重后剔除 `pion-gpui-p0-terminal-probe 0.1.0`，该实验根包自身无 license 声明。
4. 对四图合并后的 584 个包，逐项读取隔离 Cargo registry 的 `cache/index.crates.io-1949cf8c6b5b557f/<name>-<version>.crate`，整包 SHA-256 与锁 checksum 比对，扫描 tar 中常规文件 basename 的大小写不敏感 `license|licence|copying|notice|copyright|unlicense`，保存相对路径；不解压、不读取候选正文。异常路径、重复或特殊归档成员使该包归档状态记为未知。本次 584 个归档均存在、校验相符且扫描成功。`no_filename_candidates` 仅表示此筛选未命中，缺失归档/扫描异常则记为 null，绝不等同于未发现。
5. 每目标以名称+版本集合做增减；同名称的版本集合独立对比，避免将并存新版本说成替换。完整共同包声明、各目标计数、旧版本、归档状态及文件名列表均保存在 JSON；各目标有交集，计数勿相加。输入树、metadata 与原图文件的 SHA-256 存于 JSON，临时目录可能被系统清理。

`license` 是作者声明，文件名是线索；实际许可全文、文件级版权、第三方源码及通知需要分别核验。字体、图标、生成数据、vendored/native 库、系统库、Node/PTY、构建工具及最终分发资产独立盘点；图中的 host/build 与 target 编译单元可能合并，图节点也未证明实际链接或发行。此记录未作法律意见、许可兼容或发行批准；G0 许可门继续待完成。

本次仅执行隔离缓存和仓库文件的只读解析、哈希与静态盘点，生成上述两份证据；未运行构建、测试、GUI、认证、模型或联网，也未访问用户配置和凭据。既有 Linux 编译、合成测试及其他平台未编译状态见联合探针证据。
