# 历史定位、选择器、顶栏透射与发送控件

## 本轮范围

- 历史短条从当帧 Composer 可见上沿向上找最近用户行，包含部分露出的用户消息；完整索引、真实 SDK 身份、阅读保存及跳转协议保持。Main 每帧清旧测量，兄弟 prepaint 写实测，历史 paint 读取；SourcePending 只保同源显示。
- 模型／思考入口按停驻原稿后的单行搜索预算，挂载、持有、Escape 和推拉共用空间来源；真实动作仍核当帧可见范围和原 Root／IME。缩窗期间停用命中，等待搜索框自然提交或取消组合文本后恢复原稿、选区及撤销栈。选择成功保关键词和面板。
- 思考滑杆每次 release 同步消费原手势，再经原动作单次提交；旧异步 release 沿原 Origin 退休。同次打开内复用 SliderState 和 FocusHandle，pending 停用提交，回执后保实际键盘焦点；移焦后保持用户意图。
- 普通 Oneiron 单栏对话与已接设置正文延伸到顶栏后，91 logical px 初始留白放在原 scroller 内；行高缓存、阅读坐标、End／跟随及短窗悬浮阈值计入该留白。Dock 测量和分栏仍沿原顶栏下空间。外观标题进入原滚动器，Main 重复标题退出。
- 原 Button 改为左三角、发送／开始对话文字、右箭头；暖橙有限灯复用实测裁剪和宿主时钟，hover 160 ms 渐亮、220 ms 渐暗，快速反向接续当前亮度。原停止、Enter、斜杠、队列、IME 与可访问行为保持。顶栏选中短线共用有限灯反馈。

## 同帧光学与资源

- 单一局部 replay atlas 分 Lower／Topbar 两带；Lower 优先采用最前 popup，否则沿 Composer。Topbar 取实测 3003 后同帧正文；普通正文 Raised 仅在该范围让位，真实 popup 保原前景。clear T 与 Frost 均固定到所属带，范围外回到同帧壁纸。
- 背景 Frost 保原 layer 0。额外 replay Frost 使用独立 texture-array 层，单带一层、双带两层，seed／reduce 按 Z 层共用 dispatch。3000／3003 Oneiron 缺省磨砂为 0.40，局部／全局显式零及继承保持。3003 零磨砂时，后方 Raised 的包围盒重叠独立于 Topbar Frost 计费。
- 原三张局部裁剪合计 16 B/px、至多 16 MiB；atlas padding 和 Frost 实际层数均计入原 checked 1 GiB 门。3840×2160 双带 replay Frost 为 44,224,320 B。原有限灯、反射、一次 lens／resolve 和无生产 CPU 读回保持。
- GPUI 去重 Params 为 32 B、六个绑定；源身份、物理裁剪、覆盖率和 replay AA key 共同控制锐利墨迹去重。半像素 DPI、出场 ghost、导航与 popup 保明确绘制顺序。

## 后端排查与收敛

用户遇到的那次后端退出缺原始堆栈，本轮修复与该事故的对应关系仍待实窗复核。

1. 原生模型／思考修改只经捕获 backend 读回确认，省去无关整棵 session tree 的刷新。成功换模型即使没有 SDK `model_changed` 事件，也发布带新 revision 的 scoped metadata hint；状态栏沿原 State 读取更新。
2. 锁定 SDK 的思考设置丢弃负响应，现经原共享 RPC helper 捕获匹配 client、命令与请求 ID 的真实负回执。明确失败只结束当前请求，可随后显式重试；真实 pending、超时和管道未知沿原共享 owner 收尾。无新增原生长期锁、自动重发或备用执行路径。
3. 超预算 State 可省略 replay，显式 `_pionReplayOmitted` 保模型、思考与来源；Rust 保留同 revision 完整回放的采用资格。普通截断回放及真正空回放仍沿原语义。
4. 投影／响应编码的普通失败收口原请求；物理管道错误沿原连接 owner。匹配 State 读失败保同源最后已确认的运行事实与 Stop，清除本次读 ticket 并显示错误，保持原正面 idle／FIFO 门。显式 null、真实换后台和退休仍走原规则。

## 验证记录

统一离线验证与构件已完成。收据根：`/tmp/pion-rail-picker-header.d1m6rZ/`；`round3/complete.json` 对应最终类型及 Node 结果，根目录 `complete.json` 对应最终 GPUI Rust，`gpu-complete.json` 和 `build-complete.json` 分别记录 GPU 与构件。

已完成：Node／测试类型检查，10 文件 328 项 Node 回归，GPUI Rust 294 库项加 533 bin 项共 827 通过、原环境相关 9 项忽略；16 项 shader 校验，Frost 层数／预算 CPU 回归，以及两项明确 transmission-only 的 Vulkan 像素回归。`npm run build` 的 release GPUI／Node 六入口与共享 ESM，以及 offline／locked debug GPUI 构建通过。GPU 核实 full-height Topbar、部分像素／AA、普通 Raised 让位与真实 popup、Lower／Topbar Frost 互不串源、显式零磨砂和撤销；每个选择器均实际运行一项。

最终构件：

```text
debug  $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA256 08e41d3643dc5078634072d0b053e9066017689c8c54998bd2beaa9abd62db7b
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA256 bd3a6542bd96fe8674e4718203171240122fbeab1bd4bab7e4c08e3c0d73c478
```

构建仅有 `registered_session` 及测试兼容入口 `transcript_with_clearance` 的 dead-code 提示。最终 `git diff --check` 通过；首轮构件保留在 `build-round1/`，最终构件覆盖后续滑杆焦点修正。

中间失败保留在 `round1/`–`round5/`：补齐新增函数参数及测试字段、修正旧单带断言；新增 headless fixture 改用已有异步 quit 生命周期，原早退等待的纯测试进程核 PID／exe／cwd 后结束；滑杆测试揭示 Tab 标记被旧 FocusHandle 覆写，已修正；IME 退场回归分别验证自然提交和原 Textarea 的 Escape 取消。

业务窗口未重启，真实 profile、认证、模型服务、真实 Git 写入与插件安装均未操作。未执行实窗／截图或帧率比较；完整 Coarse R/W replay 及独立 gpui-wgpu 缺依赖门仍归原验收任务。旧收据保持各自范围。
