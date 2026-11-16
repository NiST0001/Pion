# GPUI P0：Node、PTY 与 pi SDK 许可盘点

状态：只读证据盘点；**发行许可签收待完成**。核查时间：2026-11-02 UTC。依据 [Node 设计](../history/gpui-p0-node-design.md) 与工作树 `package-lock.json`（lockfileVersion 3，SHA-256 `b966cf135564bd291130b218da559277f694834563993aacde656ba8536eee66`）；该哈希用于定位本次锁快照，重新解析时须先核对。本文提供工程证据及后续门，法律判断由发行负责人及必要的法律顾问完成。

## 范围和算法

- 两个入口为锁路径 `node_modules/node-pty` 1.1.0 与 `node_modules/@earendil-works/pi-coding-agent` 1.4.0；根 `package.json` 的 node-pty 范围为 `^1.1.0`，本次精确版本取锁条目。Node v24.22.2 为设计候选，独立于 npm 锁图。
- 从上述入口沿各锁条目 `dependencies` 和 `optionalDependencies` 递归；每条边先找该包下 `node_modules/<name>`，再逐级向上找父级 `node_modules/<name>` 直至根。按锁路径去重，保留嵌套副本；共 123 条不同路径、248 条已解析边，0 条上述类型的边缺少锁条目。包含生产依赖引入的 `@types/*`，未按名称推定其交付与否。未执行 semver 或平台安装解算；peer 依赖另列，未递归扩展 peer 边；排除根项目其他依赖、devDependencies、平台工具链和运行时动态获取项。
- 锁中该范围无 optional 标记的条目；平台过滤、optional 安装失败、peer 自动安装或实际源码打包裁剪均可能改变最终图。下列为**锁元数据中的许可声明**，并非逐包已检出的许可正文或最终产品 SBOM。每项写作 `锁路径去掉前缀 node_modules/@版本`，包含内层 `node_modules/` 者保留完整相对路径。每条锁记录本身给出 `resolved` 与 `integrity`，供逐项追踪；除下节五个 npm 包外，公开发布包许可证和 NOTICE 在本次**未获取**。
- Peer 边未加入遍历：必需 peer `marked-cjk-friendly → marked >=15` 已指向根 `marked@18.0.11`；可选 peer 中 `openai → @aws-sdk/credential-provider-node、@smithy/signature-v4、undici、ws` 已有本范围锁条目。其余声明为 `@anthropic-ai/sdk → zod`、`@google/genai → @modelcontextprotocol/sdk`、`openai → @smithy/hash-node、zod`、`proxy-agent-negotiate → kerberos`、`ws → bufferutil、utf-8-validate`；依同样查找规则无对应锁路径。peer 版本范围和兼容性未验证，其他安装方案可能引入额外包。

## 锁图清单：许可证字段，按声明分组

