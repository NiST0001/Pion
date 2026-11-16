# GPUI P0：启动诊断纯状态探针

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

依据 [Wayland 决策](gpui-p0-wayland-decision.md)，当前先推进常见非空 `WAYLAND_DISPLAY` 路径，socket-only 保留后续。新增 [`startup_state.rs`](../../../tests/fixtures/gpui-p0-probe/src/startup_state.rs)，仅由 fixture 的 `cfg(test)` 引入；它接收测试构造的枚举事件，全部状态在内存中，未读取环境、创建平台、调用 Wayland 或启动被观察进程。

## 模型与边界

- 单一模型 owner 持有跨轮次独立递增的 source token；同轮重新绑定来源会退休旧 token，下轮清空全部绑定，计数器保留；溢出拒绝绑定。来源分为 owner、诊断、进程、stdio、报告器，事件须匹配来源与当前 token。此机制仅模拟同一 owner 的身份隔离，token 本身无认证能力，跨 owner/重启及真实 child 绑定待设计。
- 初始只有 spawn 请求，无子进程或阶段成功回执。仅明确的 `SpawnFailedNoChild` 允许无子进程终态；spawn 结果未知保持隔离。`Spawned` 后分别接收阶段、进程 exit 与聚合 stdio 已关闭事件；终态须同时观察 exit 和 stdio 关闭，顺序独立。单个 stdio error、诊断 EOF、超时、报告失败或 exit 均保留未收口状态；stdio error 后真实关闭仍可另行记录。新一轮须等待终态。
- 阶段只保存实际输入的最新枚举，允许遗漏中间回执并拒绝逆序/重复，**不由较后阶段补造缺失阶段**。launch callback、窗口、首帧、ready 维持分离；其事件在此只是测试输入，无任何平台或真实执行证明。诊断 EOF/error 后拒绝该流的阶段输入；exit 后在 EOF 前仍允许消费已缓冲阶段。
- 超时、诊断错误、stdio 错误、进程 exit、报告通道结果各自记录；无原始错误字符串及连接原因分类。报告 delivered 仅模拟报告通道交付，不证明用户看到。stdio 关闭是假设调用者已经核对所有关联流关闭的单一聚合凭证；每条真实流、进程句柄及来源校验需后续独立设计。
- 本模型通过约定可信测试输入区分 spawn 明确无 child 与未知结果；实际 API 的错误和句柄所有权尚待验证。已捕获的资源或独立报告器生命周期未纳入终态计算，真实产品须按实际依赖图处理。没有自动重启、真实诊断通道、用户提示或错误显示实现。

## 定向验证

使用既有隔离根 `/tmp/pion-gpui-p0.c2w4nWKX`，复制 fixture 的 `Cargo.toml`、`Cargo.lock` 和两份源码至 `/tmp/pion-gpui-p0.c2w4nWKX/startup-state.UXpEsGjc/project`，复用该隔离根的 Cargo/Rustup/target。执行：

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
p="$root/startup-state.UXpEsGjc"
cd "$p/project"
timeout --signal=TERM --kill-after=10s 600s env -i \
  HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo" \
  RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target" \
  PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2 \
  cargo test --locked --offline --target x86_64-unknown-linux-gnu \
  --bin pion-gpui-p0-probe startup_state::tests
```

命令退出 0，6 项定向测试通过，原有 1 项被过滤。覆盖阶段输入与乱序、不同错误独立、exit/stdio 双顺序、旧来源与旧轮次、明确 spawn 失败与未知、token 溢出。测试执行文件由 Cargo 启动；被测试模型本身无进程操作。完整输出在 `test.log`（SHA-256 `52ed2f669fc471c8ddddd7457e19b4f841b479b95b2ba0e66019addbe48435a5`），复制前后摘要记录在同目录 `hashes-before.log`、`hashes-after.log`，临时目录可能被系统清理。副本锁文件 SHA-256 为 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`；仓库原文件未由测试改写。

测试只覆盖纯状态模型及其 test-profile 编译链接；真实进程 exit/stdio、平台 attach、显示错误、GUI、不同平台和产品启动器均未验证。未访问用户数据、认证、模型或网络，未运行 GUI；G0 保持未完成。
