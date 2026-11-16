# GPUI P0：macOS 候选依赖解析证据

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

日期：2026-11-02。用户确认 macOS 纳入迁移交付；Linux 首轮，Windows 和 macOS 后续独立验收。本记录针对 `tests/fixtures/gpui-p0-probe/` 的固定候选，在 **Linux 主机跨目标解析**。这里没有 macOS 构建、链接、运行、GUI 验收，也未完成许可审查；P0 其他阻塞仍沿原计划跟踪。

## 结果

| Cargo 目标 | 第三方包版本数 | 不同 license 原文 | license 缺失 | license_file 非空 | 旧式斜线声明 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `aarch64-apple-darwin` | 402 | 27 | 0 | 0 | 25 |
| `x86_64-apple-darwin` | 403 | 27 | 0 | 0 | 25 |

计数按 normal + build 树中的不同名称和版本去重，排除本地 probe；两图的差异为 x64 图多 `raw-cpuid 11.6.0`。树按 Cargo 输出投影，含 Linux host 的构建及 proc-macro 依赖；具体编译单元及实际发行范围须按 macOS 主机重新核验。`license_file` 空值仅表示 metadata 未声明该字段，包内 LICENSE、NOTICE 和资源条款仍需审阅。

- [arm64 完整声明清单](../../../tests/fixtures/gpui-p0-probe/licenses-macos-arm64.json)：SHA-256 `767a40cfbff2a84ad46150b16e31b78ce9c282a064fe769181ddb824a409bfc1`。
- [x64 完整声明清单](../../../tests/fixtures/gpui-p0-probe/licenses-macos-x64.json)：SHA-256 `29719c8c5c4102340c020f1b54770bb7b532647f4a10d305d096066f55fba7a9`。
- 两目标均含 `option-ext 0.2.0` 的 `MPL-2.0`、`encoding_rs 0.8.44` 的 `(Apache-2.0 OR MIT) AND BSD-3-Clause`、两个含 Unicode 的 AND 声明、`rustix 1.1.6` 的 LLVM exception 声明。旧式斜线保持上游原文；未选择许可或判定兼容性。字体、图标、LICENSE/NOTICE、Apple SDK、系统库、Node 和真实发行资产仍需完整审查，参见[已有许可证据](../licenses/gpui-p0-license-evidence.md)。

## 平台、X11 与网页容器范围

两目标树均有 `gpui-pre-platform 0.3.10`、`gpui-pre-macos 0.3.10` 和 `gpui-pre-apple 0.3.10`；目标专属源码声明将 macOS 平台依赖接到 `gpui-pre-macos`，`gpui-pre-platform` 的 `current_platform` 在 `target_os = "macos"` 分支构造 `MacPlatform`。这提供候选源码和依赖图的平台路径证据；编译可用性、主线程、窗口、IME、GPU、签名及真实机器兼容性仍待各架构验证。

两个反向 feature 图均显示组件等依赖启用核心 `gpui-pre` 的默认 `x11` 与 `wayland` feature；fixture 同时显式启用 `gpui-pre-platform/wayland`。两张目标 normal + build 树按包名检索 `x11|xcb|xkeysym|xcursor|xkbcommon|xim|xlib|font-kit` 均无匹配。`gpui-pre-linux` 和 `gpui-pre-windows` 的反向图均输出 Cargo 空图提示。feature 名称、图中包、最终链接和运行时回退分别考察，锁包含可选 X11 条目的背景见[隔离探针证据](gpui-p0-probe-evidence.md)。

两树包名按 `wry|webkit|webview|cef|electron|chromium|wkwebview` 大小写不敏感匹配，均无结果。这是有限 Cargo 包名检查；其他命名、系统框架、动态加载、资源和最终构件及运行路径仍需单独审查，零 WebView 发行门保持待验收。

## 隔离、命令及原始记录

复用[隔离探针](gpui-p0-probe-evidence.md)目录 `/tmp/pion-gpui-p0.c2w4nWKX`、Rust 1.98.1、Linux `x86_64-unknown-linux-gnu` 主机及原锁；仓库和临时项目的锁 SHA-256 在本次开始及结束均为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。隔离项目及 Cargo home 未发现额外 config 或 credentials 文件。使用 `env -i` 和隔离 HOME/CARGO_HOME/RUSTUP_HOME/TMPDIR/TARGET，未访问用户 Cargo 配置、凭据或 Pion 用户数据。

首次四项 tree/metadata 均加 `--offline`、退出 101，缺 `accesskit_macos 0.26.3`。按本次授权移除 `--offline` 在线执行同四项，全部退出 0；随后四项再次离线执行全部退出 0。两目标的四个平台/核心反向 feature 图及 `core_detect` 反向 normal + build 图均离线退出 0。在线下载和完整 stdout/stderr 分别保留在隔离根的 `macos-offline-*`、`macos-online-*`、`license-tree-*apple-darwin*`、`license-metadata-*apple-darwin*`、`macos-inverse-*`；既有 Linux/Windows 证据未覆盖。

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
cd "$root/project"
E=(env -i HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo"
   RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target"
   PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0)
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  # 首次离线；缓存缺包后按授权在线；完成下载后再以 --offline 生成以下文件。
  "${E[@]}" cargo tree --locked --offline --target "$target" -e normal,build \
    --prefix none --format '{p}' > "$root/license-tree-$target.txt" 2> "$root/license-tree-$target.err"
  "${E[@]}" cargo metadata --locked --offline --format-version 1 --filter-platform "$target" \
    > "$root/license-metadata-$target.json" 2> "$root/license-metadata-$target.err"
  for spec in gpui-pre gpui-pre-platform gpui-pre-linux gpui-pre-windows; do
    "${E[@]}" cargo tree --locked --offline --target "$target" -e features -i "$spec"
  done
  "${E[@]}" cargo tree --locked --offline --target "$target" -e normal,build -i core_detect
done
```

复用隔离根 `license-report.py` 的树节点去重和锁 source/checksum 核验，复制为 `license-report-macos.py`，只替换两个目标及输出标签，并在 metadata 索引后补入树中缺失的 host metadata 项。arm64 的目标过滤 metadata 缺 `core_detect 1.0.0`，normal + build 树中它经 `encoding_rs → encoding_rs_io → serde-saphyr → rust-i18n-support → rust-i18n-macro` 出现在 Linux host 的 proc-macro 链；从既有 `license-metadata-x86_64-unknown-linux-gnu.json` 精确名称/版本补入，再沿原脚本核 registry source 和原锁 checksum。x64 无缺项。初版脚本在此差异处断言失败；重现日志 `macos-license-report-initial-reproduced.*` 保留。无目标过滤 metadata 的离线尝试也缺 `android_system_properties 0.1.6`，未继续下载全目标图。

修改后的脚本 SHA-256 `06d6e8bc6d7e12d1ec07a9adf1c92905ee1a5aca46d4f86c25870e2205911a19`；其输出和错误流位于 `macos-license-report.out` / `.err`，退出 0。脚本只生成两份 macOS JSON，调用 `python3 "$root/license-report-macos.py" "$REPO"`；运行前 `$REPO` 指向仓库根。该脚本与原始日志位于临时目录，可能被系统清理。

本次未执行构建、测试、GUI、认证、模型请求或应用安装；macOS 实机和完整许可审查均待独立验收。