- **MIT（63 路径）**：`@anthropic-ai/sdk@0.129.0`、`@babel/runtime@7.29.7`、`@earendil-works/pi-agent-core@1.4.0`、`@earendil-works/pi-agent-core/node_modules/typebox@1.3.27`、`@earendil-works/pi-ai@1.4.0`、`@earendil-works/pi-ai/node_modules/agent-base@9.0.0`、`@earendil-works/pi-ai/node_modules/http-proxy-agent@9.1.0`、`@earendil-works/pi-ai/node_modules/https-proxy-agent@9.1.0`、`@earendil-works/pi-ai/node_modules/typebox@1.3.27`、`@earendil-works/pi-codemode@1.4.0`、`@earendil-works/pi-coding-agent@1.4.0`、`@earendil-works/pi-coding-agent/node_modules/typebox@1.3.27`、`@earendil-works/pi-mcp@1.4.0`、`@earendil-works/pi-telemetry@1.4.0`、`@earendil-works/pi-tui@1.4.0`、`@stablelib/base64@1.0.1`、`@types/node@24.13.3`、`@types/retry@0.12.0`、`agent-base@7.1.4`、`balanced-match@4.0.4`、`base64-js@1.5.1`、`bignumber.js@9.3.1`、`bowser@2.14.1`、`brace-expansion@5.0.12`、`chalk@6.0.0`、`cross-spawn@7.0.6`、`data-uri-to-buffer@4.0.1`、`debug@4.4.3`、`extend@3.0.2`、`fetch-blob@3.2.0`、`formdata-polyfill@4.0.10`、`get-east-asian-width@1.6.0`、`https-proxy-agent@7.0.6`、`ignore@7.0.8`、`jiti@2.7.0`、`json-bigint@1.0.0`、`json-schema-to-ts@3.1.1`、`jwa@2.0.1`、`jws@4.0.1`、`marked@18.0.11`、`marked-cjk-friendly@0.1.2`、`ms@2.1.3`、`node-addon-api@7.1.1`、`node-domexception@1.0.0`、`node-fetch@3.3.2`、`node-pty@1.1.0`、`p-retry@4.6.2`、`partial-json@0.1.7`、`path-key@3.1.1`、`proper-lockfile@4.1.2`、`proper-lockfile/node_modules/retry@0.12.0`、`proxy-agent-negotiate@1.1.0`、`quickjs-wasi@3.6.2`、`retry@0.13.1`、`safe-buffer@5.2.1`、`shebang-command@2.0.0`、`shebang-regex@3.0.0`、`standardwebhooks@1.1.1`、`ts-algebra@2.0.0`、`undici@8.10.2`、`undici-types@7.18.2`、`web-streams-polyfill@3.3.3`、`ws@8.22.0`。
- **Apache-2.0（36 路径）**：`@aws-sdk/client-bedrock-runtime@3.1127.0`、`@aws-sdk/core@3.978.5`、`@aws-sdk/credential-provider-env@3.972.76`、`@aws-sdk/credential-provider-http@3.972.78`、`@aws-sdk/credential-provider-ini@3.973.21`、`@aws-sdk/credential-provider-login@3.972.83`、`@aws-sdk/credential-provider-node@3.972.88`、`@aws-sdk/credential-provider-process@3.972.76`、`@aws-sdk/credential-provider-sso@3.973.20`、`@aws-sdk/credential-provider-sso/node_modules/@aws-sdk/token-providers@3.1155.0`、`@aws-sdk/credential-provider-web-identity@3.972.82`、`@aws-sdk/eventstream-handler-node@3.972.38`、`@aws-sdk/middleware-eventstream@3.972.33`、`@aws-sdk/middleware-websocket@3.972.58`、`@aws-sdk/nested-clients@3.997.50`、`@aws-sdk/signature-v4-multi-region@3.996.49`、`@aws-sdk/token-providers@3.1127.0`、`@aws-sdk/types@3.975.0`、`@aws-sdk/xml-builder@3.972.41`、`@aws/lambda-invoke-store@0.3.0`、`@google/genai@2.21.0`、`@silvia-odwyer/photon-node@0.3.4`、`@smithy/core@3.36.2`、`@smithy/credential-provider-imds@4.5.2`、`@smithy/fetch-http-handler@5.8.0`、`@smithy/node-http-handler@4.12.1`、`@smithy/signature-v4@5.7.4`、`@smithy/types@4.19.0`、`ecdsa-sig-formatter@1.0.11`、`gaxios@7.3.1`、`gcp-metadata@8.1.2`、`google-auth-library@10.9.1`、`google-logging-utils@1.1.3`、`grok-mermaid@0.2.3`、`long@5.3.2`、`openai@7.19.0`。
- **BSD-3-Clause（13 路径）**：`@earendil-works/pi-coding-agent/node_modules/highlight.js@10.7.3`、`@protobufjs/aspromise@1.1.2`、`@protobufjs/base64@1.1.2`、`@protobufjs/codegen@2.0.5`、`@protobufjs/eventemitter@1.1.1`、`@protobufjs/fetch@1.1.1`、`@protobufjs/float@1.0.2`、`@protobufjs/path@1.1.2`、`@protobufjs/pool@1.1.0`、`@protobufjs/utf8@1.1.2`、`buffer-equal-constant-time@1.0.1`、`diff@8.0.4`、`protobufjs@7.6.6`。
- **ISC（7 路径）**：`graceful-fs@4.2.11`、`hosted-git-info@9.0.3`、`isexe@2.0.0`、`semver@7.8.5`、`signal-exit@3.0.7`、`which@2.0.2`、`yaml@2.9.0`。
- **BlueOak-1.0.0（2 路径）**：`hosted-git-info/node_modules/lru-cache@11.5.2`、`minimatch@10.2.6`。
- **Unlicense（1 路径）**：`fast-sha256@1.3.0`。**0BSD（1 路径）**：`tslib@2.8.1`。

## 公开发布包与二进制证据

下表 npm 归档均只在内存读取，SHA-512 与各自锁条目 integrity 一致；SHA-256 为本次观察值，未建立签名信任链。许可证文件名称检查针对归档成员名含 `license`、`licence`、`notice`、`third_party`、`third-party`、`copying` 的末段，附加检查了二进制后缀；其他文件中可能存在声明。

