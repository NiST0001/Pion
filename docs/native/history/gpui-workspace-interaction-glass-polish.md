# GPUI 工作区交互与玻璃补齐

模型卡片／思考滑条、发送显示及末尾跟随的后续修订见[独立记录](gpui-send-follow-model-controls.md)。以下列表和收据保对应原快照。

## 本轮源码范围

- 历史读取复用冻结快照的正文／文件预览投影；Rust 在完整分支原子接纳后构建工具与文件卡。纯滚动复用投影和已核索引。
- 渐显缩短间隔与时长，保真实 paint 的前序准入；滚动上下各预载约一屏（240–1200 logical px），每侧每帧最多测两行，下次父布局接纳高度并补偿阅读锚点。预测 Markdown 使用纯布局路径。
- 常规聊天、工具、菜单、搜索和工作台移除装饰边框；项目／分支侧栏沿暖灰层级统一，保键盘焦点、强制色彩、功能分隔条和真实玻璃。
- 状态详情展开上限增加 50%：普通会话 288、Bot 126 logical px。模型与思考等级可点击筛选，在 Composer 编辑位置临时输入关键字；保原 Textarea Entity、草稿、附件、引用、选区和 IME。搜索词仅内存，匹配的成功变更回执标记待退出，等待搜索框 IME 自然收口后恢复原稿，失败保留关键词。键盘候选激活后先把焦点停在存活的搜索框；用户后续主动移焦时保其选择。IME 结束后的首次 Esc／Tab／Shift+Tab 保输入法优先。
- F12 → 玻璃 → 材质新增色散强度，范围 0–1、缺省 0.50，偏好键 `glass_dispersion`。绿通道保原 IOR，红／蓝减／加 `0.020 × 强度`，分别核验有限折射路径；零强度与法向平面保原路径。局部继承、显式 0、Delete、默认值、取消及确认保存沿原链。
- 模型与思考等级列表位于 Composer 内，沿 3000 原重放源；菜单、斜杠面板和二级对话框共用单个同帧局部正文重放源。斜杠面板在自身绘制前结束捕获。按最前光学归属和像素覆盖采样 Frost，并移除重复锐利文字；浮层前景后绘。浮层退场恢复 Composer 源。灯缓存按实际准入的前景 owner／裁剪失效，失败帧退休未接纳 key；同轮廓内正文纹理更新保灯缓存。三张局部裁剪仍合计 16 B/px、至多 16 MiB，连同 Frost 计入 1 GiB 门，一次 lens／resolve，无全帧拷贝或生产 CPU 读回。
- 会话菜单恢复收藏、归档、移动、重命名、复制、分支和删除。未选中／跨工作树目标等精确选择 ACK，核实际 cwd、path、session ID、来源代际及选择修订；迟到、失败或失去操作资格退休未提交意图。整理选择保持运行时冷态，删除保原二次确认。菜单焦点与寿命独立于聊天导航门，真实 pending 继续占槽。
- 历史跳转条延长并使用原有限橙色灯标当前位置，悬停较暗，亮度沿宿主时钟渐变；隐藏或失去归属退休，强制色彩保静态提示。位置圆点退出。默认终端 FPS 监控已退出编译入口，旧 `present_rate.rs` 保原文件；显式性能探针保留。

## 验证授权与隔离

用户在本轮明确开放测试。构建与回归复用既有离线缓存和临时目录；未安装依赖、登录、调用实际业务提供商或收费服务，未删除真实会话或写真实 profile。诊断窗口显式 `--diagnostics --binary`，偏好指向临时新路径；正常退出后两条临时偏好路径仍未创建。原工作树已有改动与未跟踪文件保留，未提交或推送。

主收据目录：`/tmp/pion-gpui-integration.iDoARq/`。以下结果逐命令记账，避免重复累计不同批次的同一用例。

| 项目 | 结果 | 主收据 |
| --- | --- | --- |
| `npm run typecheck` | 通过 | `types-final.log` |
| GPUI `--lib --bin pion-native-dev` 离线单线程测试 | 库 282、bin 460 通过；共 8 项忽略 | `rust-tests-review.log` |
| Node 六文件：prepare、sessions、history-transfer、history-reader、command-diagnostics、projects | 179 通过 | `node-final.log` |
| 原生启动器／背景源 | 29 通过 | `native-entry-review.log` |
| raytrace shader 定向验证 | 13 通过 | `shader-review.log` |
| 灯缓存准入／owner／裁剪／接纳失败与等价输入 | 6 通过 | `lamp-cache-review.log` |
| 色散 CPU 定向验证 | 2 通过 | `dispersion-tests.log` |
| `renderer::composer_source_tests::foreground_replay_pixels` | 显式精确匹配执行 1 项 GPU 用例，通过；反射关闭 | `foreground-gpu-review.log` |
| `renderer::tests::lens_preview::glass_dispersion_separates_red_and_blue_without_moving_green` | 显式精确匹配执行 1 项 GPU 用例，通过；Full 反射模块 | `dispersion-gpu-review.log` |
| GPUI 开发二进制离线构建 | 通过 | `build-review.log` |
| 高对比隔离诊断窗口 | 1714×1382 首帧、present 返回、正常退出与 sidecar exit／stdout close | `gui-forced-review.log` |
| 常规玻璃隔离诊断窗口，显式关闭 R/W | 1714×1382 首帧、present 返回、正常退出与 sidecar exit／stdout close | `gui-glass-review.log` |

