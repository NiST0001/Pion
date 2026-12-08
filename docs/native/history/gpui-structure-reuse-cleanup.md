# 结构与复用收敛

范围：基线 `4b74f88a` 之后的同目标工作树，含两轮接续。保原外观、协议身份、输入 Entity、IME、阅读与真实资源归属；集中整理应用接线、纯数值计算及目录职责。

## 共享实现

- 项目选择复用 Git Switch 的停驻稿准入，退出空稿、首次 journal 和草稿快照一致检查；保真实 IME、选择事务、ticket／epoch／target 与迟到回执。复制／分叉预填规则保持。
- 侧栏目录删除旧点击校验 API、登记文件／Git common-dir／会话凭证采集及逐行索引。SessionDiscovery 保原归属、文件戳缓存、健康文件更新与 FD 收尾；目录等实际分页写出后推进游标。项目选择器和整理／Git 写入保独立来源门；旧 `catalogSource` 兼容解析保持。
- 冷目录生产端形成冻结的只读白名单 DTO，模型域按私有对象身份复用；替换适配器仍完整投影。冷卡可见性在当前页装饰，保提供商过滤、完整子代理目录、runtime 权威与 G1 字节分页。
- `media/scope-rebind.ts` 共用附件和引用的同步条目迁移、预算回调及精确对象回滚；各 Store 持原 owner、scope、ID 校验和文件生命周期。
- ToolPermissionStore 复用 `settleJsonQueue`。普通失败可显式重试，资源 owner 的显式 `closeUnknown` 沿原共享规则保留；退出先等实际执行租约释放，再报告队尾错误，未新增业务状态锁。
- PTY 的读取、manifest 核验及惰性 loader 归 `src/host/native/system/node-pty-loader.mjs`；宿主与准备脚本复用，运行时退出对 `scripts/` 的反向依赖。构建边界撤去脚本例外，源码自动进入缓存键。保 ABI／可执行文件哈希、实际 close、先选 Node 身份再完整核 manifest，以及两阶段实际字节绑定；零自动安装或回退。
- 设置模型页和使用总览共用 `settings/panel_style/picker.rs` 的 Select／Popup 接线，各持业务动作和 scope。审查与下拉共用 `panel_feedback` 的指针与 160／220ms 反馈；按上一帧显示值反向接续，失效或换文件／侧别退休。提交图保独立时钟及选中底色上叠 hover 的语义。
- 普通侧栏和待处理浮层共用 `SmoothScrollHandle::vertical_viewport`，保嵌套内容、平滑监听、原生 Div 兜底的冒泡顺序。聊天与 Textarea 的阅读、caret／IME 门保持。
- `raytrace::control_spec` 共用现役连续参数的范围与滑杆步长；局部、全局配置仍接受范围内非步进值，显式 0、继承、Defaults、旧未知偏好和 shader 打包保持。
- `ui::replay_atlas` 共用 Lower／Topbar 尺寸、偏移和 16 B/px、16 MiB 局部预算。GlassSpan 保存当帧已准入布局；两侧各守光学／Frost／整帧准入，无新 pass、着色器变化或 GPU 读回。锁文件仅补既有本地 `pion-ui` 依赖边。

## 职责与目录

- `chat_view/`：`history_rows` 持行 Entity 与生命周期，`measurements` 持实高、虚拟几何、锚点、预热及可见预绘；原断言随实现保留。
- `glass_window/`：`graphics_frame` 持同设备帧和首帧回执，`frame_clock` 持宿主调度，`replay_layout` 持同帧玻璃／重放布局，`root_render` 持根绘制与输入捕获。原 GraphicsState／RootView 及关闭屏障保持。
- `backend_workspace/`：`chat_projection`、`queue_interaction`、`composer_media`、`owner_pump` 分持投影、队列、媒体和原顺序回执分派；Workspace 字段与实例不变。
- Node `main/agent/agent-bridge/`：显示投影、历史投影、会话来源、会话信息、命令和检查点六个模块；权限、队列、SDK 与写历史仍由原 Bridge owner 持有，未引入混入、代理或宽上下文。
- 32 个阶段文件与 picker 共 33 个文件按 `settings/`、`workbench/`、`workbench/git/`、`system/`、`terminal/`、`layout/` 归组，物理名称省去阶段前缀。`lib.rs`／`main.rs` 保兼容模块导出、Linux 条件与协议身份；当前源码型断言同步路径，历史收据留原快照。