| 来源与 SHA-256 | 已观察内容 | 仍待处理 |
| --- | --- | --- |
| [node-pty 1.1.0](https://registry.npmjs.org/node-pty/-/node-pty-1.1.0.tgz) `c7517f19083ddcb05f276904680eb2b11a6b5ecab778b8e4e5685a6d645b3f60` | package.json MIT；`package/LICENSE` 为 MIT 文本；`package/deps/winpty/LICENSE` 为 Ryan Prichard 的 MIT 文本。归档含 darwin arm64/x64 `pty.node` 和 `spawn-helper`、Windows arm64/x64 `.node`、winpty DLL/agent 及 ConPTY DLL/OpenConsole；也含 `third_party/conpty/1.23.251008001/` 二进制。未见 `prebuilds/linux`。 | 核对实际采用构件及各二进制 provenance、第三方文本和再分发权，特别是 ConPTY/OpenConsole；归档内上述文件名扫描未发现其专属 LICENSE/NOTICE，需上游对应版本证据。源码重编的依赖、工具链、输出与预构建分别审核；Linux 另查系统动态库与链接方式。 |
| [node-addon-api 7.1.1](https://registry.npmjs.org/node-addon-api/-/node-addon-api-7.1.1.tgz) `b10455d15a977c0cd17a1cb0eb679e03d939f8ef8d4302eb33e1f78dacc71f82` | package.json MIT，含 `package/LICENSE.md` MIT 文本。 | 记录实际 headers/编译产物及随包文本。 |
| [pi-coding-agent 1.4.0](https://registry.npmjs.org/@earendil-works/pi-coding-agent/-/pi-coding-agent-1.4.0.tgz) `d155c16ef6fa00960fbf58b2911536e80b05f33700e0b14fbd08967ede0c7428` | package.json MIT；归档文件名扫描未找到 LICENSE、NOTICE 等文件；含 `dist/bundle/` chunks 和示例 `doom.wasm`。 | 获得对应发布来源的准确版权及 MIT 正文，追踪 bundle 已嵌入第三方与示例/资源是否随包；SDK 补丁另记变更和许可证。仅有 package.json 字段还不足以交付完整归属。 |
| [quickjs-wasi 3.6.2](https://registry.npmjs.org/quickjs-wasi/-/quickjs-wasi-3.6.2.tgz) `f1f4349f19a2d849e33ea0ae9bec2e7062b8839f4eceb17c9051ddbaa2720982` | package.json MIT，`package/LICENSE` 为 Vercel MIT 文本，含 `quickjs.wasm`。 | 确定 WASM 内第三方来源、许可及构建配置，核对附带版权文本；JS 包级许可字段覆盖范围须审查。 |
| [photon-node 0.3.4](https://registry.npmjs.org/@silvia-odwyer/photon-node/-/photon-node-0.3.4.tgz) `5a23015c1cd2c38e3c492dd96929985247b92f52d2ff0fb948d29edca52bc50a` | package.json Apache-2.0，含 `package/LICENSE.md` Apache 2.0 正文和 `photon_rs_bg.wasm`。文件名扫描未发现 NOTICE。 | 核 WASM 构件第三方和对应 NOTICE，判断最终是否分发。 |

[Node v24.22.2 源码 LICENSE](https://raw.githubusercontent.com/nodejs/node/v24.22.2/LICENSE) 已只读获取，SHA-256 `5888dbb9a1d2b18f2c3e6c5f6af1b39de658372b402a0577b002777f14c62ace`；开头为 Node.js MIT 许可，全文还汇集第三方许可。该源码文本的存在提供审查入口；实际 Linux/macOS/Windows 归档内文件、静态或动态链接依赖、npm/corepack 是否随包及 NOTICE 未核，目标二进制亦未下载、验签或验摘要。以最终归档和所选分发内容逐架构确认，不把 Node 主项目 MIT 简化为整包单一许可。

## 发行前实质未决及动作

1. 以实际每平台构件、sidecar/CLI/shared chunks、SDK 补丁、Node、PTY 原生模块、helper、WASM 和系统库生成构件级 SBOM，记录源归档与最终制品摘要；将其中嵌入、裁剪、静态及动态链接映射到相应原文。Electron 旧路径中的 asar 解包与 GPUI 实际布局独立验证；npm CLI、插件管理器、外部 Git/shell/MCP 及用户插件依实际交付边界单列。当前目录、清单和锁图均未证明最终产品图完整。
2. 获取本次未取的各发布包版权及许可原文、适用 NOTICE、嵌入文件及第三方清单；优先解决 SDK 发布包缺少独立许可证文件、ConPTY、QuickJS 与 photon WASM 的来源及授权。对源码构建和上游预构建分开核来源、修改和附带义务。
3. 发布包按实际适用条款提供版权、许可证及第三方归属；Apache-2.0 条款涉及许可证副本、变更说明、适用 NOTICE 等，按每个真实构件和原 NOTICE 判断。MIT、BSD、ISC、Blue Oak、Unlicense、0BSD 等须逐份核原文及适用要求；本表许可名称无需替代原文或版权人。确定用户可获得第三方文档的安装路径并检查打包保留结果。
4. Node 候选实际发布包、签名信任链、构建选项和版本更新按设计文档及发行门审查。各平台缺证据部分保持未签收；完整产品其他 GPUI/Rust、字体、图标、资源及依赖许可由对应清单另行覆盖。

本次未安装、构建、测试、启动 GUI、认证或调用模型，未读取用户配置、凭据或用户数据；网络访问限上述公开 tarball 和 Node 源码许可证。此盘点未构成最终许可批准。