GPU 为 NVIDIA GeForce RTX 5090 / Vulkan。窗口使用 `PION_FRAME_PROFILE=startup-once`，记录止于应用交帧返回，合成器呈现延迟与持续 FPS 另测。常规窗口显式 `PION_NATIVE_FORCED_COLORS=0 PION_NATIVE_GLASS_REFLECTIONS=0`，只覆盖透射／磨砂路径；默认 Coarse R/W 的实窗验收保留。

本次最终开发二进制：

```text
$HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA-256 633cb22ee7a5de96903cb2d961919d30977eb273af6c502633b93a694adea802
```

相关 Node 入口与共享 ESM 的临时构建、额外定向业务测试由并行子代理完成；其结果限所属隔离执行环境。主进程上表覆盖最新源码的集中类型检查、相关 Node 回归、Rust 回归、开发二进制与限定实际窗口。

## 保留的失败与未验项

1. **Coarse R/W 与前景重放组合。** `renderer::composer_source_tests::foreground_replay_pixels_with_reflections` 已真实执行，但 600 秒内未完成管线初始化，未取得通过或正常完成收据。日志 `foreground-reflections-gpu.log` 只有开始记录。此前同类 440 秒尝试也未核到完成。随后只读检查未见 Cargo／GPU 测试进程；超时后的驱动内部完成状态仍未知。未换算法、降低默认设置或把透射用例扩展为该模式收据。
2. **独立 gpui-wgpu 单元测试。** 常规依赖配置缺测试专用的 image／GPUI headless trait；复用 `wgpu::naga` 导入后，启用现有 `gpui_wgpu/test-support` 仍受离线缓存缺 `futures-concurrency` 阻断。未安装或联网；`replay-wgpu-tests-3.log` 记录缺口。应用构建、上表 GPU 与 GPUI 回归各守原范围。
3. **账本测试仍失败。** `tests/unit/usage/usage-ledger.test.ts:94` 期望 `readSessionUsageSnapshot` 调用 1 次，实际 2 次。主进程单项重现见 `usage-baseline.log`；子代理也用 HEAD 版测试复现。本轮保原断言及账本实现，未归入已通过结果。
4. **真实业务交互与视觉。** 模型／思考等级的真实 runtime 应用、右键整理／删除的真实资料操作、真实输入法桌面交互、完整 Coarse 反射外观和阅读性能仍待用户环境验收。本轮只签合成数据回归与上述启动／正常关闭。此前旧 SwiftShader Composer A/B 移植到 RTX 的试跑出现半精度 key 的 1 ULP 差，实验未留入源码，成因未核。

此前静态审阅的未读 R1／R2 阅读意图、live 轮末错误摘要合并，以及 `private: undefined` 指纹与图片过滤的一致性仅保线索，未在本轮扩写为已验证修复。旧 GPU 未知 owner 与历史验收门继续沿各自记录。

## 复现入口

```sh
export CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home
export RUSTUP_HOME=$HOME/.rustup
export CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target
export CARGO_BUILD_JOBS=2
cargo test --offline --locked --manifest-path native/gpui/Cargo.toml \
  --lib --bin pion-native-dev -- --test-threads=1
cargo build --offline --locked --manifest-path native/gpui/Cargo.toml --bin pion-native-dev
```

显式 GPU 用例采用完整测试名配合 `--ignored --exact --nocapture --test-threads=1`，并核对日志确实 `running 1 test`。零匹配运行保留为早期尝试，不计通过。

## 后续：正文滚动时跳转条闪烁

用户已确认色散导致掉帧，并指定暂缓处理；本次保持色散与真实偏好，集中修复历史跳转条。

根因链：正文滚动使旧 offset／gesture 回执暂时失效，或当前布局／用户锚点间的行高尚未实测；旧代码把这些空档投成无当前位置，触发 `snap_current`，短条可出现 24→18→24 logical px、灯功率 1.65→0→1.65 的跳变。

- `history_rail::ActiveEntry` 区分待测量、已实测结果和退休。仅同一选择、同一索引 ticket 且条目仍存在时暂留已核显示，原可见窗口和动效继续复用。
- `chat_view` 的 `anchor_pending` 区分行高待测与真实无身份／歧义；`rail_visible` 独立于输入准入，已收敛的空白／尾部阅读区明确清除当前项。严格保存、点击、分页与定位回执保持，显示暂留不提供新读位证明。
- 空间不足、隐藏或宿主退休同时清除位置和动效，恢复后的待测量样本沿空态等待，避免旧灯重新亮起。A↔B 的宽度／亮度保持原双向渐变和反向续接。
- 未改渲染器、shader、光学预算、色散参数、Node 协议或真实资料；当前业务窗口未重启，新构件在重启后生效。

验证目录 `/tmp/pion-rail-flicker.GN1xAJ/`：`tests-final.log` 为 GPUI bin 462 项通过、5 项忽略；覆盖小数偏移失配、手势失配、未收敛／未测行高、已确认缺失／空白、隐藏／恢复、索引变化及灯光快速反向，并保密集几何 oracle 对照。`build.log` 为既有缓存 offline／locked 开发构建通过。此次无 GUI 或真实会话滚动验收，前文 GPU／窗口收据保原快照。

本次构件 SHA-256：`cdc92939eb45c0aadac4d4859a1cd7dd73af35bf88a37e133ed375770a05e14e`。
