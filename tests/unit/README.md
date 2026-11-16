# 单元测试

按稳定功能域组织：

- `agent/`：Agent 桥接、运行时、能力执行、工具、子代理和本地队列。
- `host/core/`：宿主组合、私有管道、profile 与连接 owner。
- `host/native/`：原生业务、对话、媒体、系统及迁移适配。
- `computer-use/`、`git/`、`media/`、`sessions/`、`settings/`、`system/`、`usage/`、`workflow/`：对应领域。
- `tooling/`：开发、安装、SDK patch、发布及测试发现工具约束。
- `shared/`：共享协议与纯显示/布局计算；`support/` 保留测试 helper。

跨域 fixture 位于 `tests/fixtures/`。`tests/test-files.ts` 通过 `tests/unit/**/*.test.ts` 递归发现测试，普通 Vitest 与覆盖率共用此规则。相对导入及 `import.meta.url` 路径以测试文件位置求值；仓库相对的源码文本检查以项目根为工作目录。
