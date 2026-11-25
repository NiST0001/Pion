# 会话展开持续热点：首轮优化

## 提交与源码范围

用户要求先提交再优化。累计源码与调查记录已完整提交 **708c6ab3**，提交后工作树干净，无推送。以下修复在该检查点之后，尚未再次提交。

本轮落地仅为 `sidebar/session_list/measured_row.rs` 的屏外子布局早退及 `session_list.rs` 的定向回归。GPU 原型均留临时目录，产品 shader、资源门、28段金环、玻璃、功率、积分、动效与帧队列保原。

## 屏外行修复

外层 `request_layout` 保原 occupied 高度与宽度，完整行高、全局 motion index/count 和滚动总高保持。prepaint 在取出 Button 前求以下交集：

- 完整按钮按当前 flight offset 偏移后的矩形；
- 当前继承 content mask；
- 仅部分折展行使用的原位 occupied aperture。

零面积直接结束子 prepaint；正面积继续原 enabled/role/menu、独立完整子布局和像素裁剪。这样保留移入视口的飞行动效，也继续沿原 marker/fade 测量与退休门处理选中玻璃和悬停。

定向回归保全部占位、滚动、字号和裁剪断言，新增移入、边界触碰、零高度与 partial 交集。两处 fixture 修正：屏外 label 无子 prepaint时按实际可见性断言；135ms展开的半程改为67.5ms，保原23px半行断言。

### 无窗口 CPU 对照

复用上一轮真实 `Window::draw` headless fixture，1714×1382、416px侧栏、同五包opt2，每case5预热＋40测量。前后为不同次执行；本轮外层总帧含 arena clear 与插桩，活跃命中、真实GPU、present和业务资料均未纳入。

| 会话数 | 原展开中位数 | 修复后 | child布局原→新 |
| ---: | ---: | ---: | ---: |
| 4 | 0.304 ms | 0.381 ms | 5→5 |
| 32 | 0.697 ms | 0.772 ms | 33→22 |
| 256 | 3.872 ms | 1.665 ms | 257→22 |
| 1024 | **24.555 ms** | **6.526 ms** | **1025→22** |

大列表中位数下降约73%；小列表本轮波动，保留原值，无提速断言。每帧实际render一次，全部外层行槽仍实测，完整屏外子布局退出。仍有 O(N) 按钮构造和外层布局，保留后续空间。证据：`/tmp/pion-sidebar-cpu-opt.7CBXO8KX/RESULTS.md`、`profile-summary.json`、原始日志；初次/回归失败及成功收据分别保留。

## GPU：保留原实现

对照均为同circle+真实28灯、当前source112sorted baseline、已有接受缓存及damage门，保持原分辨率和采样。正式采样等自家CPU阶段结束，未剔除低/慢样本。所有结果仅属指定共享GPU合成场景。

- 缩小源几何共享表：128/64/32槽光学中位数33.835/33.894/33.766 ms，收益微小。
- 直接读取shared cuts：34.076→33.474 ms，约1.8%，未据此合入额外复杂度。两方案固定姿态及8/50/65/129灯full/cache四平面逐位回归通过，产品资源门保持14,360 B。收据：`/tmp/pion-sidebar-cache.1VTD3sOv/RESULTS.md`。
- 六点显式展开：33.705→51.840 ms，host+实际finish 39.924→57.495 ms，回退明显，已丢弃。两个正式固定姿态四平面逐位通过；附加129灯clip用例的裁剪返回None，CPU unwrap失败在该正式提交前，故该用例未验。两臂预热提交此前均已实际finish，正式矩阵exit0、后续fixture错误exit101分账；无超时强杀或产品补丁。收据：`/tmp/pion-six-tap.AZkmvhhz/RESULTS.md`。

### 反射族与等待拆分

同shader，仅测量副本将 global reflection strength 从0.4调至0，4预热＋8样本/臂AB/BA交错：

| 边界 | 0.4 | 0 |
| --- | ---: | ---: |
| GPU lens interval | 34.603 ms | 0.528 ms |
| render_into CPU | 0.778 ms | 0.733 ms |
| 实际finish等待 | 39.957 ms | 3.823 ms |

CPU encode/submit/scope-pop均较短。主要开销随反射相关工作消融；该参数同时影响有限灯 R 和部分后壁 W，独立通道占比及调度仍待分离。消融仅供定位，产品反射强度保持。旧少数约1.48ms GPU间隔对应约35ms host等待的异常保原收据，原因未定；GPU与host等待独立列出。

证据：`/tmp/pion-reflection-ab.oKBMUeR2/RESULTS.md`，实际finish与runner exit0。**圆玻璃＋金环的主要GPU热点仍未解决**，后续继续跟踪。

## 实际工作树构件与验证

- 普通产品离线锁定构建exit0；工作树会话列表定向回归4 passed、exit0，保原两条构建dead-code告警。
- `/tmp/pion-sidebar-product.iceakO8x/pion-native-dev`
- SHA-256：`f706a2be6a1c196227015a8ba993f9d6c061bf878bed34620772aa12016ccdc5`
- `receipt.json` 保实际Cargo报告的二进制、源码/hash和profile检查，三份产品WGSL仍为检查点版本并核字节嵌入。
- 本轮无实际GUI、真实会话、系统输入/剪贴板或提供商请求。实窗持续帧、活跃焦点/IME及完整业务验收沿独立门；原未知资源与历史收据保各自范围。
