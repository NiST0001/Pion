# GPUI P0：图标与字体资产补充核查

## 结论和范围

本次固定审查候选 `gpui-kit-assets 0.8.1`、`gpui-component 0.8.1` 与四个 P0 Cargo 候选图的缓存资源。包锁 `tests/fixtures/gpui-p0-probe/Cargo.lock` SHA-256 为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。`gpui-kit-assets` 归档身份与具体上游比对见[重点审查](gpui-p0-license-review.md)、[补查](gpui-p0-license-followup.md)和[历史续查](gpui-p0-license-resolution.md)；后两者记录固定包对应 GPUI Kit 提交 `99576db58ec8103417c41a092e891b4022d24e7e`、Lucide 1.43.0 归档和逐文件比对。下文 `R` 为 `/tmp/pion-gpui-p0.c2w4nWKX/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`，临时缓存需另行保存。

**发行许可门仍待决。** 12 个附加图标的完整权利链尚无充分证据；其中 4 个标题栏图标的引入提交明确指向 Segoe Fluent Icons，跨平台分发 SVG 的授权尚待确认。下文给出逐项保留条件与可实施的保守替代路径，供负责人选择，尚未实施；本文为技术证据及许可审查线索，法律结论、发行批准和 P0 其余依赖审查另行处理。

## 固定上游及分发条件

