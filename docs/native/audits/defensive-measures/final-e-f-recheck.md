# 启动／维护／ComputerUse 与图形基础最终反查

已读取本目录全部 `final-*`、`integration-*` 报告及根目录 `integration-node-tests-final.md`，沿当前源码复查；早批报告的行号及交接以本次实际源码为准。保留进入前的并行成果，仅编辑指派实现和本报告；未改共享台账、AGENTS、任务、许可／正式 candidate 审查实现，未再委派。

## 14 个唯一分组

| ID | 当前源码的最终结论与依据 |
|---|---|
| E01 | `dev-native.mjs::checkLocalChatDependencies` 仅取实际 SDK 文件；`capability-mcp.ts::readCanonicalConfiguration` 采用真正 `loadMcpConfig` 导出，运行入口无精确 SDK version／patch/hash 预验。本次再去 MCP 配置和扩展登记两处 128 字符显示截断。第四权限 pipe、固定宿主 library/profile 根、实际导出和执行权限保持。正式补丁准备工具和 candidate 校验仍按原授权范围保存。 |
| E02 | `nodeInputSnapshot` 失败只旁路缓存；archive／owner／metadata 只决定缓存命中。本次删除 `buildNativeNode` 的 facade 源路径精确相等与逐 moduleIds 来源拒门，链接源码沿实际 Vite graph 编译，输出布局／导出／实际 imports 继续维持。删 `stageIdentity`、stage.identity worker 参数和无作用 `withDirectory` 链，合并 staging 重复目录读取。错误 `ESBUILD_BINARY_PATH` 回已安装编译器；缓存配置接纳扩展键；Cargo 目录省额外 stat 前读，真实 Cargo 处理实际错误。mkdtemp、自身 stage 删除时的捕获 inode 和实际构件保持。 |
| E03 | GPUI 唯一入口、Rust／Node 两路真实就绪、`glass_window/startup.rs` 原设备及首帧 present 事实保持。本次 `dev-native.mjs` 将 `appClosed` 与退出成功分开：真实 child close 后即使非零退出也可清自身 stage，原错误继续报告；尚无 close 的原 child／构建仍留所属资源。无提前业务启动和旧前端回落。 |
| E04 | `profile-pipe.ts` 使用真正 G1 frame，无小额 chunk／5 秒期限；JSON 扩展先投影再解码。本次可定位、单调的 request 参数错误仅回该 id 的 operation-failed，后继合法请求继续；真正 framing／版本／ID 失配仍归连接协议。`dev-sidecar.mjs` 保私有 stdio、真实 shutdown／EOF；`profile-sidecar.ts` 保显式根和实际 pipe。真实 Store／write callback Promise 原样等待。 |
| E05 | `profile-writer.ts` 捕获 wx inode 后才写 marker，部分 marker 写错只清自身 inode；releasePromise 随本次 settle 释放，无失败实例 poison。明确 release 可继续收尾；after/drain 及真实 close 未 settle 时保原 Promise。已有／替换 marker 保留，原参与式维护互斥及其自身 inode 归属保持。 |
| E06 | `data-migration.ts` 已无配置／renderer 字节门、整批重复读取／publish 后多轮证明／未知锁扫描。本次去 requestId 的 96 字符上限；`native-data-migration.mjs` 去模块扩展名名单，模块实际加载归 Node。保显式 source/bundle/新 target、原 raw/hash、真实 schema／plan 关联和 no-replace link；真实 directory／FD／lease drain 归原操作，普通已收口失败释放本次 pending。此轮只检查实现和纯 CLI 参数解析，未执行迁移。 |
| E07 | `native-install.mjs` 本次删除全 roots 及文件父目录的递归 canonical 链、snapshot 的重复路径前读／nlink 资格门、卸载前按新版生成器再算旧 launcher hash 的拒门，并去 installationId 的 80 字符门。卸载只在实际 unlink 边界核 inventory 捕获的原文件 inode／bytes；no-replace 新程序文件、prefix wx 锁、自身锁 inode、真实 FD 与 pending 保持。普通 close／清理错误无实例 poison；已有他者锁和用户资料保持原样。 |
| E08 | `native-launch.mjs` 运行沿 runtimeOnly，省祖先路径递归和 Wayland 环境预拒；真正平台／架构和 runtime 文件保持。交互模式及试用 launcher 继承正常宿主环境，只读模式保原隔离；实际显示连接错误归 GPUI。真实 child exit／close／全部 stdio 逐项观察，已闭普通错误只记 failed。`native-package.mjs`、SDK patch/catalog pins、license／release evidence 和 release:blocked 均未改；运行／试用路径独立于正式发行审查。 |
| F01 | 原 `native/computer-use/`、`src/main/computer-use/` 及 Agent 入口维持删除；生产装配无启用 flag、nonce 或 optionalCuaMCP 替代。普通 GPUI／Node 装配保留。 |
| F02 | capture/control service、Bridge、shared 类型及 Portal 选源链维持删除。模型／工具 deny、trust、plan、ceiling、第四权限 pipe 保留。 |
| F03 | model-gate／taint／facade／watch ACK 活源维持删除；独立 Codex 生图保持原授权和认证来源，未增加 Cua 替代。 |
| F04 | coordination 和 ComputerUse maintenance CLI 维持删除。旧 marker、维护资料、用户文件与许可证无改动。 |
| F05 | 专属预算、frame fence、动作协议随功能退出；无新可选注册或预算替代入口。普通协议 ABI 与数学基础保持。 |
| F06 | Portal／PipeWire／GPU readback／virtual_input helper 及其 park/accounting 活源维持删除；其他 GPUI／媒体真实未 settle 资源仍归原 owner。 |

