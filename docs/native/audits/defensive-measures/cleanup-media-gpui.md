# D03／D04：GPUI 媒体入口余链

## 已改

本轮只改授权 GPUI 媒体入口、Composer 文件路径项数条件及对应纯单测；保留工作树已有改动，未修改 AGENTS 或任务。

- `backend_media.rs`：选取／粘贴批次、release 列表、准备中累计项数退出 32 项硬拒；空批次、ID 格式、实际 draft 成员、媒体类型、真实 pending 与迟到采用规则保持。
- `backend_references.rs`：引用候选准备退出当前稿 32 项前置拒绝；触发范围、原正文替换、目标／草稿／IME 接线保持。对应单测接纳 40 项稿及大于旧引用单份额度的 metadata。
- `composer_view.rs`：仅把文件路径 `MAX_ITEMS` 数量条件改为空列表条件，其余已有修改保持。
- `clipboard_attachment.rs`：已有内存 payload 接纳实际文件数组、实际非空 PNG／JPEG 字节，退出 32 项／8 MiB；未读取系统剪贴板。
- `clipboard_transfer.rs`：stage 退出独立 8 MiB 拒绝。保留调用方正在引用的 `MAX_BYTES` 名字，数值改为 `isize::MAX`，表达 `Vec<u8>` 的真实可分配范围；相关 caller／wire 接线随同采用实际内存范围，源文件未改。真实暂存、nonce、身份、权限、FD 关闭及 owner 收尾保持。
- `system/clipboard_image.rs`：退出输入／派生 PNG 8 MiB、2000 边长／固定像素额度和 64 MiB codec 分配软件限额，使用实际 Vec 和 codec。保单帧、正数尺寸、checked RGBA 长度、Vec 可分配范围、完整 PNG chunk／CRC／IEND 校验；本机新文件保存路径及实际收尾保持。
- `history_user_images.rs`：退出页面累计 96 KiB、4 MiB raster、32 decode 和每条 4 slot 软件拒绝；按实际 descriptor 解码，坏图仍保原 slot，后续图片继续正常解码。保 metadata 结构、单调唯一 partIndex、可精确整数及 items＋omitted 的 checked 索引关系。512 未新增接收硬拒。
- 对应纯回归同时更新 `system/receipts_tests.rs` 和 `history_projection.rs` 中旧输出预算／跨用户工具共享 decode 额度的断言。

G1 帧读取／编码、BE-u32 真实 ABI、模型／工具权限和原始媒体 owner 均保持；未增加依赖或业务请求。共享 Node／草稿持久化等范围外余链仍归 `cleanup-media-protocol.md`，本记录只覆盖此处 GPUI 路径。

## 验证

使用 Cargo `1.98.1` 和已有 `CARGO_HOME=$HOME/.cache/pion/gpui-migration/rust/cargo-home`，在 `/tmp/pion-media-gpui.St2kdD` 建立隔离纯测试 harness，直接按绝对路径引用上述生产模块；clipboard payload 使用类型替身，未构造真实平台。执行 `cargo +1.98.1 test --offline --manifest-path /tmp/pion-media-gpui.St2kdD/Cargo.toml --lib <filter> -- --nocapture`：

- `history_user_images::tests`：2 项通过，覆盖大于旧 wire／raster 额度的失败解码之后继续解码、40 次正常解码、40 slots 和索引／omitted 数学关系。
- `clipboard_attachment::tests`：1 项通过，覆盖 40 文件、8 MiB＋1 内存字节及空值／格式。
- `selected_png_tests`：2 项通过，覆盖 2001 px、RGBA 正数／帧数／乘法溢出／实际长度、CRC／尾部及 9 MB 合成随机像素派生出超过 8 MiB 的完整 PNG 后再解码。

隔离 harness 共执行 5 项纯测试；其包含的真实文件暂存测试未执行。`backend_media`／`backend_references` 新增和更新的纯回归、主工程 `receipts_tests`／`history_projection` 回归未执行，避免启动完整 GPUI 编译。

已执行 scoped `git diff --check`。未执行完整构建、GUI、真实图片文件、系统剪贴板、OS picker、SDK、网络、认证、profile 或模型请求。
