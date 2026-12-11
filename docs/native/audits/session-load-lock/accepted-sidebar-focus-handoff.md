# 已接纳侧栏点击的焦点交接

## 实窗依据

业务预览 441760／Niri 77 已成功搜索 Pion/main/ComputerUse。点击后出现 `catalog_navigation.rs::BLOCKED`：当前界面暂不可操作、未切换会话。旧正文仍为两个用户，SDK 恢复尚未开始；这证实点击已到 Root／Workspace，后续焦点资格重复否决，排除将该次等待计为 SDK 加载耗时。

## 修复

- Root 以原 `request_chat` post-hit 载荷投递及接续，临时 inactive／hidden 留作控件、绘制和光效资格；实际结构遮挡、drag、focus trap、IME 与 closing 沿原状态。
- Workspace 的 `sidebar_editor` 省去 self.active／window active／visible 重检，保实际冲突与 marked text。已排意图暂停时继续持有，派发前等待原编辑条件；owner／选择／目标退休仍清原意图，真实 RPC 持原票据至收口。
- 复用原 pending／source restoration，无新 token、来源证明、业务重试或消息重发。

并行修复调用被取消时已有片段落盘；主代理本地挂接 Root 测试，修正 fixture 变量遮蔽后完成验证，无重新远端批次。

## 验证与窗口

`/tmp/pion-list-final.drwKIl/root-focus-test.log`：Root 队列在 blur／hidden 后一次消费及真实结构阻断，1 passed。

`workspace-focus-test.log`：原显式 Node 合成 G1 夹具新增 inactive／hidden／显示暂停保最后目标、真实 Select／ACK、替换及退休，1 passed。实际 owner close 后清理临时数据，无 SDK／真实 Git。

`focus-build.log`：offline／locked 默认构建通过。此前 Node 317 与 Rust 62 的所属收据保持，此两项独立执行后为 Rust 64；私有 Wayland probe 继续独立待验。

旧预览正常关闭，捕获的四个 PID 在约 605 ms 内退出，无强杀。新预览 549005／Niri 84，Node 开发构件重建，原 profile／Pi 根；1200×1000 临时浮窗测试：663 索引标记于外部 click-call 后约 1060 ms 首次观察，构建模式约 2723 ms 确认，原模型／max 保持。正文上滚、轨道 603–636 及 613/663 点击／真实正文定位均通过。此数包含自动化开销，保索引、模式、Full 绘制及 FPS 范围区别，未同旧版作等条件比。

最终恢复工作区 ID 3、[2,1]、1714×1382 平铺，非焦点；结束控制 session，窗口保留。未提交聊天、修改模型／模式、登录或主动调用模型；阅读保存沿原逻辑。完整 IME、长期／平台矩阵另验，未提交或推送。
