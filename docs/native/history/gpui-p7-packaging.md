# P7：独立原生候选构件与四层审查

## 本轮交付与权限

本轮仅新增源实现、纯 fixture 回归及静态复核，未执行 types、测试、编译、依赖安装、Node probe、实际候选哈希、用户数据读取、GUI、网络、安装或发行。已有 Electron quality/release、electron-builder、package.json 与默认启动路径保持原状。

这是候选准备工具；G7 保持待验收。G4/G5/G6 联合 UI、数据导入/回退、完整进程树性能、字体/素材与完整依赖许可、来源/签名、真实平台/ABI/PTY/DLL、外部认证/模型/费用及安装/默认客户端切换均保留硬发行门。CI 成功仅签对应源码检查，工具始终输出 `release: blocked`，没有自动签署 G7 的入口。

## 独立布局

```text
candidate-new/
  native-runtime.manifest.json              # schemaVersion: 2；不含 source 绝对路径
  bin/pion-native[.exe]                     # 已提供的 GPUI 可执行字节
  node/bin/node | node/node.exe             # 显式所选 Node 字节
  service/
    agent-sidecar.mjs                       # Node 业务组合入口
    profile-sidecar.mjs                     # 独立设置入口
    agent-runtime.mjs                       # SDK RPC + factory + 原生命周期
    policy-client.mjs                      # 私有 policy 通道，保留导出
    diagnostic-sidecar.mjs                  # 原诊断握手
    data-migration.mjs                      # 显式离线维护 factory
    chunks/*.mjs                           # 同批共享模块
    node_modules/                          # 显式提供、逐文件列出的 SDK/生产依赖代码
  native-modules/node-pty/                  # 可选 P6 私有已准备构件（含自身 manifest）
  metadata/node-probe.json                  # 已收集的所选 Node identity
  metadata/bundle-receipt.json              # 单批构建 metafile + 每个输出 hash
  metadata/production-dependencies.json     # [{name,version,license}, ...]
  metadata/rust-dependencies.json           # 实际目标生产范围 [{name,version,license,checksum}, ...]
  metadata/license-evidence.json            # 逐组件 SPDX 选择、入包原文/source/offer 与 hash
  licenses/                                # 逐项提供许可说明
  assets/                                  # 明确提供、许可已记录的原生素材
```

独立候选排除 Electron、Chromium、Wry、CEF、WebKit、WebView2、WKWebView、React/DOM、xterm 前端资源及任何 auth/settings/credentials/home/profile/session 数据。Node runtime code、SDK 自身 package.json/代码与必要生产依赖可按 allowlist 提供；源依赖目录从未递归整包复制。SDK 动态加载所需文件继续逐项列入，闭包与 packed 范围留在审查收据中。

三平台、x64/arm64 可分别描述 manifest。当前 GPUI Cargo 配置仍为 Linux Wayland；Windows/macOS 的真实运行、GPU、PTY/helper/DLL 资格均为 unavailable/待验。二进制头只接受相应 ELF64、PE64 machine 或单架构 little-endian Mach-O64；universal/未知格式拒绝准备。头部检查与真实 ABI/平台兼容性分账。

## CLI：默认只读

以下命令仅示例，执行需另行授权：

```sh
node scripts/native-package-cli.mjs
node scripts/native-package-cli.mjs --config /absolute/plan.json
node scripts/native-package-cli.mjs --prepare --config /absolute/plan.json
node scripts/native-package-cli.mjs --check --candidate /absolute/candidate-new
node scripts/native-webview-audit.mjs
node scripts/native-webview-audit.mjs --config /absolute/audit-input.json
```

无参数只返回 pending，无候选 IO、OS 探测或当前进程扫描。默认 inspect 仅读显式配置并检查 metadata；候选源字节尚未调查。`--prepare` 仅复制已给字节，先完成全部 source snapshot/hash/metadata 校验，再独占创建新 output；已有目录、符号链接父路径、相交源目录、重复/大小写碰撞、未列文件/目录均拒绝。中途失败保留新建 partial 目录供人工检查，工具无自动删除、覆盖或重试。

Plan 顶层字段：

- `schemaVersion: 2`、`platform: linux|darwin|win32`、`arch: x64|arm64`、`output`（绝对新目录，父目录已存在）。
- `node: {version,modules,platform,arch,sha256}`：实际已收集 Node metadata，字段与 P6 identity 完全一致。工具从未启动候选 Node。`metadata/node-probe.json` 须精确匹配，真实性及单独获准的目标平台 probe/PTY smoke 继续保留门。
- `sdk: {version:"1.4.0",hostPatchVersion:1}`。
- `pty: {status:"unavailable"}` 或 `{status:"candidate",root:"native-modules/node-pty"}`。
- `files[]`：每项 `source` 绝对路径、`path` 受控相对路径、`size`、`sha256`、`executable`、`component`、`version`、`license`、`provenance`；`.node` 另带精确 `node` identity。缺实际版本/hash/许可/来源说明或使用 pending/unknown 占位时拒绝。

