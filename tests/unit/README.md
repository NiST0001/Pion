# 单元测试

按稳定功能域组织：

- `agent/`：Agent 桥接、运行时、能力执行、工具、子代理和本地队列。
- `host/core/`：宿主组合、私有管道、profile 与连接 owner。
- `host/native/`：原生业务、对话、媒体、系统及迁移适配。
- `git/`、`media/`、`sessions/`、`settings/`、`system/`、`usage/`、`verification/`：对应领域。
- `tooling/`：开发、安装、SDK patch、发布及测试发现工具约束。
- `shared/`：共享协议与纯显示/布局计算；`support/` 放跨领域测试工具，如 [deferred](support/deferred.ts)。
- [创作](creation/)：`project/` 工程与资产、`collaboration/` 授权和人机交接、`generation/` 生成请求及版本、`timeline/` 剪辑和合成、`post/` 画面和声音后期、`media/` 解码和代理、`delivery/` 导出与交付。

[创作媒体夹具](creation/fixtures.ts)共用本地 FFmpeg、ffprobe、临时工程和清理逻辑。生成服务用离线回执，录音用合成音源。[三分钟四轨剪辑](creation/timeline/long-edit.test.ts)单独设置 `PION_CREATION_LONG_EDIT=1` 运行。

跨域 fixture 位于 `tests/fixtures/`。`tests/test-files.ts` 通过 `tests/unit/**/*.test.ts` 递归发现测试，普通 Vitest 与覆盖率共用此规则。相对导入及 `import.meta.url` 路径以测试文件位置求值；仓库相对的源码文本检查以项目根为工作目录。