此工作树的根文件规模：`chat_view.rs` 5181 → 3513 行，`glass_window.rs` 3495 → 2015 行，`backend_workspace.rs` 2947 → 1303 行，`agent-bridge.ts` 8939 → 8358 行；减少部分主要迁入职责模块。GPUI `src` 根层文件由 123 减至 91。

## 集中验证

复用本地 Node 依赖与 `nativeBuildRuntime` 指定的离线 Rust 缓存，无依赖安装。以下均已通过：

- Node 生产与测试 `tsc --noEmit`；前轮权限／目录／媒体／模型定向回归，以及接续的 AgentBridge 历史、队列、分叉、撤销、通知、检查点和 PTY 定向回归。
- `node --test` 的开发启动器、PTY 准备、背景源码与项目导航回归。启动器用隔离 HOME／XDG／SDK 根和 fixture；原始用户资料保持。
- `node scripts/build-native.mjs --node-only`：实际本地 Node 服务构件，未启动窗口。
- GPUI Cargo 根 `cargo check --offline --locked --all-targets`。
- GPUI 库的 `panel_style::` 和 `p4_git::review::tests`；二进制的 `history_geometry_tests`、`glass_window::`、`backend_workspace::` 定向回归。GPUI headless 绘制沿原测试平台；显式 Node peer 和 Vulkan GPU 的 ignored 用例保持未执行。
- `-p pion-ui replay_atlas` 及维护后端 `-p gpui-pre-wgpu --lib` 的默认纯测试，含注册 guard、正文裁剪、批次与 shader 静态校验。后端统计输出是合成时钟用例，保纯测试含义。
- 独立 Raytrace Cargo 根的 lib 检查、`replay_frost_band_count_and_image_charge`、`saved_controls_share_slider_bounds_without_snapping`。
- 静态 diff、旧符号引用、模块路径和共享边界核对；CI 新增维护后端默认纯测试入口，未触发远端 CI。

## 已修接线与验证边界

- 初轮拆分的 Rust 路径、测试导入、共享反馈泛型及 Rc 移动错误已修正。
- `readonly_lifecycle` 补齐两个可选系统路径字段。删除直接包含后端内部源码的重复 `frame_underlay` 集成夹具；同一注册断言保在后端 crate 单元测试，CI 显式运行该依赖，覆盖入口保持。
- 后端默认纯测试退出对未捆绑字体和离屏 GPU 支持的隐式依赖。指定字体和像素用例沿已有 `test-support` 显式启用；字体还需 `PION_GPUI_WGPU_FONT_FIXTURE_DIR` 指向原上游夹具，缺失时报错。未下载、复制或捆绑字体，生产继续仅用系统字体。
- 扩大定向检查暴露的旧 Node 夹具已按基线现役接口补齐：构造器的 `sessionSourceStats`、五参数后台工厂断言、撤销的 prepare／commit proof。撤销用例规范化临时根，在 Linux 验证实际 stop、exit 和全部 stdio close 后只追加一条 marker，恢复原正文与图片且不重启。
- 过时的 12000 字符队列拒绝断言改为长正文精确取回正例，保超量图片／格式拒绝及原 payload；生产准入未加回旧限制。

未执行全仓测试、可选字体／GPU 像素组、真实业务窗口、视觉或性能验收；未写真实 profile、认证或发起提供商请求。编译仍有未使用项警告，未自动改动无关代码；发行和平台门继续独立。
