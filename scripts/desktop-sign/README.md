# Oneiron 可选签名与公证

在目标系统的签名机上使用 Node ≥ 22.19。按[本机装配](../desktop-package/README.md)生成新的 `oneiron-stage`，先省去 `--installer`，核对来源、架构、许可和内容。顺序为 **签目录 → 制作介质 → 签介质 → macOS 公证**。已有介质可直接用 `--media`，只处理外层。内层变更需要重新制作介质。

下列 `sign.mjs` 示例默认干跑，只读本地目录并列出命令，不查询证书或联系服务。核对后，单独给获准执行的步骤追加 `--execute`。签名原地改写文件、联网请求时间戳；公证会向 Apple 上传整个 DMG，须另获上传授权。脚本仅接收已配置的公开名称，不接受私钥、证书文件或口令。输出保留 `release: blocked`，安装、实机验证、许可和发布单独处理。

## Windows / Authenticode

准备 Windows SDK 的 `signtool.exe` 和 Inno Setup 6.3+ 的 `ISCC.exe`，加入 PATH。`--identity` 填当前用户个人证书库（`My`）中能唯一匹配代码签名证书的主题名；`--timestamp` 替换成签发机构提供的 RFC 3161 地址。示例地址仅为占位。

```powershell
$sign = @('--identity', 'Example Organization', '--timestamp', 'https://tsa.invalid')
node scripts/desktop-sign/sign.mjs --stage oneiron-stage @sign
# 内层实际签名通过后，在 oneiron-stage 中执行 ISCC.exe Oneiron.iss，再回仓库根目录。
node scripts/desktop-sign/sign.mjs --media 'oneiron-stage/Oneiron-<版本>-windows-<架构>-setup.exe' @sign
```

目录步骤处理 `oneiron/bin` 直属的自有 EXE 和 DLL，保留第三方 Node、PTY 和智能体运行包原签名，请另行核验。介质步骤只签选定的安装程序。每次签名使用 SHA-256 摘要和时间戳，随后 `signtool verify /pa /all /v`。Inno 生成的卸载程序签名需单独配置。

## macOS / Developer ID

准备含 `clang`、`notarytool` 和 `stapler` 的 Xcode 工具链。钥匙串内预备 Developer ID Application 身份。公证另在签名机上按 Apple 指引预存 `notarytool` 钥匙串配置，脚本只用配置名。

```sh
identity='Developer ID Application: Example Team (TEAMID)'
dmg='oneiron-stage/Oneiron-<版本>-macos-<架构>.dmg'
node scripts/desktop-sign/sign.mjs --stage oneiron-stage --identity "$identity"
# 内层实际签名通过后制作 DMG，见下文。
node scripts/desktop-sign/sign.mjs --media "$dmg" --identity "$identity"
node scripts/desktop-sign/sign.mjs --media "$dmg" --notarize --keychain-profile 'Oneiron Release'
```

- 目录步骤将暂存的 `Contents/MacOS/oneiron-launcher` Shell 入口换成与 GPUI 同架构的 [Mach-O 启动器](launcher.m)，仍转交随包 Node 和 `desktop-package/launch.mjs`。按从内到外的顺序重签资源目录内的 Mach-O（含 Node、PTY 和随包工具）、GPUI 与 `Oneiron.app`，逐个验证，最终深度验证应用包。启用 Hardened Runtime，仅 Node 使用 [JIT 权限](node.entitlements.plist)。提前核对第三方重签许可、原有权限与实际加载的库。
- 制作介质：在 `oneiron-stage` 内建立 `ln -s /Applications image/Applications`，再运行 `hdiutil create -volname Oneiron -srcfolder image -format UDZO 'Oneiron-<版本>-macos-<架构>.dmg'`，回仓库根目录签 DMG。文件名中的版本和架构替换为实际值（`arm64` 或 `x64`）。
- 公证步骤先验证 DMG 签名，执行 `notarytool submit --wait`，仅在结果为 `Accepted` 后执行 `stapler staple` 和 `validate`。中断时先从 Apple 查询原提交。已确认同一 DMG 获批后，可用 `node scripts/desktop-sign/sign.mjs --media "$dmg" --staple` 单独计划贴票和验证，执行时需联网获取票据，无重复提交。最后另验离线 Gatekeeper、首次启动、Node JIT 与原生模块。
