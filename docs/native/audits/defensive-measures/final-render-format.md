# Renderer／格式／偏好清理收尾

范围：只修改指定 Raytrace、SVG／图片／预览、F12 Store、帧时钟及其纯测试；保留工作树原有改动。未改共享状态账、Node 或其他 GPUI owner。

| ID | 本轮源码结果与实际技术范围 |
| --- | --- |
| A05 | 复核 `graphics_frame::register`：普通 draw 错误跳过当帧；设备身份改变、GPU completion error 沿实际 shutdown owner。注册失败仍归真实 surface／设备接线。未重建普通错误长期锁。 |
| A20 | Store 按字段采用：坏数值、错误类型及错误目标字段留在原 JSON，其他合法字段正常读取／保存；未知字段、退休 transport／recipe／scene JSON 全部原样留存。删 1 MiB 读写门。明确保存先重读当前源，修复后的坏 JSON 可恢复，源变更也可沿新文档保存；同次发布仍核真实来源与事务句柄。JSON 语法、根对象／版本及真实文件事务保持。显式 0、缺键、继承／Defaults 保持，新增纯测试核混合坏字段、0、超滑杆上端数值、未知 JSON 与 reset。 |
| D04 | 复核已去 96 KiB／512 接收门；再删 Rust 私有预览独立 1 MiB base64 门、对象恰好四字段门与 decoder 默认分配额度。保 base64 语法、PNG decoder、正尺寸、checked 字节数及解码后真实尺寸匹配。新增超过旧门与未知属性纯测试。 |
| D05 | 删除 Rust helper 的 Linux RLIMIT_AS／CPU／CORE／FSIZE 及非 Linux资源限制拒绝。BE-u32 输入／输出 ABI、真实 stdin／stdout／EOF 和 codec 保持；512 仅作缩略图生成目标。读取 Node `jpeg-preview-worker.ts` 时已无 12 秒计时器；真实 child／stdio／callback 归父任务原 owner。 |
| D06 | 删除 SVG 1 MiB、1600×900、节点／深度／属性／轨道／关键帧／属性长度、数值 1e9、重复次数 1000000 等额度，以及资源／元素／CSS token 额外名单。XML 解析沿与 usvg 相同的 DTD 选项，真实解析／栅格错误正常报告。背景按作者画布交现有 GPUI renderer，GPU 上传只守设备维度、stride 与真实字节数；再删 Raytrace 16 MiB SVG canvas 门。原数值 animate／translate／scale／rotate 算法保持；未实现 CSS／SMIL、重复目标或不适配的编辑语义静态降级，未扩充动画运行时。绝对 UTF-8 路径与系统读文件错误保持，扩展名和 4096 字符预拒退出。 |
| D07 | 复核背景 ImageReader 已无文件／边长／像素／PNG-JPEG 白名单，保现有锁定 codec 且 no_limits。附件识别补用 `ImageFormat` 与实际 reading_enabled 元数据，接纳既有 JPEG／PNG 的 jfif／apng 扩展名；原 AVIF／HEIC 原格式入口保持，未启用新 codec。Raytrace 背景上传额外 64 MiB 门退出，实际设备尺寸与 checked stride／RGBA 字节数保持。 |
| D13 | 复核主帧 1 GiB 与 replay atlas 16 MiB 软件门已退出；删宿主 accepted-underlay 32 MiB 资格门。cache 仍依真实 dirty、源／格式／尺寸与 COPY_DST 资格失效。修正已清行留下的两项 atlas 旧预算断言，补核大于旧门的实际 byte accounting；主帧设备尺寸测试也去掉旧 1 GiB 拒绝预期。 |
| D14 | 保 256 描述符、8 字 mask、三源／三 crop、80 B LensInput／32 B 去重 ABI、当前 Screen/Frost mip 配方。未改 shader、Screen 分层、直视有限灯、Frost、锐利字形或恢复重物理路径。 |
| D15 | Raytrace 仅留实际设备 storage／texture／buffer 能力与 checked 字节／索引／BVH／clip 数学。去 F12 overlay 的 4096 字符／命令、8192 glyph、65536 vertex 人为拒门，vertex 仅守 u32 索引表示；实际 atlas 空间及字体几何保持。删 capture 固定 16384 尺寸门，保 row／总字节算术及真实 GPU buffer limit。**指定范围之外的 `native/gpui-wgpu/src/wgpu_renderer.rs` 仍有 `MAX_INSTANCE_BUFFER_SIZE = 256 * 1024 * 1024` 及约 1655／1670 行两处 `.min(MAX_INSTANCE_BUFFER_SIZE)`，需其 owner 删除，保真实 `device.limits()`。** |
| D16 | 环境 reduced-motion／forced-colors／UI lights／reflections／独立窗口 reference flag 非法值采用各自缺省，不再整次启动报错。RenderOptions scale 接受正有限值，缩放结果核实际设备维度；DPI 正有限即可。F12 滑杆仍用原操作刻度；存储和 override 读取接受数学域内有限连续值，bool／blur-quality 仍按实际离散类型。同步去 `scene::set_ui_appearance_at` 和 UI material validate 的 0.070／0.35／4 滑杆上端拒绝，保正倒角、非负材质及几何实际半尺寸。未改旧独立场景／重物理参数范围。 |
| D17 | 去 GPUI 背景／视频／SVG 时钟的 active 资格及 SVG visible/focus 门；独立 Raytrace 背景时钟也去 focus／suspended 门。明确 Pause、reduced-motion、forced-colors 保原显示语义。真实关闭／替换 epoch／单个实际 SVG worker、失属 layout／灯和输入捕获退休保持；控件隐藏／失焦时的反馈与焦点语义保持。 |
| E03 | 复核 `startup.rs` 原设备构造、首帧提交／present 回报和真实 GPU fault owner；未改 GPUI 唯一入口或真实构件就绪，未提前声称首帧成功。业务 pump 的 `glass_window.rs` 首帧准入归外层 owner，本文件仅发布真实首帧事实。 |

## 验证

使用已有离线缓存与 Cargo 1.98.1，实际执行的纯测试涵盖：

- GPUI bin：SMIL 5 项、背景纯几何／路径 3 项、环境 flags、Store 三项纯解析／更新测试。
- GPUI lib：原格式图片识别与 private-preview 纯传输测试。
- Raytrace：control_spec、appearance、renderer settings、scene UI appearance、image background、SVG canvas、capture 纯布局／参数、reference flag、frame accounting／设备尺寸。
- `cargo test --manifest-path native/raytrace/Cargo.toml -p pion-ui --lib replay_atlas::tests`：4 项通过。
- 指定文件 `git diff --check` 通过。

早期 GPUI 测试编译曾被并行文件的临时 `valid_reply_length`／text-transfer 签名差异阻断；后续同目标编译及上述纯测试已通过。UI 单独 manifest 的 `--locked` 因无自己的 Cargo.lock 拒绝；随后复用 Raytrace 现有锁运行通过，未生成新锁。atlas 旧断言实际失败后已精确修正并重跑通过。

未运行 GPU、GUI、OS helper／字体探测、Auth、SDK、网络、安装或完整构建。Store 文件事务测试已同步行为预期但未执行；helper 实际解码／SVG renderer 测试未执行。既有 Screen 画质与窗口行为的历史收据保持原快照范围。