ComputerUse 活源搜索覆盖 `src/ scripts/ native/`，排除文档／许可／Cargo.lock／target；唯一命中是 `src/shared/release-notes.ts:14` 的历史发布文字。该文字保留。搜索日志 `/tmp/final-e-f-cua-search.txt`。

## 图形混合行：实际边界与软额度分离

| 分组 | 当前精确依据 |
|---|---|
| D05 | `jpeg_preview_worker.rs` 无 RLIMIT_AS／CPU／CORE／FSIZE；ImageReader `no_limits()`。本次把可选 EXIF orientation 元数据失败改为 NoTransforms，真实像素 decoder 继续处理，省整图拒绝。BE-u32 输入／PNG 字段、实际 stdin/stdout/EOF 和 child／stdio owner 保留；512 仅为生成目标。 |
| D06 | `svg_source.rs::validate_svg` 只做 XML／svg 根，原 1 MiB／1600×900／节点／深度／属性／轨道／关键帧额外门均无生产调用；`svg_animation.rs:67` 的不适配动画语义沿 `Ok(None)` 使用现有 renderer 静态文档。`dot_background.rs:125–127` 只核实际宽高、checked RGBA 长度。原数值 SMIL／平移／缩放／旋转子集保持，未扩充脚本或网络能力。 |
| D07 | `background_image.rs:16` 与 helper 的现有 ImageReader 均 no_limits；附件复用 ImageFormat/reading_enabled；`image_background.rs:3–10` 仅真实设备维度和 stride／RGBA checked 算术。原 codec 支持范围保持，未安装新 codec；AVIF／HEIC 原格式接收与实际 decoder 能力按原路径区分。 |
| D13 | `renderer.rs:1539–1557` 按真实 `max_texture_dimension_2d` 与实际图像字节核算；1 GiB 软件门无生产分支。`replay_atlas.rs:6–8` 为 checked width×height×16，无16 MiB拒门；`graphics_frame.rs:109–143` accepted-underlay 仅按当前 source／尺寸／格式／COPY_DST 等资格，原32 MiB门已退出。层叠Frost、三源atlas、Popup快照继续核实际占用。 |
| D14 | `chat_glass.rs:5` 的256描述符、Screen八字mask、三源／三crop、80 B LensInput／32 B去重 ABI 保持。这些容量由 host／shader 同链使用，未改Screen配方、几何或层序。 |
| D15 | `wgpu_renderer.rs:1651–1667` texture实例取实际 texture维度²×16，storage取设备max_buffer_size／max_storage_buffer_binding_size较小值；旧256 MiB常量与两处min均已退出。2 MiB仅初始分配；后续增长仍走真正设备能力。保有限数、合法clip／索引／BVH及checked数学。源码命中的旧大字节数字只在纯核算用例／随机数精度中出现。 |
| D16 | `control_spec.rs:31–38` 将滑杆刻度与存储数学域分离；`ui_preferences.rs:279–318` 逐字段接纳有限合法值，坏／未知字段保原JSON，显式0／继承保持；bool和blur-quality保实际离散类型。原motion／forced-colors／灯反射环境非法值取各自默认。本次 `capture.rs::from_env` 的坏可选截图配置只报所属错误并关闭该可选请求，正常窗口继续；create_new/no-overwrite用户文件语义保持。 |
| D17 | `frame_clock.rs::media_playing/svg_visible` 与独立窗口背景时钟已退出额外focus／visible资格；显式Pause、reduced-motion、forced-colors保持。设备／source／输入改变退休缓存，灯及控件失属即时退休；单个真实SVG worker、宿主帧钟、渐亮渐暗和快速反向续接保持。 |

