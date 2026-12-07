# 会话打开：原选择流程与最后点击交接

用户反馈部分会话能打开、部分无法打开或行点不动。本轮静态确认了目录／普通行分流中的额外前置与丢点击路径，并以隔离回归验证修复；用户具体会话和当前窗口表现仍待重启确认，未读取真实 profile 或会话文件。

## 已确认的差异

- 当前 cwd 已登记行走普通选择；目录专有或跨工作树行此前还在点击时复核 Git、项目登记及会话文件 size／mtime／ctime。目录已显示、文件正常追加或 SDK 改写后，旧文件戳仍可在 SDK 打开前拒绝点击。目录刷新、部分探测失败及拓扑状态也曾影响有效行的打开资格。
- 目录 A 的 Select 在途时点 B，旧路径会消费 B、退休 A，却没有保留 B。等价刷新同样可使 A 的正确回执失去采用资格。
- 目录／元数据刷新会全局清行按压；Running／Idle 筛选下临时清空 facts 也可吞按压。折展行还要等 70 px 整个行槽，60 px 按钮已露出时仍暂时停用。
- 模型目录读取和后台运行 RPC 被目录选择的全局 pending 前置一起计入，形成普通／目录行的额外差异。

## 当前接线

### Node

`src/host/agent-service.ts` 与 `src/host/native/conversation/conversation.ts` 共用原 `conversation.select`。旧 `catalogSource` 兼容解析，点击不再调用目录文件戳／Git／登记二次复核；独立项目选择器与只读目录原验证范围保持。实际历史读取、旧格式迁移和明确 Resume 继续归原 Bridge／SDK，信任、权限、真实请求与清理 owner 保持。

已接受选择的 host bookkeeping 在原同步选择提交内发布：草稿选择、text transport、view epoch、business incarnation 和私有 receipt 保持同次逻辑意图。按结构／原选择修订判断真实变化，字段顺序及幂等同意图不退休业务请求。Select 的正面 ACK 确认逻辑 intent；早期首发已 bound、但返回 not-sent 时，重选原意图仍可核验，实际 bound 继续由 canonicalTarget／原运行时持有，无回滚或重发。

### Rust 导航

- 已从侧栏实际按钮捕获的精确目标复用原打开入口；刷新／普通失读保已发布行，partial 缺项保捕获意图。只有较新的完整结果明确移除／换身份才否定旧意图。目录／Git 探测状态与打开资格分离；整理和 Git 写仍核原独立来源。
- 至多保留一个最后未提交侧栏目标。已有目录 Select 和必要来源重登记持原票据至实际收口；连续 B／C 仅交接最后 C，不重发已调用项。受替代 A 的 ACK 省去 A 的历史／Resume，再沿原来源恢复交接 C。普通行和本地草稿沿原入口；真正换页、连接／选择归属变化或目标移除退休意图。
- 纯导航省去全局 `mutation_pending()` 前置。后台 Send／Resume／Start／Abort 等 RPC 继续留原 pending map 和 owner，发送准入及真实收口保持；选择只协调原 host-selection hold、实际 Select 和来源恢复。模型目录只读请求退出 host-selection hold，实际 Apply 仍由原持有者收尾。
- 首发分配的真实成功回执若先于目录 ACK 到达，同来源 route／epoch／选择修订只更新捕获来源到实际已绑定目标，保目标原 ticket／revision；失败恢复沿已绑定来源。真正用户换选、退休或迟到回执仍拒绝。

### 侧栏

行按压与工具按压分开，按实际 `cwd/path/id`／行键持有。无关改名、目录或 Token 元数据更新保有效按压，同 scope 路由保 facts 至同帧完整投影替换；真实移除／换 SDK ID 退休。闭组即时退休所属按压，同帧重开也不复活旧按压。

按钮按像素对齐后的实际 bounds 与滚动／折展裁剪交集命中；只露出尾间距、屏外、导线和留白保持无命中。原 Root 窗口／模态／拖拽、实际 IME、焦点和停驻编辑 Entity 保持，无新增锁、计时器、票据系统或过程提示。

## 验证

收据目录：`/tmp/pion-session-open-fix.8R3of3/`。

- Node 类型检查通过；7 个定向文件 225 项回归通过，覆盖目录／文件变化、普通源选择、早期 bound 失败重选、幂等字段顺序、原草稿及模型控制。
- GPUI library／bin 296 + 565 项通过；常规运行的 10 项 ignored 含新增显式 stdio 用例，原忽略范围保持。
- `backend_workspace::catalog_navigation::tests::select_and_editor_busy_preserve_last_click_across_partial_catalog_and_superseded_ack` 精确运行 1 项并通过。合成 peer 核实际 Select ACK／Source 恢复、B／C 最后点击、partial、来源真实在途 Send 保槽及 A 不触发历史／Resume，无 SDK 或提供商调用。
- release GPUI／Node 和离线 debug 构建通过；静态 diff 与 hash 收据最终登记。保原 `transcript_with_clearance`／`registered_session` dead-code 警告。
- `round1/` 保删除目录专用 selector 后漏调旧测试的类型／回归失败；`round2/` 保 headless fixture 同步 quit 导致 run-loop 等待。该 fixture 的 Node／owner 及临时目录已正常收尾，核原测试 PID、cwd、exe／hash 后仅终止该测试进程；改为既有异步 quit，最终精确用例正常通过。业务进程未操作。

最终二进制：

```text
debug   $HOME/.cache/pion/gpui-migration/rust/target/debug/pion-native-dev
SHA-256 2237961e9d331cb2aaa2116f5ad2bb06339809b5bf8e55e82554df262c1f5c40
release $HOME/.cache/pion/gpui-migration/rust/target/release/pion-native-dev
SHA-256 01eadfd6cd7d657d408b7f2e5b6846bcadd824913c70f59c20b68c322b9c93cc
```

本轮无新依赖、网络、真实 profile／日志读取或写入、认证、提供商请求、GUI／系统输入、业务窗口重启及 Git 写入。用户现有改动、偏好、会话和草稿保持。实际窗口／IME、原始后端事故及平台验收继续留任务 #10，性能反馈留 #9；旧收据守各自快照。