- 固定 GPUI Kit [`LICENSE-APACHE`](https://raw.githubusercontent.com/longbridge/gpui-kit/99576db58ec8103417c41a092e891b4022d24e7e/LICENSE-APACHE) 及资产包 README 将 crate **代码**声明为 Apache-2.0；Apache 2.0 第 4 条涉及向接收者提供许可证、修改文件显著标记、保留适用的源版权和许可声明，以及存在 NOTICE 时保留相关归属。该代码声明尚待与每张附加 SVG 的原始权利核对。
- 包内 `LICENSE-LUCIDE` 与固定 Lucide 1.43.0 归档根 LICENSE 字节一致（SHA-256 `b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57`）。其 Lucide ISC 要求副本保留版权与许可通知；文件列名的 Feather 派生图另附 Cole Bemis MIT 文本，要求副本或实质部分保留版权与许可通知。上游 1,818 个 SVG 与包内对应文件逐字节相同；适用 NOTICE、图形修改及实际分发对象需逐项核验。
- 12 图中 `inspector` 与两个 `sort` 有 Lucide 几何和 class 对应；`star-fill` 与旧 Lucide、Feather 图形匹配。匹配提供来源线索，实际导入来源和具体适用 notice 仍需确认。[历史续查](gpui-p0-license-resolution.md)列出固定提交、差异与许可证链接。
- [四个标题栏图标引入提交 `fdca75d5`](https://github.com/longbridge/gpui-kit/commit/fdca75d5a7c09a8fd09bc84e9c27886f4a80afd1.patch)的提交说明写明 Windows/Linux SVG icons “based on” [Segoe Fluent Icons](https://learn.microsoft.com/en-us/windows/apps/design/style/segoe-fluent-icons-font)，并指向字体下载页。该提交加入四图，包与首次版本逐字节一致。说明未标明转换方法、具体字体二进制版本、字体授权文本或 SVG 派生分发许可。
- 当前 Microsoft 上述页面说明字体可下载供设计和开发使用，但该下载字体不得运往另一平台（“may not ship it to another platform”）；它还介绍 Windows 系统字体用法。[Windows 字体再分发 FAQ](https://learn.microsoft.com/en-us/typography/fonts/font-faq)区分图形输出和字体再分发，涉及特定系统字体、用途和例外。当前公开页面为进一步核验线索，尚未建立 2024 年下载包的具体合同条款或其对这四个矢量轮廓、跨平台 SVG 和源代码再发行的覆盖。须向 Microsoft/GPUI Kit 确认该固定素材来源、转换过程和可转授权文件；在此之前将四图列为发行阻塞素材，不以应用 Apache 声明替代该确认。

## 12 图及实际源码引用

所有 12 图均在 `R/gpui-kit-assets-0.8.1/default-icons.txt`，并在 `assets/icons/`；其项目内首次提交与固定版本关系见[历史续查](gpui-p0-license-resolution.md)。以下引用仅指阅读到的 `R/gpui-component-0.8.1/src/`，运行是否到达取决于产品组件及平台：

| 附加 SVG | 已核引用/来源线索 | 处理状态 |
| --- | --- | --- |
| `close` | `alert.rs`、`attachment.rs`、`notification.rs`、`sheet.rs`、`dialog/dialog.rs`、`input/clear_button.rs`、`input/search.rs`、`dock/tab_panel.rs`、`inspector.rs` 的 `IconName::Close` | 初始来源与许可待确认；组件广泛引用，替换需保留路径和语义。 |
| `dash` | 本次对 component/base 的图标名和路径文本搜索未见直接匹配 | 原始设计待确认；默认资源仍含此图。 |
| `github` | `native_menu/mod.rs` 的测试引用；商标图形 | 原始图形许可及商标规则待确认；避免在产品显示，必要时用经过授权的素材。 |
| `inspector` | `inspector.rs`；Lucide `square-dashed-mouse-pointer` 对应 | 核实确切来源与 ISC notice；调试组件依产品配置审查。 |
| `resize-corner` | 本次相同文本搜索未见直接匹配 | 原始设计待确认；默认资源仍含此图。 |
| `sort-ascending`、`sort-descending` | `table/state.rs`；Lucide `chevrons-up-down` 几何加不同 opacity | 核对修改与来源，保留相应 ISC 及可能适用的其他 notice；或分别替换。 |
| `star-fill` | `rating.rs`；Lucide/Feather 旧 star 几何加填充 | 几何匹配尚待确认具体来源及 MIT notice；或替换。 |
| `window-close`、`window-maximize`、`window-minimize`、`window-restore` | `title_bar.rs` 的 `ControlIcon::icon` 分别映射；引入提交明确基于 Segoe Fluent | 暂按待授权素材处理；保守方案剔除或替换所有四项，并验证窗口操作。 |

`title_bar.rs` 在 macOS 和 WASM 不显示其自绘窗口控制；Linux 仅在实际 client-side decorations 绘制，并按 compositor 声明选择最小化、最大化/还原，关闭始终提供；Windows 有相应窗口控制区域。控制是否展示并未决定 SVG 是否进入构建。P0 的 `tests/fixtures/gpui-p0-probe/src/main.rs` 仅做 API 函数指针及类型接线，未调用 `with_assets`、`TitleBar` 或这些图标；锁图存在资源包同样未证明其已进入这个 probe 的最终构件。

## 构建时位置与可实施替代

`R/gpui-kit-assets-0.8.1/build.rs` 扫描全部 1,830 个 SVG，在 `OUT_DIR/icon_name.rs` 为全部路径生成枚举与逐项 `include_bytes!` 常量，并由 `default-icons.txt` 生成 `OUT_DIR/default_assets.rs`：106 个互异路径对应 RustEmbed 的 include 列表，12 个待审图全部包含；README 所称 101 与该固定文件不一致。`src/native_assets.rs` 的 `Assets` 使用生成的默认 RustEmbed；`AllAssets` 显式包含全部 SVG；`src/lib.rs` 的 `icon_assets!` 从生成常量选择特定资源。component 的 `build.rs` 还通过 `DEP_GPUI_KIT_DEFAULT_ICONS_ICONS_DIR` 暴露目录供自定义宏使用。包源码、构建中生成的声明、被引用的资源、链接结果、安装包及源代码分发分别核验；存在 `include_bytes!` 生成文本本身不足以证明每个字节留在最终可执行文件。

可选的保守发行方案：

1. 产品注册自己的 `AssetSource`，提供与组件所需的 `icons/*.svg` **同路径**映射，使用自有原创或固定版本、许可及修改权已核验的替代图；覆盖全部 12 个未确定项，并为其他实际组件路径提供经审查资源。记录文件来源、固定摘要、许可、版权及修改，尤其为四种窗口动作分别提供资源。使用 `icon_assets!` 仅选择已审查的上游图并自行组合；对 12 图切勿选择其原有常量，亦勿回退到默认 `Assets` 或注册 `AllAssets`。自定义 source 对未知路径的返回行为及组合顺序需适配组件调用，避免缺图静默上线。运行时覆盖默认资源不足以证明默认资源未被嵌入，仍须排除直接和传递引用并审查构件。
2. 如需发布包含依赖源码的包、审计要求构建输入也剔除待审 SVG，制作固定版本的受控 fork/补丁：在构建前移除或以授权素材替换这 12 个源 SVG，并同步 `default-icons.txt`、生成枚举所依赖的兼容名称及组件使用；直接删除会使默认列表校验或组件枚举引用失败。保留组件所需路径并用独立授权图替代可减少兼容改动。审查 fork 的 Apache 条件、修改标记和 notices，记录补丁与源码归档；分发时复核 Cargo registry 缓存、构建中间物、调试符号、源包、安装包及生成资源。仅调整默认清单仍须排查 `AllAssets`、显式常量/宏与其他路径。
3. 可替换组件或使用平台装饰，但需产品明确支持关闭、最大化/还原、最小化、拖动、窗口菜单、键盘及 Wayland compositor 协商等实际行为；不同平台和 client/server decoration 分别验证。仅隐藏自绘标题栏或依赖系统装饰，仍须独立处理默认 bundle 内的四张 SVG，且在 compositor 提供的行为不足时给出可用操作。GitHub 标识另核商标规则。任何方案在素材权利和最终产物证据完成前保留发行门。

最终按每平台 release features、构建源码/归档、资源注册与 `include_bytes!`/RustEmbed 路径检查，结合构件文件清单、原文/notice、字节及适当的二进制/生成资源检查记录来源。裁剪、压缩或变换可能改变字节，单纯哈希/字符串未命中仅属线索；对动态下载、安装器和源码包同样审查。以上为拟议验证步骤，本次未构建或检查发行构件。

## 锁定包内字体：静态清单

扫描范围为四份候选清单所覆盖且已缓存的 crate 源目录，按 `.ttf`、`.otf`、`.woff`、`.woff2` 和 `.otb` 文件名统计：11 个 TTF 加 1 个 OTB，共 12 个；二进制中隐含字体、其他扩展、生成/下载及系统字体未穷举。[既有普查](gpui-p0-license-inventory.md)对归档与解压的资源候选哈希做过比较。下表哈希是本次源目录文件 SHA-256；图中出现、源码引用和实际发行分开处理。

| 包与文件 | SHA-256 | 已读来源及引用 |
| --- | --- | --- |
| `cosmic-text 0.19.0/fonts/FiraMono-Medium.ttf` | `5f9173ce3d05fadef74c7eed06570d54e4f75bd0cd9860726fb2987a7f848292` | `FiraMono-LICENSE` 声明 OFL 1.1；`tests/wrap_stability.rs` 运行时读取。 |
| `cosmic-text/fonts/Inter-Regular.ttf` | `3127f0b873387ee37e2040135a06e9e9c05030f509eb63689529becf28b50384` | `Inter-LICENSE` OFL 1.1；`tests/shaping_and_rendering.rs`、`tests/wrap_word_fallback.rs` 运行时读取。 |
| `cosmic-text/fonts/InterVariable.ttf` | `4989b125924991b90d05b2d16e0e388c48f7d5bb8b30539bbf9c755278d0ccaf` | 同上许可；`tests/variable_font_weight.rs` 运行时读取。 |
| `cosmic-text/fonts/InterVariable-Italic.ttf` | `d6f1f6a172d9e588438db9f986fd5cfad7b30f644374080a8a9d4d91e344586f` | 同上许可；上述三个包 `.rs` 文件名搜索未见直接引用。 |
| `cosmic-text/fonts/NotoSans-Regular.ttf` | `2ec33f84606cbaa0a1a944488e14f97faf2f6a25ecdd8354f5358f06da13c7d9` | `NotoSans-LICENSE` OFL 1.1；同范围未见直接文件名引用。 |
| `cosmic-text/fonts/NotoSansArabic.ttf` | `ee489b994b3e62def9874c918145e32b133b625abaf98cec60502bdb40102c56` | 同上。 |
| `cosmic-text/fonts/NotoSansHebrew.ttf` | `3d4fef85b449ade4d165de982969374fa30b2a5fe7bc679f5a3f5bfc047fb703` | 同上。 |
| `fontdb 0.23.0/tests/fonts/Tuffy.ttf` | `b97cd5005278b24aabb69b8b6ead98860955599558f6e8119483b575a5fdce98` | 同目录 `LICENSE.txt` 为列名权利人公有领域声明及法律需要时的无条件替代授权；`tests/add_fonts.rs` 用 `include_bytes!`。 |
| `ttf-parser 0.25.1/tests/fonts/demo.ttf` | `cb40a3b0aed56dbd2465355ff5ac53ea5e6b567877132844d8f780fd600bdade` | `src/lib.rs` 示例通过文件路径读取；原始权利和许可待核；旁有 `demo.ttx`，其与 TTF 的生成关系待核。 |
| `ttf-parser/tests/fonts/colr_1.ttf` | `0441303144c314d46ee12cf9742f1dd3fcbcb42700e7c51dba7b1b689c1dd1d7` | 旁有 `colr_1_LICENSE` Apache 2.0 原文，具体字体来源和 notice 待核；`tests/tables/colr.rs` 用 `include_bytes!`。 |
| `ttf-parser/tests/fonts/colr_1_variable.ttf` | `1e861480ba54c411af09d600e9b0ecf8deb15b8c2929589ac5a84f2038332c18` | 同上。 |
| `ttf-parser/tests/fonts/bitmap.otb` | `d46bf7270263aff1de7b1be50c67884938bd15cb554c0f50ad9bebb9c7137d0b` | `tests/bitmap.rs` 用 `include_bytes!`；具体来源和许可待核。 |

OFL 原文允许按条件嵌入和再分发，要求副本附版权和许可、字体单独出售及保留字体名有约束，修改字体继续依 OFL 分发；原文对字体创建的文档另有说明。精确版权、保留字体名、具体文件的上游版本、子集和修改待核。`cosmic-text` 属 Linux 候选图，`fontdb` 和 `ttf-parser` 属四图；测试引用说明源码路径，实际构建是否包含相应测试单元、示例、发行字体或系统字体尚待确认。系统字体的读取也须按目标系统授权及实际发行边界审查。

## 后续与核查边界

向 GPUI Kit 维护者取得 12 图具体原始来源、作者、修改和再授权证明；针对四张窗口图向 Microsoft 明确固定字体/图形输出及跨平台 SVG 分发条款，保存书面依据。逐图决定保留或用上节路径剔除；保存选择、替代素材和 notices。每平台 release 前另查构建单元、源包、中间物及最终构件，并核字体来源和系统组件。其他依赖与平台待审项见[重点审查](gpui-p0-license-review.md)；这一资产补查单独完成后，整体许可门仍需其他待审项与负责人决定。

本次只读本项目文件、隔离 Cargo 缓存与 Microsoft 公共页面、GPUI Kit 固定提交 patch，计算文件摘要并检索源码；新增本文。未运行测试、类型检查、构建、安装或 GUI，未认证、调用模型或操作用户数据。