本轮未修改任何shader、Screen／Frost配方、锐利字形pass、多层合成层序或减少动效路径；未恢复重物理。

## 本次增量文件

- `scripts/{dev-native,native-dev-runtime,native-dev-cache,native-launch,native-install,native-data-migration}.mjs`
- `src/host/profile-pipe.ts`
- `src/host/native/migration/data-migration.ts`
- `src/main/agent/capability-mcp.ts`
- `native/raytrace/src/capture.rs`
- `native/gpui/src/jpeg_preview_worker.rs`
- 本报告。

其余指派文件完成源码复核，原有多批修改保持。

## 实际验证

全部为当前实现的纯fixture／内存mock；无真实SDK、提供商、用户profile、迁移／安装事务、网络、GUI或GPU。

1. `node --test /tmp/final-e-f-recheck.test.mjs`：4项通过。覆盖交互环境／只读隔离、无发行pins／祖先IO／Wayland预拒的mock运行、普通已闭错误及真实stdio收口、Cargo目录无额外stat、模块suffix正常解析。日志 `/tmp/final-e-f-node.log`。
2. `vitest run --config /tmp/final-e-f-vitest.config.mjs`：2项通过。覆盖profile参数错误只结算原id且后继请求继续、完整长MCP登记名称。Store和SDK均未打开。日志 `/tmp/final-e-f-profile.log`。
3. `rustc --edition=2021 --test native/ui/src/replay_atlas.rs` 后执行：4项通过，直接编译当前纯源，无Cargo／GPU。日志 `/tmp/final-e-f-atlas.log`。
4. `rustc --test /tmp/final-e-f-capture-harness.rs` 后仅执行 `invalid_optional_capture_environment_stays_local`：1项通过。harness直接引入当前capture.rs，wgpu只用本地Debug枚举stub；无设备或文件写入。日志 `/tmp/final-e-f-capture.log`。
5. 六个本次修改脚本的 `node --check` 及本范围 `git diff --check` 通过。

共11项纯定向用例通过。未执行完整类型检查、Cargo crate构建、全仓测试、真实codec解码、真实Child／FD故障注入或实窗验收；orientation增量完成源码核对，未宣称codec运行通过。临时harness位于上述/tmp路径，项目测试文件未编辑。

旧 `tests/native/native-launch.test.mjs` 中“缺Wayland环境应在spawn前失败”的断言对应已撤销预拒；此次由新语义的mock运行用例核验，旧整文件未执行。正式candidate／许可／发布门仍归用户独立授权，原历史收据保持所属快照。
