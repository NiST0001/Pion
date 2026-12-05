# GPUI 菜单光源层级与本地草稿

## 本轮修改

### 前景遮挡

原 resolve 在玻璃滤镜之后叠加直视有限灯，仅核灯体覆盖率，缺少菜单等前景玻璃的深度／裁剪遮挡。侧栏角灯因此会清晰露在右键菜单上。

- `native/raytrace/src/shaders/lens_direct_visibility.wgsl` 复用同帧临时玻璃描述符、实际灯面深度、有限灯形状与最终像素足迹。较近前景的轮廓／裁剪覆盖取并集，与灯体在相同位置求共同面积；灯在前、圆角外、剪裁外或无遮挡时保原覆盖。
- 细线、薄环与凸梯形擦边支持以源边界、圆弧转折及像素足迹交点分段，保正权重积分。候选粗筛限活灯覆盖区域；使用原 64 表面预算，无新增 pass、目标、CPU 读回、计时器或依赖。
- `lens_core.wgsl` 接入可见覆盖，源的原功率、RGB、反射、透射与色散保持。Composer 挂灯与顶栏灯使用各自实际灯面。
- `native/gpui/src/glass_window.rs` 将斜杠、项目、媒体与会话菜单的前景几何登记与单一重放准入解耦。多浮层或重放未准入时仍保实测前景层级；单一重放继续核原 owner、裁剪与预算。每张玻璃只占一个原表面槽。

### 本地草稿菜单与清理

侧栏已有 `local-draft:<UUID>` 行，原菜单只接真实会话目标，导致恢复的新会话草稿缺右键入口。

- 本地未发送草稿复用原菜单，提供「打开会话」「删除草稿」。已保存会话继续原菜单与二次确认。
- `drafts.discardLocal` 只接本地 key；已有记录须匹配当前连接实际返回的目录行或成功 load/bind 的完整 key／修订，再由原 `NativeDraftStore` 核最新 CAS。无来源的 CAS 0 只允许缺失记录的无写入空操作。
- 删除未选中项保留当前会话、编辑稿与 IME；准确成功回执后退休该 UUID 路由和编辑缓存，并过滤迟到的旧目录回执。未落盘空稿的删除保持无写盘，原 blob 保留策略不变，无 SDK 或认证启动。
- 另修首次 Send 分配后的清理竞态：同一目标的新选择 ACK 先到时，用已确认修订清原 UUID／CAS；清理已发出时保持该请求的冻结回执。普通 clear、A→B→A、同 key 新 load/bind 与真实 pending 继续沿原门。

接缝：共享 `native-drafts.ts`／`agent.ts`，Node `draft-store.ts`／`draft-service.ts`，Rust `agent_wire.rs`、`backend_drafts.rs`、`backend_workspace.rs`、`backend_workspace/session_menu.rs` 与 `sidebar/`。

## 用户指定的两条清理

用户明确授权删除截图中的两条新会话。只核默认实际 profile 的草稿元数据，唯一对应两条 present local 记录，均无附件与引用。操作时未发现 GPUI／native sidecar 写入者，其他运行实例保留。

通过原 Store 的 `discardLocal`，按完整 key 和已核修订逐条发布 tombstone；发布前核原 journal 来源，等 Store 实际收尾。最终确认两条均已清除、present local 数为零，其他记录和 rewind 数据逐值不变。未删除 SDK 会话日志、图片 blob、认证或其他记录。实际 UUID、修订及文件 hash 仅留本机元数据收据：`/tmp/pion-menu-layer-draft.6na0Lc/cleanup-receipt.json`。维护进程已正常结束。

## 验证

本轮复用既有离线缓存和临时 fixture，未安装依赖、进行认证或向业务提供商发送对话。上节两条草稿清理为用户明确授权的真实 profile 写入；测试与该动作分别记账。未启动／重启业务窗口，实际右键操作与视觉观感待用户重启确认。

主收据：`/tmp/pion-menu-layer-draft.6na0Lc/`。

| 范围 | 结果 | 日志 |
| --- | --- | --- |
| TypeScript 检查 | 通过 | `types-final.log` |
| Node 四文件：draft-store、draft-service、conversation、prepare | 153 通过 | `node-final.log` |
| GPUI 库与 bin | 282＋482 通过，8 忽略 | `rust-final.log` |
| WGSL／绑定与生成验证 | 13 通过 | `shaders-final.log` |
| 硬件 Vulkan 定向像素回归 | 实际运行 1 项并通过；仅透射模块，R/W 关闭 | `gpu-verified.log`、`gpu-verified-owner.json` |
| `npm run build` | GPUI release 与 Node 服务通过 | `build.log` |
| offline/locked debug 构建 | 通过 | `build-debug.log` |
| 静态 diff | 通过 | 最后 `git diff --check` |

GPU 用例 `renderer::tests::lens_preview::front_menu_occludes_only_the_covered_part_of_a_back_light` 覆盖无重放时的菜单遮挡、1.25× 最终目标、独立半像素裁剪、圆角漏空、极细斜线共同覆盖、薄环／凸梯形全遮与镜像露出、实际灯面前后关系及菜单退场。完整 R/W、所有灯形与实际窗口组合继续沿独立验收门。

首轮两次 GPU 探针失败保 `gpu.log`／`gpu-final.log`：微小信号的比例断言遗漏独立 sRGB8 读回量化，提升探针功率又命中原 `1e4` 灯限幅。最终恢复原探针功率，按实际读回字节导出的线性误差界核比例；全遮断言仍精确为零。Node 首轮同步修正过时的 raw JSON 预算假设及 BOM 引用夹具缺 ID，保 NUL／BOM 断言；生产解析预算保持。最终数量按上表计，早轮失败和重叠通过各归原快照。

构件 SHA-256：debug `05350f6d790b24b1b20fb454dd6ef33ed9db6627c8e3ebd00853c585276724ad`；release `093e7f8b786e25d0389ea2a0f89f36f65a011886aedd679897a74c4603ceafad`。

色散性能继续按用户决定暂缓。此前 Coarse＋前景重放初始化超时、standalone WGPU 离线依赖缺失、usage-ledger 独立失败、旧未知 GPU owner 与真实业务／发行门保原范围，本轮结果覆盖上表。
