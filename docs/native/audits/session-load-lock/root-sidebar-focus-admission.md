# Root 侧栏点击消费与焦点

## 源码

- `native/gpui/src/glass_window/root_render.rs` 仅修改侧栏请求消费小节及一个配套方法，既有顶栏／光学改动保留。
- Root 通过 `take_sidebar_chat_request` 消费原 `SidebarShared.request_chat`；窗口 inactive／hidden、`backend_visible` 和普通 `tab_input_blocked` 留在显示／输入资格侧，退出已接纳点击的二次否决。
- 同一结构资格供首次 `request_sidebar_session` 与 `drain_sidebar_session` 使用；待处理点击的接续继续沿 Workspace 原队列及选择修订。
- 首页退出及 Chat 页签选择采用相同的已接纳请求资格，省去原 `blocked` 中窗口活性的重复否决。顶栏 `set_input_guard`、Dock enabled、`set_active(owner_visible)`、`project_sidebar` 和其他绘制／灯光门保持原值。
- closing、设置／context、F12、媒体／项目／workbench 模态、picker、Dock resize、drag、focus trap、侧栏及当前呈现输入的 IME 沿原真实状态检查。无新 target/source、nonce、排队框架及 SDK／模型／权限变更。

## 回归及父挂入口

新增 `native/gpui/src/sidebar/root_sidebar_focus_admission_tests.rs`，请父代理在 `sidebar/mod.rs` 模块层挂载：

```rust
#[cfg(test)]
mod root_sidebar_focus_admission_tests;
```

主代理已在 `sidebar/mod.rs` 挂载该子模块，并修正测试内载荷变量遮蔽；沿现有私有 `SidebarChatRequest.key` 构造真实 post-hit 队列载荷，保持生产字段可见性。

测试使用 headless SidebarView，先 focus，再将精确 Pion/main/ComputerUse 载荷放入实际 `request_chat`，blur 后核 headless inactive／hidden，调用生产 Root 的同一个 dequeue／admission 方法；核载荷原样交付、一次消费、无新请求时待处理 drain 资格继续成立、结构阻断仍返回 false。窗口始终 hidden／inactive，无整体开启隐藏控件。

此测试覆盖 Root 消费接缝，未启动 Workspace／SDK，也未覆盖物理点击采集；已有 sidebar 点击与替换／移除测试继续负责前段身份退休。若将旧 `window.is_visible() && window.is_window_active()` 附回该生产 Root 方法，inactive 断言后的 `exposed` 断言将失败；主代理后续执行该实际 Root 接缝测试通过；原实窗重复焦点拒绝与修复后成功打开分别保留收据。

## 静态检查与验证范围

- 已阅读功能约束的当前业务、项目侧栏章节，并复核 AGENTS 约束。
- 已检查当前 diff；原顶栏布局及光学改动保持。`git diff --check -- native/gpui/src/glass_window/root_render.rs` 通过。
- 本分工静态交付后，主代理完成挂载、Root／隔离 G1 回归、offline 默认构建及正常换窗实测，详见 [交接收据](accepted-sidebar-focus-handoff.md)。无新增安装、Git 写、提交或推送。
- Workspace `sidebar_editor` 及 owner pump 由另一子代理处理；父集成时应核其延后 peek／drain 与本处结构资格一致，避免旧 active／visible 在其他调用点重新否决。
