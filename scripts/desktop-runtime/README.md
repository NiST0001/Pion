# 离线准备智能体运行包

在源码仓库用 Node 22.19+，向 [desktop-package](../desktop-package/package.mjs) 的目标根目录加入已备好的程序。目标系统与架构沿 `TARGET_ROOT/metadata/node-probe.json`，输入路径按当前主机填写。

```sh
node scripts/desktop-runtime/prepare.mjs --runtime TARGET_ROOT --postgres PG_DIR --hindsight DEV4_DIR
```

- `PG_DIR`：可搬移的 PostgreSQL 前缀，含 `bin`、`lib`、`share`。核对 `initdb`、`pg_ctl`、`postgres`（Windows 加 `.exe`）、`postgres.bki` 及 `vector`（pgvector）的模块、`.control` 和初装 SQL。启用 Hindsight 时还需 `pg_trgm`、`btree_gin`。Windows 模块用 `.dll`，macOS 按预备包的 `.so` 或 `.dylib`，保留 `postgresql` 或 `postgresql@版本` 子目录。
- `--hindsight DEV4_DIR` 可省略。普通记忆需准备完整 dev4：目标架构 CPython 3.11（Windows `python/python.exe`，macOS `python/bin/python3`）、匹配的 `python-packages/`（含原 `hindsight_api/alembic/` 及目标系统的 asyncpg、NumPy 等原生模块）和 `service/`。保留 Alembic 目录的原文件与换行。dev4 新建索引要求 PostgreSQL 的扩展默认版本分别为 `vector 0.8.7`、`pg_trgm 1.6` 和 `btree_gin 1.3`。

结果写到新目录 `TARGET_ROOT/runtime-assets/stage2/`，保留原 `service/`、随包的 `licenses/` 和 `manifest.json`。将同一 `TARGET_ROOT` 交给装配脚本的 `--runtime`，或用其绝对路径设置 `PION_BOT_RUNTIME_ROOT`。仅收集本地文件，核对入口、扩展与 Python 原生模块的 PE／单架构 Mach-O 头。动态依赖、扩展升级链、服务通信和许可另验；本步骤免联网、安装和数据库启动。

`dev4.mjs` 只在新目标内生成 `hindsight-facts-v1-dev4/desktop/`，Windows 和 macOS 从该目录进入；Linux 沿用 `service/`。桌面适配省去 Linux 专用的 `resource.RLIMIT_AS` 设定。Windows 通过 Node 继承的同步管道调用，FD 3 发请求、FD 4 收回复，均使用二进制模式。asyncio 在安装原网络审计钩子前创建内部唤醒通道。迁移文件按原始字节和区分大小写的 `/` 相对路径计算同一份清单摘要。原清单只描述输入包，桌面适配文件随应用另验。
