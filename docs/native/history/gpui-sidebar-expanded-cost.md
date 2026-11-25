# 会话分组完全展开后的持续成本

## 范围与结论

用户确认：项目/分支箭头展开后，即使动效结束仍持续低帧率；Bot→普通会话仅短暂卡顿。按本轮明确许可，仅运行一次无窗口 CPU/GPU 拆分，全部使用本地生成数据；产品实现、真实会话/偏好、原窗口及画质保持原样。

已复现两个独立持续热点：

1. **选中圆玻璃与动态金环的组合**显著增加 GPU 光学成本。光学缓存与纯灯 damage 门均正常接纳，组合本身仍昂贵。
2. **展开行全量构造与屏外子布局**使前景 CPU 成本随全部展开行增长。文字缓存暖态命中后仍存在。

项目/分支箭头沿内存 Disclosure 更新（`sidebar/session_list.rs`、`tree.rs::toggle_disclosure`），未直接派发列表/历史/文件扫描；其后后台活动仍沿原 owner 和实际失效门。用户的真实输入、列表规模、外观及逐帧占比未读取或测量。

## GPU：36px 圆玻璃 × 28 段动态有限灯

证据：`/tmp/pion-sidebar-expand.JtE5UAdz/gpu/RESULTS.md`、`raw-samples.txt`、`gpu.log`、`gpu.status`。

同 Vulkan adapter/device/queue，1714×1382、DPI1、416px侧栏、静态合成 sRGB 壁纸。每组独立 Renderer 保原接纳状态，4预热＋8稳态样本；动态组时间每帧连续增加1/60秒。源代码直接复用当前 `session_orbit.rs` 的波形、功率、裁剪与28段，沿生产 `ChatGlass::new` 构造36px挂载圆，保实际9px厚度及0.75px倒角上限。

| 稳态合成条件 | optics dispatch | Lens GPU 中位数 |
| --- | ---: | ---: |
| 2恒定 idle 灯、2普通玻璃描述符 | 0/8 | 未执行 |
| 同上＋静态选中圆玻璃 | 0/8 | 未执行 |
| 同上＋真实动态28段金环，省去圆玻璃 | 8/8 | **3.507 ms** |
| 同上＋圆玻璃与动态金环 | 8/8 | **34.111 ms** |

静态组保留真实“未执行”状态，无沿用旧 GPU 时间。两动态组所有样本均获 `lamp_damage=Some`，scene/ui/geometry/material/chat/display dirty 均干净，仅灯上传变化；background/frost均未执行。只有2/3个描述符，`chat_count>8` 拒绝门与本组结果无关。

`session_marker.rs` 在选中行实际可见时登记圆玻璃、重新启用 `session_orbit_tick`；`session_orbit.rs::visit_orbit_lights` 每帧生成28段裁剪渐变胶囊；`SidebarView::advance` 因 orbit 持续通知重绘。展开动作让选中项进入可见区域后，该组合可以在动效结束后继续更新。

`lens_optics.wgsl:1763–1769` 取挂载圆命中；`:1937–1953` 在像素足迹子采样内调用有限灯辐射；`lens_area.wgsl::lens_graded_ggx_source` 再执行逐灯分段与六点积分。曲面子采样、有限源积分及可见性形成嵌套工作。当前矩阵定位到这一交互，R/T/W 的独立占比、寄存器/内存瓶颈仍待拆分，尚无具体指令热点结论。

四组固定顺序、共享GPU，小样本约9.73倍差异仅属本次合成条件。负载端点17%/18%包含冷准备及等待，保留环境边界。四平面各读回一次证明提交/读回完成；不同组故意改变组件，无像素相等或可加分段断言。该复现没有窗口 surface/present。

## CPU：屏外行仍逐行布局

证据：`/tmp/pion-sidebar-expand.JtE5UAdz/cpu/RESULTS.md`、`profile-summary.json`、`logs/run.log`。

GPUI headless，仅假窗口平台、无GPU/Wayland/X11。保当前五包opt2及开发检查，合成 BackendProject、scroll=0、Disclosure已稳定、选中首项。每个条件1冷帧、5预热、40重复帧；计时内显式真实 `Window::draw`，独立断言 render/prepaint/child-layout 每次执行。总帧含 arena clear 与原日志成本；headless 控件非活跃，无实际命中/焦点及灯发射成本。

| 会话数 | 折叠 CPU draw 中位数 | 展开 CPU draw 中位数 | 展开 P95 | 可见 / 屏外 / 子布局行数 |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 0.260 ms | 0.304 ms | 0.356 ms | 5 / 0 / 5 |
| 32 | 0.242 ms | 0.697 ms | 0.808 ms | 22 / 11 / 33 |
| 256 | 0.245 ms | 3.872 ms | 6.877 ms | 22 / 235 / 257 |
| 1024 | 0.263 ms | **24.555 ms** | 29.105 ms | **22 / 1003 / 1025** |

多出的一行为项目组。1024会话时，内部prepaint中位数13.147ms；纯 `project_rows` 14.788µs、`occupied_heights` 0.801µs。此次主要 CPU 放大集中于全量组件构建、屏外布局与预绘；暖态 `native_shape` 中位数0。真实业务的组织/排序、pending与未读规模另有成本，本轮未加入。

`session_list.rs:165` 起创建全部正高度/正opacity行；`session_list/measured_row.rs:64–72` 仅将屏外控件禁用，`:109–120` 继续对子树 `prepaint_as_root`。orbit及其他活动动画持续重绘时，这些工作每帧重复。

## 收尾与后续

- CPU一轮定向执行退出0，368个真实headless draw记录，全部计数断言通过；GPU正式采样等CPU阶段结束后才开始。
- GPU仅一轮四组矩阵，各次提交/读回和每个Renderer释放前实际finish成功，最终设备等待无捕获错误，测试/runner退出0；未改其它进程。离线初次编译缺少测试埋点的失败日志与成功编译分账保留。
- 本轮源实现零修改，仅补调查记录；GPU/CPU成本独立，原实窗/历史成本收据保各自快照。无实窗FPS或输入延迟结论。
- 后续优先收敛挂载圆的有限灯多重求值，再对完全屏外行跳过子布局；保原28段光源、功率、玻璃、动效与像素采样。具体优化须先证明画面对照与实际收益，未知继续沿原保守路径。
