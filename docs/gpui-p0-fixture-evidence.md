# GPUI P0 合成样本定向校验证据

> 本文记载当时状态；现阶段 P0 按用户同意收尾，许可、素材与实际发行构件仍保留发行硬门。实时状态见 [P0 决策记录](gpui-p0-decision-record.md)。

## 范围和方法

本次仅读取仓库内四份 `tests/fixtures/gpui-p0-*.json`、相关源码和计划/功能约束；在 `mktemp` 目录编写并执行 Python 3 标准库脚本，退出时清理临时目录。脚本未导入或执行项目代码，未读取用户 profile、会话、图片或凭据。无安装、构建、GUI、网络、认证、模型请求、真实 PTY 或剪贴板操作。四份 fixture 原样保留。

检查时的完整文件 SHA-256（含 JSON 排版与换行）：

| 样本 | 字节 | SHA-256 |
| --- | ---: | --- |
| `tests/fixtures/gpui-p0-stream.json` | 11343 | `175f90da6ad0723d8779d1b789654cc9d6d4176c91b41f23548ea100251888d9` |
| `tests/fixtures/gpui-p0-content.json` | 10438 | `fed5394f5fd4d03b9ee0a4620a8adc6021fb2e9d2036055331d3d9ecfcbb80d7` |
| `tests/fixtures/gpui-p0-dock-layout.json` | 9628 | `5b8516484b6bfeb3a6642bc3ae1e29742b9aaa57bfcc217b0d1a15d3ed288646` |
| `tests/fixtures/gpui-p0-terminal.json` | 3871 | `b5364afbae22fbf61fee4d42bdbecdf56443e4125377f1e7885229d4d7c12fe2` |

## 已执行检查

- **JSON**：严格 UTF-8、无 BOM、禁止重复对象键及 NaN/Infinity；四份均成功解析。stream 检查 case ID 唯一、step 类别和基础字段形状；事件类型、payload 与预期投影尚未经实际类型系统和 reducer 校验。
- **Unicode**：按实际编码逐段核对 UTF-8 半开字节区间、UTF-16 半开码元区间、总长度、显式 code point，以及示例复制范围；按 fixture 已列段落核对 grapheme 序号和复制拼接。Python 标准库本次未执行 Unicode 扩展 grapheme 分段算法，故实际 cluster 边界仍待独立验证。
- **PNG**：严格 base64 解码，逐图核对完整字节长度与 SHA-256、签名、chunk 顺序和长度、每个 chunk 的计算 CRC 和声明 CRC、IHDR、zlib 流收口、解压扫描行和声明 hex；两图均为声明的 8-bit RGB、filter 0、像素 `(64,64,64)`。这只检查静态数据，实际图像加载与渲染待验。
- **内容配方**：核对 512 行的首尾文本、长行的 UTF-8/UTF-16 长度、Markdown 源码复制期望、动作序号、附件顺序及两个资源的目标宽高比。Markdown 结构、显示和实际阅读锚点未重放。
- **布局样本**：参照 `src/renderer/src/utils/dockLayout.ts` 的 v1 尺寸公式、四槽映射、0.6 chat/提交图插入规则，以及 `docs/gpui-migration-plan.md` 第 7.2 节的 v3 计划，在临时脚本中独立计算五个正例的预期树；核对 v2 原树叶唯一和基础 split 合法性、剪除 browser 后折叠、保留其他比例和顺序、缺提交图时插入。五个负例分别核对重复槽、重复叶及缺必需叶、字符串比例、未知版本、损坏 JSON 这些刺激自身确实存在。每例均声明保源；实际保源、保存时序、幂等及错误结果待未来 v3 实现验证。现有 `normalizeDockLayout` 属 v2，仍补 browser，其行为与计划 v3 分开记录。
- **终端样本**：五例逐块比对预先写定的字节序列，覆盖 CR/LF、SGR 31/0、CUP/EL、跨块 UTF-8 和 DEC 1049 进入/退出；检查 checkpoint 的块索引、屏幕尺寸、光标及单元格坐标范围。标准库增量 UTF-8 解码器验证 `X c3` + `a9` 的分块结果。终端屏幕、样式和光标的语义预期尚未由 VT 引擎执行；当前 `TerminalPanel.tsx` 使用 xterm，样本字节适配器仍待实现。

## 失败与限制

首次临时脚本调用时，shell 重定向误将已执行脚本的标准输出写到 `check.py`，随后将输出文本当作 Python 源码执行，产生 `SyntaxError: invalid decimal literal`，该次整体命令失败；没有据此宣称检查通过。修正为在临时目录先写脚本、再执行后，以上列出的定向检查完成并返回退出码 0。临时脚本随目录清理，本文保留范围和文件哈希，尚无仓库内可复用的检查器。

未发现上述检查范围内的确定性 fixture 错误；这项结果只覆盖脚本明确核对的字段。stream reducer/timeline、Markdown 解析与渲染、Unicode grapheme 分段、图片加载、变高阅读、Dock v3 迁移和 VT 屏幕 replay 均待实际适配器与实现验证。真实 Wayland、IME、终端、性能以及其他 P0 依赖/许可/平台退出门仍各自待验；本记录仅提供合成数据静态证据。
