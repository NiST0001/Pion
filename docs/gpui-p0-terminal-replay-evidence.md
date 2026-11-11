# GPUI P0 终端 fixture 直接回放

本记录接续[联合探针](gpui-p0-terminal-probe-evidence.md)；该文内“内嵌、人工同步”的测试描述适用于当时的版本。本次仅变更该探针的 manifest、锁和测试源码，保留原 JSON。

测试构建通过 `include_str!` 引用相邻的 `tests/fixtures/gpui-p0-terminal.json`，解析各 case 的初始尺寸、字节块和所有 checkpoint；每例独立 Term，块间保留 Processor。根据实际 id 和 checkpoint 索引报告进度；`--nocapture` 可显示成功用例，失败时测试框架也会显示已捕获输出。各 checkpoint 只断言已声明的屏幕、光标、模式及单元格字符/颜色，拒绝未知 checkpoint/单元格字段、越界索引、未知颜色等；额外保留原三段 CSI 测试。当前颜色支持 fixture 使用的 default 和 ANSI index 1，新增颜色需扩展适配器。测试构建以外的探针入口不包含该 fixture 及解析器。

## 锁与依赖

新增测试依赖 `serde_json = "=1.0.154"`，复用联合探针旧锁中已有条目（registry checksum `e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6`）。锁文件唯一文本变化为根包依赖数组增加 `serde_json`，其余已有条目、版本和校验和未变；旧锁 SHA-256 `36235e752a9e47bcaae942e0f28a2ccab6344bcc4835f5c896cfb21b60b0a0ac`，新锁 `2c463016ff215f8542c41756aee210c9ad1d70cdbb09af79578d66bc9c2adcbb`。Linux 目标使用 `cargo tree --locked --offline --target x86_64-unknown-linux-gnu -e features -i serde_json` 比较新旧探针：除根包路径不同外，新增根包到 serde_json 默认 feature 的 dev-dependency 边；输出的既有 serde_json feature 分支未变。此对比范围为该目标的 serde_json 反向 feature 树，其他目标的实际编译与运行仍待验。

## 本次执行与结果

沿用隔离根 `/tmp/pion-gpui-p0.c2w4nWKX/terminal-probe`（以下 `$p`）及其中已有工具链和缓存；将实际 fixture 和探针复制至 `$p/replay/fixtures/`，使 fixture 保持探针目录的相邻路径，避免仓库祖先 Cargo 配置。`home`、`tmp`、`cargo`、`rustup` 和 `target` 均沿用该隔离根；以下命令在 `env -i` 下运行，未使用默认用户配置或数据：

```sh
cd "$p/replay/fixtures/probe"
env -i HOME="$p/home" TMPDIR="$p/tmp" CARGO_HOME="$p/cargo" \
  RUSTUP_HOME="$p/rustup" CARGO_TARGET_DIR="$p/target" \
  PATH="$p/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2 \
  cargo test --locked --offline --target x86_64-unknown-linux-gnu \
  --bin pion-gpui-p0-terminal-probe -- --nocapture
```

本次首次测试命令成功（`$p/replay/test-first.log`）；随后增加对空 checkpoint 和空 cellAssertions 的拒绝，再次运行同一命令成功（`$p/replay/test-final.log`，退出码 0）。最终结果 2 个 Rust 测试通过：直接回放五个 JSON case、十个 checkpoint，以及独立 split-CSI 测试。最终源码 SHA-256 `6601d2fe507e90f950aaaf42d0ccd7fe31f51cc7759998321338a34b6455459f`，复制的 fixture SHA-256 `b5364afbae22fbf61fee4d42bdbecdf56443e4125377f1e7885229d4d7c12fe2`；最终源码与锁分别比较过仓库文件一致。feature 树和差异保存在 `$p/replay/tree-{old,new,diff}.log`。

历史探针首次在线生成锁曾因 TLS EOF 失败，后续离线解析又因缺 `cursor-icon` 失败；另一次在线解析才成功，完整经过见前述联合探针记录。本次离线锁定命令均成功，未切换在线或降级版本。两次测试均为合成内存操作；GPUI 平台函数仅作编译期引用，未调用平台、启动 GUI、真实 PTY 或交互 shell，亦未认证或请求模型。Cargo 和编译器使用常规构建子进程。测试结果限定于上述 Linux 内存样本，真实终端、图形渲染、其他平台和产品集成仍需单独验证；未独立审计所有编译子进程树的底层收口。
