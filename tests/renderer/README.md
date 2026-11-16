# Renderer 测试

按测试主题和源码功能域组织：`chat/` 覆盖会话正文、Markdown 与阅读，`sessions/` 覆盖会话列表与组织，`project/` 覆盖项目及审查，`settings/` 覆盖设置与外观，`layout/` 覆盖窗口布局，`terminal/` 覆盖终端，`computer-use/` 覆盖受控系统观察界面，`shared/` 覆盖通用组件与辅助逻辑。

跨域素材放在 `tests/fixtures/`，通用测试支持代码沿现有所属目录复用；路径依据使用文件的位置求值。测试发现由 `tests/test-files.ts` 中的 `tests/renderer/**/*.test.{ts,tsx}` 递归匹配，Vitest 和覆盖率共用该规则。部分源码快照断言按项目工作目录读取文件，移动测试时保留这些路径与匹配内容。
