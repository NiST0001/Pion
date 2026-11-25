# 玻璃光学截点优化与呈现调用归因

## 源码变更

在已有未提交优化上，仅继续收敛裁剪渐变灯的源几何计算：固定截点在工作组准备时排序、精确数值去重；接收点的两个动态截点沿有序集合合并；源侧 reciprocal、裁剪边界和 flags 共用。非零积分区间、原六点规则、功率与累加顺序保持。无降低分辨率、样本数或动画更新率。

`LensGradedSource` 从 80 B 到 112 B，128 项及原掩码合计 14,360 B，CPU 设备准入与回归同步。原少灯、超容量和采样越界回退保留。

独立离线 Naga、截点边界及设备限额回归通过。冻结的 1600×900、30 灯重场景，两个 pose 的 RGBA/HDR/guide/R 共八次逐位对照均为零差异；交错各八个 GPU timestamp 样本，光学 p50 **34.206880→31.985216 ms（−6.49%）**。这是指定合成场景的通道收益。证据：`/tmp/pion-graded-next.mavWYtH4/LANDED_RESULTS.md`。

实际产品 GPUI 默认二进制离线构建通过，构件独立保存：

- `/tmp/pion-gpui-product.226lhhBi/pion-native-dev`
- SHA-256：`0aa19d28276a16403c3814f38e78beceee80bf90670f1698a4a320fd5c0dada4`
- `receipt.json` 记录真实工作树、源码指纹、三份嵌入 WGSL 与限额门。该产品构件未自动替换任何现有窗口。

## 实窗 A/B 与驱动计时

用户批准一次隔离原画质、合成壁纸窗口，测量副本为 `/tmp/pion-optics-present.09n7zBfn/`。两套 compute 只更换旧/新 `lens_area` 与 `lens_lights`，其余同设备、队列、surface、resolve、dirty 和认证工作组策略共用。初始化与两套管线编译完成后开始计数，32 帧预热，160 个正式样本按 ABBA 交错，各 80 帧，40 个完整 active 块。

实际目标 1714×1382、DPI 1，22 盏灯、2 个临时玻璃描述符；两 ARM 几何指纹恒定且一致，灯沿原时钟连续运动，每帧完整灯指纹均记录。正式样本全部 active/visible，全部实际执行 optics，无底图复制或无光学帧混入。GPU 查询 skipped/pending/retired 均为 0；192 个 host/core/HAL 呈现和 CPU/GPU 记录完整关联；实际退出码 0，Node stopped、实际 exit 与 stdout close 均已观察。

### 同轮结果

单位 ms，p50 / p95：

| 指标 | A：之前的源几何共享 | B：有序截点与源不变量 |
| --- | ---: | ---: |
| GPU optics | 4.572 / 4.915 | 4.609 / 5.001 |
| Host present 调用 | 5.234 / 5.993 | 5.440 / 6.145 |
| wgpu-core prepare | 0.0933 / 0.1381 | 0.0939 / 0.1334 |
| wgpu-core command-indices 取锁 | 0.00012 / 0.00018 | 0.00012 / 0.00016 |
| Vulkan swapchain 取锁 | 0.00049 / 0.00074 | 0.00052 / 0.00068 |
| `vkQueuePresentKHR` 调用本体 | 5.078 / 5.850 | 5.291 / 6.019 |
| wgpu-core present 总体 | 5.225 / 5.987 | 5.432 / 6.137 |
| scene 构建开始→present 返回 | 15.023 / 16.927 | 15.440 / 16.618 |
| 连续 active 的 present 返回间隔 | 16.379 / 18.615 | 16.520 / 20.228 |

新路径在本轮普通诊断布局下**尚无显著实窗收益**。40 个完整 ABBA 块中 optics 有 15 块变快，配对 A−B 中位数 −0.056 ms；present 有 17 块变快，配对中位数 −0.084 ms。重合成场景的 6.49% 收益与这个结果分别记账。

本轮开始前显卡总体利用率约 71%，采样结束约 11%，VRAM 使用亦下降；这些端点只说明外部负载条件发生变化。上轮约 38 ms 与本轮约 4.6 ms 的跨轮差值保留环境差异，收益归因使用同轮交错 A/B。窗口测量本身未冻结到相同 lamp pose；画面精确对照沿上节的独立冻结场景。

### 呈现阻塞归因

实际调用链：GPUI `queue.present` → wgpu-core `surface_present` / `Queue::present` → Vulkan HAL → `vkQueuePresentKHR`。本轮 native Vulkan 调用占 core present 总体的逐帧比例 p50 约 **97%**，几处锁的等待均低于 0.001 ms。core prepare 约 0.094 ms。

常规源码路径未增加显式 GPU 完成等待。GPU 执行、驱动内部工作及 WSI 阻塞可与 present 调用区间重叠；本轮定位到 API 边界，驱动内部 on/off-CPU 与 GPU 调度尚未独立归因。

产品保留原 Mailbox 优先策略、latency=2、同线程/同 surface、frame callback 和退出屏障。无插入 Wait、加深帧队列、异步线程、改 FIFO 或提前 acquire 等等待转移。应用锁优化的可见空间很小，进一步降低呈现等待仍需实测真实 GPU 光学工作及调度影响。

## 验证边界与收据

- GPU pass 与各层 CPU present 相互重叠，独立列出。无屏幕呈现反馈、显示延迟或真实显示 FPS 结论。
- Vulkan / wgpu-core 埋点只改临时复制目录，原 registry、依赖和产品后端均保原样。每层逐帧日志在自身计时区间外；HAL 日志仍包含于上层 core 调用，仪器开销在原报告中说明。
- 实窗原始记录及机器统计：`/tmp/pion-optics-present.09n7zBfn/{logs/run.log,ab-summary.json,ab-summary.md}`。
- 成功测量日志 SHA-256：`e6ac2287da4b751d3f8c110b1b0797328c67ecb62fd4d5a81961a2ab8e3e2a99`。
- 测量构件 SHA-256：`4d27dfb640fa07a62745a107d7d6488ded24fb525069b7ef47cd60c3009878a2`，与上节产品构件分开。
- 新优化、回归和文档留在工作树，未提交；原用户改动与旧失败/未知收据保留。