`component` 为 `gpui|node|sdk|service|native-module|license|metadata|asset`，各自限定上图目录前缀。根目录 `native-runtime.manifest.schema.json` 描述最终 manifest；运行时 semantic validation 额外核完整入口、来源/ABI、目录闭包与 cross-field 一致性。manifest 的来源/许可字段是提供者声明；prepare/check 另经 `native-license.mjs` 校验入包许可证据，外部来源、完整真实依赖图、权利与签名仍属发行门。

SDK 两个 rpc-client 文件严格逆向还原 `scripts/apply-sdk-patches.mjs` 的完整 patch，再核 pinned published preimage hash，核实际 SDK package/version；缺失、混合或额外修改均拒绝。第四条继承 FD、显式 Node executable、policy-client 导出和原 factory/lifecycle 保留。P6 artifact 复用 `checkNativeNodePty` 全量逐文件 hash、Node modules ABI、JS/addon/helper identity 校验；真实 require/PTY/DLL 仍需目标平台单独验证。

## 逐组件许可正文与源码携带

当前 schema 2 额外必需 `metadata/license-evidence.json` 和 `metadata/rust-dependencies.json`；缺新字段的旧候选拒绝准备/检查，历史收据保原版本。证据根为 `{schemaVersion:1,target:{platform,arch},components:[...]}`。每个 component 包含 `id/ecosystem/name/version/declared/selected/files/notices/sources`，cargo 另有实际归档 checksum；ecosystem 限 cargo/npm/runtime/project/asset。

- `declared/selected` 采用有界 SPDX AND/OR/WITH/旧 `/` 语法核真实分支；MIT+Unicode、NCSA 等 AND 不可省略。当前支持列表以 `native-license.mjs` 为准，未知许可拒绝。
- notices 按选中原子许可列 `{license,path,sha256}`，path 必须实际入包 `licenses/`，文本严格 UTF-8 非空、摘要匹配。shader 等额外第三方条款用同样引用并标 `supplemental:true`；额外通知与原选中条款并存，不替代原义务。
- sources 为实际入包原字节 `{path,sha256}`；MPL 当前仅接受 cargo：source 限 `licenses/sources/`、版本一致、与许可/offer 文件分开，至少一份 `.crate` gzip 原件摘要精确匹配该 package checksum；另需非空 sourceOffer 文本引用每个 source 路径，单给外链、许可正文或手填 passed 不放行。
- 所有运行代码文件需组件覆盖，npm 的真实 package.json 和两份依赖清单对齐 name/version/license，cargo 再核 checksum；Node runtime 组件须名为 node、采用 MIT 声明，并完整匹配选定 Node identity 及二进制摘要。SDK 文件按最近实际 package.json 的 npm 组件逐文件绑定，包文件不接受 service 重分类。独立字体/图片按路径和头部识别，改组件名仍拒绝。清单是否完整、source 是否对应真实改动仍由 G7 生产者/法律审核签收。
- 当前基线零独立随包素材/字体，asset 输入一律拒绝；已知历史诊断 PNG 的摘要无论类型均拒绝。libfuzzer-sys 0.4.13 的 NCSA/LLVM 适用关系、cbindgen 0.28.0 对应源码来源及 objc2 0.3.2 框架 Apple SDK 派生问题继续阻断对应候选条目，无 JSON 忽略开关。

源码资料与原文见 `native/licenses/README.md`、[许可处理](../licenses/gpui-license-closure.md)。该检查只约束证据一致性与携带，始终 release blocked，无自动法律或 G7 批准。本轮未运行新检查器/候选 CLI。

## 可选受控 Node 源构建

```sh
node scripts/native-package-cli.mjs --build --authorize-build --config /absolute/build-input.json
```

build-input 包含 `sourceRoot`、`output`（源树外的新目录）、精确 `node` identity。只有同时给出 `--build --authorize-build` 才导入现有 esbuild API；缺依赖直接失败。工具无 npm/cargo/electron-rebuild、下载、SDK patch 写入或默认客户端安装。CI 从未默认调用此入口。

所有 `NATIVE_ENTRIES` 在**同一个** ESM/splitting build 调用中构建，包依赖 external，内部模块共用 chunks。receipt 记录 metafile inputs/outputs/imports/exports 与输出 hash。准备阶段拒绝未列服务代码、缺失共享 chunk、剥离 policy 导出及多个输出重复承载同一源码 input，保护 completed receipt WeakSet、AsyncLocalStorage、私有 factory/工具来源 identity。receipt 是局部构建记录，真实性与动态 loader 闭包仍待完整审查。

