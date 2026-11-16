# GPUI P0：自有图标资源探针与嵌入路径门

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

## 结果与暂停点

固定 `gpui-pre 0.3.10` 的公开 `AssetSource` 提供 `load` 和 `list`，`Application::with_assets` 接受自定义 source；`gpui-component 0.8.1` 的 `IconNamed` 将名称转换为路径，`Icon` 的路径分支传给 GPUI SVG。纯内存探针覆盖 12 个待审名称及原路径，全部返回本项目自行编写的同一圆形与矩形 SVG 占位符；其他路径返回 `Ok(None)`，无默认 bundle 回退。占位符仅验证映射，无操作语义或产品美术用途。

**发现构建输入嵌入路径限制，依请求暂停。** 固定 `gpui-kit-assets 0.8.1/build.rs` 为全部图标生成指向上游素材的 `include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/..."))` 常量，`src/icon.rs` 无条件包含生成代码；默认资源通过 `native_assets.rs` 包含的 RustEmbed 列表也覆盖 12 图。已查看隔离 target 中的生成文件，12 项均指向对应上游 SVG。自定义运行时 source 保留这些构建期上游路径；若构建输入或源码分发须剔除待审素材，需要另行确定受控源码替换等方案。本次未修改上游或执行发行构件检查。生成声明、编译输入及实际链接的最终二进制分别核验；此处既未证明原素材进入最终二进制，也未证明其已剔除。

源码还允许 `Icon::data` 和 GPUI SVG 的原始字节分支绕过路径 source；所读 component 的 `include_bytes!` 图标例子位于测试模块，尚未据此穷举产品实际传递资源。实际接入须逐调用路径审查，覆盖其他组件需要的资源；此探针只提供 12 条路径，其他图标及字体均为空。`with_assets` 函数指针参与编译，未构造 Application、注册 source、渲染 SVG 或验证窗口控制及其他平台。缺图处理、用户可见效果、图标语义、平台功能、最终二进制/源包/安装包资源剔除与发行许可均保留独立门；G0 继续开放。

## 隔离验证

新增 `tests/fixtures/gpui-p0-probe/src/asset_probe.rs`，在 `src/main.rs` 增加 `cfg(test)` 接线。复用 `/tmp/pion-gpui-p0.c2w4nWKX` 内既有 Cargo、Rustup 和 target，复制 manifest、lock 与三个源码文件至 `asset-probe.mmfZVguh/project`。第一次运行因 Rust `impl Trait` 方法调用误加显式泛型而编译失败，修正函数指针赋值并重跑，未修改上游或依赖清单：

```sh
root=/tmp/pion-gpui-p0.c2w4nWKX
p="$root/asset-probe.mmfZVguh"
cd "$p/project"
timeout --signal=TERM --kill-after=10s 600s env -i \
  HOME="$root/home" TMPDIR="$root/tmp" CARGO_HOME="$root/cargo" \
  RUSTUP_HOME="$root/rustup" CARGO_TARGET_DIR="$root/target" \
  PATH="$root/cargo/bin:/usr/bin:/bin" CARGO_NET_RETRY=0 CARGO_BUILD_JOBS=2 \
  cargo test --locked --offline --target x86_64-unknown-linux-gnu \
  --bin pion-gpui-p0-probe asset_probe::tests
```

第二次退出 0，2 项通过、7 项过滤。首轮错误日志 `test.log` SHA-256 `2df59d6a72ec0893a4114ff0a035004fbe191deeba7e482736d5893e9bc460dc`；成功日志 `test-retry.log` SHA-256 `6f1b63cf60870c0d5bc41c0ea934a72f738418d5ead5c298bed135213e0d2779`。执行前后副本摘要记录在同目录 `hashes-retry-before.log` 和 `hashes-retry-after.log`；仓库锁 SHA-256 `88af565e549fd694d28b45b6f71dc7e2ce6edb3e4f5f0bac92c43f836740e4bd`。临时目录可能被清理。

测试仅涉及该 Linux 目标 test profile 的编译、链接和内存调用；未启动 GUI、平台或真实 PTY，未操作认证、模型、用户数据、网络或发行构件。运行时真实路径加载及 SVG 解析均待后续单独验证。
