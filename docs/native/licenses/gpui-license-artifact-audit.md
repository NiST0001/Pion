# #72 原生随包许可审查：待最终构件

离线查阅当前源码、锁、仓库通知副本及本机 Cargo / npm 缓存。**未取得最终原生包，#72 保持阻塞**。工作树未发现 `native-runtime.manifest.json` 或相应独立候选目录；`out/.pion-native-build-*` 是开发编译暂存。无最终包的路径、目标、SHA-256 或解包清单。下列静态结果不签收实际随包字节。

| 范围 | 当前证据及携带要求 |
| --- | --- |
| Pion 与图形 | `native/gpui` 直接引用 `pion-ui`、`pion-raytrace-lab`，两库的 MIT 文件与根 `LICENSE` 字节相同。独立 raytrace 窗口/bin 需单列，GPUI 链接 renderer 库不会自动携带独立 bin。`lens_preview.rs`、`background.rs`、`fog_flow.rs`、`panel_gpu.rs` 的 WGSL 是编译输入，保项目声明和现有标头；`lens_optics.wgsl.orig` 非活动引用，源包排除临时备份。 |
| GPUI WGPU fork | GPUI 的 `[patch.crates-io]` 选 `native/gpui-wgpu`，无 registry checksum；用本地源码快照标识，发布 precursor checksum 只标来源。实际 `shaders.wgsl`、`shaders_subpixel.wgsl` 已修改，新 `text_outline.wgsl` 加入 shader assembly。缓存 precursor 的 Apache 文本与 fork 相同；携带 Apache 正文和 `shaders.wgsl` 所保留的 Microsoft Terminal MIT 补充通知（固定代码链接及仓库已有副本；该固定提交的原许可链继续复核）。见 `native/licenses/assets-selection.json`。 |
| 目标锁图 | GPUI 674 行包项（4 path、670 registry）；raytrace 148 项（2 path、146 registry），按 name/version/checksum 比较，后者全部存在于 GPUI lock。旧 `rust-selection.json` 的 `gpui-pre-wgpu` registry 行只用于 precursor。对本地缓存 archive 核实际锁 checksum，确认 `wgpu`/`wgpu-core`/`wgpu-hal`/`naga` 30.0.1、`cosmic-text` 0.19.0 为 `MIT OR Apache-2.0`，`gpui-base` 0.8.1、`alacritty_terminal` 0.26.0 为 Apache-2.0，`zune-jpeg` 0.5.15 为 `MIT OR Apache-2.0 OR Zlib`；所核归档带相应正文。`naga` 在独立 raytrace 的 dev-dependencies 亦出现，其实际生产范围还需核 wgpu 传递依赖，不按直接声明删除。 |
| Wayland 文件级通知 | `wayland-protocols` 0.32.13 包级 MIT 漏 `protocols/COPYING` 和 xdg-shell XML 的单独版权条款（含 Samsung）；raytrace 独立窗口与 GPUI Wayland 都引用 xdg-shell。GPUI 另引用 `wayland-protocols-wlr` 0.3.12 的 layer-shell；保留其 XML 条款原文，独立于 crate MIT。`wayland-protocols-plasma` 0.3.12 虽在 Cargo manifest 声明 MIT，实际 KDE blur XML 标注 `LGPL-2.1-or-later`。`gpui-pre-linux` 0.3.10 的 Wayland `client.rs` / `window.rs` 直接引用 blur bindings。XML 进入 scanner 生成流程；生成代码是否适用、实际链接字节及对应义务尚未确认。候选保守拒绝当前 Linux GPUI/Plasma scope；提供实际排除证据或独立厘清生成代码与再分发义务前，不用 crate MIT 放行。原文、成员路径和各级摘要见 `native/licenses/assets/wayland-notice-sources.json`；其他实际使用的 XML（含 viewporter 等）仍须逐项核查。 |
| Node / SDK / PTY | 只认最终所选 Node 版本、ABI、来源和摘要对应的完整 Node/第三方文本（含内置 SQLite 等）。`pi-mcp` 1.4.0 本地 `LICENSES/modelcontextprotocol-typescript-sdk.txt` 与仓库副本摘要一致，独立携带 Pi 根 MIT 与该原文；修补后的实际 SDK、插件/dynamic imports、QuickJS WASM 和 photon 載荷继续按最终文件审查。若选 PTY，核 addon/JS/helper 及平台 DLL，分别将 node-pty、winpty、已选 ConPTY 原文绑定到实际成员；`unavailable` 不应携带 PTY 字节。 |
| 字体、图片、系统与工具链 | `.with_assets(())` 位于 `glass_window.rs`；运行时系统字体及显式用户媒体、本机 FFmpeg/ffprobe 为外部输入。fork 字库 include 在 `#[cfg(test)]`；`cosmic-text` 归档内有示例/测试字体，禁止用整包复制误带。旧 VT、未授权诊断 PNG、临时 emoji、Electron logo 都不作当前素材输入。系统 Wayland/Vulkan/驱动、libc 与 rustc/std、compiler-builtins、linker、esbuild 分别记录：主机依赖、纯构建工具、生成/静态带入代码、或随包文件，按实际链接/分发核适用版本及许可。 |

## 随包门禁与精确交接

`native-license.mjs` 共用候选字节校验，`native-notice-audit.mjs` 对已声明的特定组件拒绝缺失或错配的通知摘要。WLR 文件项写 `attributions: [{path,sha256}]`，实际文件仍列 `licenses/`；它不代替所选 SPDX 分支的 notices。Microsoft 与 MCP 通知用 `supplemental:true`，对应 Apache/MIT 或根 MIT 都须携带。Pion 本地 path crate 和 WGPU fork 可用 `ecosystem: project`；发布 precursor 的 registry checksum 不应用于 fork。门禁依赖实际组件身份；遗漏生产清单行仍须用真实编译/链接图发现，所有成功路径保持 `release: blocked`。

交接所缺：

1. **最终构件及其展开字节**：指定平台/arch、最终原生归档或安装包绝对路径与 SHA-256、对应展开目录、逐文件 allowlist/hash 和 `native-runtime.manifest.json`。收齐真实 GPUI、显式 Node、六入口/chunks、SDK 和实际 PTY 选择、`metadata/{node-probe,bundle-receipt,production-dependencies,rust-dependencies,license-evidence}.json` 及实际 `licenses/`。候选目录与最终封装分开核验；如分发源包、调试符号或安装器/下载资产，提供各自摘要和成员清单。
2. **同一构件的闭包证据**：实际 target/features、Rust 编译单元/链接输入（含本地补丁和工具链）、动态库与外部组件、SDK/Node/WASM/原生模块版本来源与最终 SHA 的映射、SBOM。确认测试/示例字体、历史素材等确实排除。适用 MPL 时提供实际 covered source/修改与入包取得说明；核最终包内完整 notices 及用户可取得性。
3. **独立再分发与批准**：解决 KDE blur XML/生成 bindings，及实际选入的 libfuzzer、cbindgen、Apple SDK 等旧待审项；只对确实随包或嵌入者处理再分发，主机工具分账。来源/签名及最终法律与发行批准均未给出。

本轮执行范围：静态源码/缓存对照与摘要；未运行测试、构建、候选、安装或发布，未联网。