候选保持原生产者所有权：GPUI Root → Node owner → SDK factory/RPC → 第四条私有 pipe；关闭仍等待原 producer、实际进程/stdio/FD 收口。这里仅装配原入口，未另造超时释放、截断关闭或运行证据。已提供独立候选 launcher，显式核 manifest/字节后把已核路径传给 GUI，见[启动与保旧安装提案](gpui-p7-launch-install.md)；默认安装切换未执行，GUI/真实退出及路径稳定性仍待验。

## 四层零 WebView 收据

`native-webview-audit.mjs` 的显式 JSON 输入形状：

```json
{
  "sources": [
    {"path":"/absolute/src/host/agent-sidecar.ts","category":"active-native","reason":"selected native entry"},
    {"path":"/absolute/docs/history.md","category":"documentation-history"},
    {"path":"/absolute/tests/removal.test.ts","category":"deletion-regression"},
    {"path":"/absolute/src/main/index.ts","category":"electron-comparison"}
  ],
  "dependencies": {
    "cargoMetadata":"/absolute/pre-collected-cargo-metadata.json",
    "productionManifests":["/absolute/candidate/service/node_modules/package/package.json"],
    "comparisonManifests":["/absolute/repository/package.json"]
  },
  "candidate":"/absolute/candidate-new",
  "runtime":{"snapshots":["/absolute/selected-process.json"],"pids":[]}
}
```

- **源码**：每文件 SHA/分类/提及单独记录；活动 JS/TS 用现有 TypeScript AST 找实际字面 import/export/require，注释和文档文字仅 review finding。Rust cfg/macro/build-script、动态 import、配置/交互始终保留未覆盖项。分类为调用者指定范围，完整活动闭包仍需审查者确认。
- **依赖**：读取显式预收集 Cargo metadata 的 resolved package names/features 与 Node 生产 package manifests；Electron 对照依赖分账，工具从未自动 cargo metadata/安装/联网。系统 linker/可选动态依赖及快照来源保 pending。
- **构件**：先核实际 allowlist/manifest/hash/入口/SDK patch/P6，然后逐文件报告版本、许可、来源、SHA。禁止组件名和可见嵌入身份产生 fail；archive magic/后缀保 packed-uncovered，压缩/加密内容与二进制链接闭包始终保 pending，避免字符串扫描冒充完整构件证明。
- **运行**：只读明确 `runtime.pids` 的 Linux `/proc/<pid>/{stat,exe,maps}`，核 startTime incarnation；或读取 `{pid,capturedAt,executable,mappings[]}` 显式快照。不枚举用户进程。缺平台/缺 child/path coverage、加载前后时间窗口保持 pending。显式 mappings 快照仍可能包含路径信息，交付前由用户确认。

任何未知层均为 pending，已知禁用组件为 fail；当前工具没有全局 pass/signed-G7 分支。真实完整 receipt 仍需源码/依赖/构件/运行之外的安装、布局、OAuth、错误路径及平台交互记录。

## 手动 CI

`.github/workflows/native-candidate.yml` 只有 `workflow_dispatch`，默认 `authorize_ci_dependencies:false` 跳过执行任务，scope 明确记录未提供构件及平台门。用户手动允许后，可选三平台 Node types/全领域 tests/native fixtures；Linux 另有锁定 Cargo all-target check/test（含 CI-only 依赖安装与缓存）。当前回归仅核 schema 2 声明与 semantic contract，尚无本轮执行收据。

Hosted runner 无本机绝对 source paths。可选 `candidate_artifact` + `candidate_run_id` 只读取同仓库已存在的显式 artifact；缺输入则 candidate job skipped。该 job 只做只读 hash/allowlist/四层局部审查，不执行下载的 Node/GPUI/addon。权限限 contents/actions read，checkout 不持久化凭据，无 repository secrets；下载使用内建只读 token，产出仅 scoped evidence artifact。既有 Electron quality/release 保持原链；无 push/tag/release/Pion install/default-client 切换。

## 对父任务的接口

- `native-package.mjs`：`NATIVE_ENTRIES`、`RELEASE_BLOCKERS`、`inspectNativePlan`、`prepareNativeCandidate`、`checkNativeCandidate`、`buildNativeService`、纯路径映射 `buildNativeArtifactLayout`、`validateNativeManifest`、`verifySdkPatch`、`verifyNativeBundle`、`verifyBinaryTarget`，以及窄路径/hash/候选读取 helper。
- CLI：`parseNativePackageArgs`、`nativePackageCli`。
- audit：`emptyAudit`、`auditSources`、`auditDependencies`、`auditArtifact`、`auditRuntime`、`auditNativeWebview`。
- fixture 回归源：`tests/native/native-package.test.mjs`。本轮仅静态审阅，所有执行门保留。
