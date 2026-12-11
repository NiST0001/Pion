# GPUI 插件与认证单次意图接线

## 范围

已读 `cleanup-node-gates-followup.md` 及功能约束的设置／认证相关章节。生产修改限：

- `native/gpui/src/settings/plugins.rs`：当前插件 backend 状态与 UI 共置于此，仓内无独立 `backend_plugins.rs`。
- `native/gpui/src/backend_auth.rs`：当前全局认证动作、状态与面板文案共置于此，仓内无独立 `auth_overlay.rs`。
- 插件纯状态回归位于 `settings/plugins_tests.rs`；认证动作回归位于 `backend_auth.rs` 内。

`settings/auth.rs` 的原 Transport 与身份接线复用，未编辑。保留进入本轮时已有修改；未编辑 Root、共享 shell、Node、domain 协议或 AGENTS。模型／工具 deny、ask、trust、权限 pipe 保持。

## 实际接线

### 插件

安装／移除点击直接沿现有 `prepare(action, source)` 发送一次明确意图，接纳其 `mutation` 回包。旧风险 ticket、Confirmation payload、第二次确认／apply 方法及 UI 退出；目录中的「准备安装」改为「安装」。

同一个 Mutation flight 携原 action/source，保留实际请求至原回包；重复点击沿原 busy 槽收口。隐藏、切页后仍接纳同 epoch 的原 mutation 事实，保留草稿和筛选；旧 epoch 回包按原 owner 退休。mutation 结果、原操作查询与丢失回执记录沿原实现；零自动重发。

### 认证

点击明确提供商的 OAuth／API Key 登录后，直接 prepare；原 Prepare flight 保存 provider 与 authType，实际 prepare 回包后沿同次意图 begin/login。推送目录先到时仍等待原 RPC 回包；同修订回包可复用已采用目录，避免重复准备或第二次确认。重复回包沿原 ticket 只消费一次。

准备目录按钮直接执行原 prepare，额外启用确认退出；登出原确认保留。隐藏／owner 退休清理尚未 begin 的续接意图，原 prepare 请求仍等实际回包。失败收口后无自动登录或重发。

缺 opener 时 OAuth 登录继续可选；waiting 状态使用原 `links[].label` 显示认证 URL，供手动复制，同时保留原 OpenLink 可用性条件。无自动 OS 打开、剪贴板或新外链请求。

## 验证

使用既有离线 Cargo 缓存与 toolchain `1.98.1`：

```sh
CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home \
RUSTUP_HOME=$HOME/.rustup \
CARGO_TARGET_DIR=$HOME/.cache/pion/gpui-migration/rust/target \
RUSTUP_AUTO_INSTALL=0 \
cargo +1.98.1 test --offline --manifest-path native/gpui/Cargo.toml --lib p4_auth::tests -- --nocapture
```

原认证 Transport 的 12 项纯单测通过，涵盖 owner／epoch、实际 pending、精确 API Key 类型、opener 单槽和回包身份。日志：`/tmp/cleanup-auth-plugin-ui-transport.log`。

尝试同缓存运行 `--bin pion-native-dev backend_auth::tests`，测试目标编译被范围外既有错误阻断：`native/gpui/src/backend_chat/status.rs:117` 从 `conversation_state` 导入不存在的 `Selection`（编译器提示 `crate::backend_chat::Selection`）。未修改该文件。日志：`/tmp/cleanup-auth-plugin-ui-auth.log`。新增认证动作与插件回归仍待该编译问题修复后执行，未记作通过。

新增回归覆盖：插件直接 prepare→mutation、实际 pending／隐藏保原回执、精确来源拒错与零重发；认证 prepare→begin 的精确提供商／类型、推送先到、重复回包、隐藏／失败收口、缺 opener URL 显示。

限定文件静态 diff 核对已执行。未运行真实 Auth、CLI、SDK、网络、GUI、用户资料操作或发布；纯 Transport 通过的范围独立于新增动作与实窗验收。
