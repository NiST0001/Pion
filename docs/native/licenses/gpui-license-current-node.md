# 当前 Node / SDK / PTY 许可静态盘点

本记录对应当前 `package.json`、`package-lock.json` 与本地只读源码，机读输入见 `native/licenses/node-selection.json`；哈希仅用于标识这些源文件与许可副本。当前没有选定或构建生产候选，发行许可、实际闭包及 SBOM 保留 G7 门。锁文件的非 dev 项含 Electron 前端、平台可选项和未使用项，机读清单统一标记为待分类输入；包声明的 SPDX 表达式与完整许可文本分列，存在文本也尚需逐项审查。

## 实际边界

`scripts/native-package.mjs` 的六个入口为 agent-sidecar、profile-sidecar、agent-runtime、policy-client、data-migration、diagnostic-sidecar；布局另含 GPUI 可执行文件、显式 Node、SDK 文件、共享 bundle 和其收据。计划的每个文件须显式列出来源、路径、版本、许可、来源声明、大小和哈希；`service/node_modules/` 的最终成员由候选文件及 production-dependencies 收据决定，当前源码并未枚举完整生产依赖。bundle 元数据、动态导入、SDK 插件/扩展和原生/WASM 载荷均需对实际候选补查。计划拒绝 Electron、Chromium、WebView、React、xterm 等匹配项；Electron 是现有对照宿主，Electron 构件及其 Chromium notice 属于该宿主的独立闭包。esbuild 等构建工具依实际输出与再分发情况分别审查，开发依赖的锁记录本身不证明进入原生运行时。

PTY 可明确选择 unavailable 或 candidate。`scripts/native-node-pty.mjs` 的 manifest 仅接受 `package.json`、可选 `LICENSE`、`lib/*.js` 与单一 `build/Release` 或对应目标 `prebuilds/<platform>-<arch>` 下文件；Unix 要求 `pty.node`、`spawn-helper`，Windows 要求 `conpty.node`、`conpty_console_list.node`，该目录内其他文件也可列入。上述白名单及最低必需文件并未证明特定路径具备全部运行依赖或许可；Windows 代码按系统版本和选项选择 ConPTY 或 winpty，实际候选内容、使用分支及平台执行另行验收。

## #72 离线补核

从本机 npm 内容缓存按 `package-lock.json` integrity 取并重算 SHA-512，核定 `pi-mcp` 1.4.0、`node-pty` 1.1.0、`quickjs-wasi` 3.6.2 和 `@silvia-odwyer/photon-node` 0.3.4 四份发布归档。`pi-mcp` 的 `package/LICENSES/modelcontextprotocol-typescript-sdk.txt` 摘要 `5e13dbbc1d120fc2a03cecde7c91424ae2d7de11b63d58ded2f4431e261ee50d` 与安装副本、仓库副本一致。另三份归档分别保留 `LICENSE` 及 `deps/winpty/LICENSE`、`LICENSE`、`LICENSE.md`。这是固定上游输入证据，实际动态载荷、补丁后 JS 与产品分发范围继续待[最终构件审查](gpui-license-artifact-audit.md)。

## 重点来源

- Node：`/usr/share/licenses/nodejs/LICENSE` 本机静态副本包含 Node.js、Joyent 与大量第三方文本，完整复制为 `native/licenses/node/node-system-LICENSE.txt`；`pacman -Qo` 静态包元数据标识此文件属于 `nodejs 26.13.1-1`。未来所选 Node 身份仍未知，须获取选定发行物匹配的完整 LICENSE / notices，并审查内置 SQLite 与其他第三方组件。`src/main/agent/tool-receipt-archive.ts` 使用 `node:sqlite`；当前锁与本地项目目录未见 `better-sqlite3`，未来实际闭包仍须核验。
- SDK：七个 `@earendil-works/pi-*` 包锁定 1.4.0。npm 版本元数据及本地 package.json 指向同一仓库对应目录；公开 tag `v1.4.0` 指向 commit `4a080252f06caf63a525d7873c5d94d3c23887e0`，各目录 package.json 与本地一致。七个公开 tarball 均核对 npm SHA-512 integrity、包内 package.json 与本地一致；包内缺各包自身 LICENSE，`pi-mcp` 带独立第三方 MCP 文本。该 tag 根 LICENSE 原文及 Mario Zechner 版权已复制至 `native/licenses/node/pi-1.4.0-LICENSE.txt`；MCP notice 保持独立。npm 元数据缺 gitHead，上述来源关联基于版本、仓库与包元数据，未逐字节证明每个构建产物来自该 commit。
- `node-pty` 1.1.0 声明 MIT，原文含 Christopher Jeffrey、Daniel Imms 和 Microsoft 的版权及许可，已完整复制。其 `deps/winpty/LICENSE` 为 Ryan Prichard 的 MIT 原文，已复制；Windows 预编译目录含 winpty DLL、agent 及 pty addon，其纳入与否取决于实际文件选择。
- ConPTY：此前本地二进制许可来源为 unknown。现只读核对 [Microsoft Terminal v1.23.12811.0 release](https://github.com/microsoft/terminal/releases/tag/v1.23.12811.0) 的 `Microsoft.Windows.Console.ConPTY.1.23.251008001.nupkg`，其 SHA-256 与 release 资产摘要一致；nuspec 声明 MIT、Microsoft 版权。x64/arm64 的 `conpty.dll`、`OpenConsole.exe` 各自与包内对应成员逐字节 SHA-256 一致，覆盖本地 `third_party/conpty/1.23.251008001/` 和 Windows prebuild 两处副本。release tag 指向 commit `96f13a15deed0f2a0e4fc5e8a66847b51c0e78db`，其 Microsoft MIT 许可原文复制至 `native/licenses/node/microsoft-terminal-v1.23.12811.0-LICENSE.txt`（换行规范化）；资产与四文件哈希见机读清单。其他 Windows 文件及 `.pdb` 单独审查，候选须逐文件核对，未核实的重分发文件排除。
- SDK 锁依赖 `quickjs-wasi` 3.6.2（声明 MIT）和 `@silvia-odwyer/photon-node` 0.3.4（声明 Apache-2.0）；原文已复制，WASM/内嵌第三方组件、NOTICE 与实际动态加载路径仍待候选核验。`node-addon-api` 7.1.1 的 MIT 全文已复制；头文件编译进原生 addon 时须结合实际产物审查，运行时单独携带与否待确定。

各副本的原始路径、SHA-256 和版权行见机读文件；锁条目的版本、声明表达式、下载来源、完整性、可见本地许可/NOTICE 路径及历史缺失状态均保留。本轮仅只读访问固定版本 npm 元数据、tarball、GitHub release 和源码；未执行候选、addon、CLI、probe、测试、构建或 GUI，也未读取真实 profile。实际 Node 许可对应、候选运行闭包逐项许可和最终 SBOM 保留 G7 门。
