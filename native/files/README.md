# Oneiron 文件核心

`oneiron-files` 是面向 Linux 的独立 Rust 库，单独维护 Cargo 清单和锁文件。当前宿主是 [GPUI 文件选择器](../gpui/src/system/file_picker.rs)。独立桌面程序可直接复用这套模型，另接窗口、文件操作入口和偏好存储。

## 接入

- [directory](src/directory.rs) 在工作线程扫描目录。宿主把最新请求的 `Listing` 交给 `Directory::accept`；搜索、筛选、排序和分组复用条目快照。管理操作取 `marks()`，确认选择取符合调用模式的 `paths()`。[completion](src/completion.rs) 只处理路径候选。
- [watch](src/watch.rs) 以 inotify 监听快照覆盖的目录。宿主取到变更后重新扫描。目录、搜索结果和分栏各用自己的滚动位置。
- [session](src/session.rs) 维护窗口内最近位置、当前任务、撤销及重做。每次只运行一个批次；`begin` 交出 `Job`，宿主在后台调用 `run`，用 `Control` 查看进度、暂停、取消或答复冲突。收到 `Report` 后调 `complete`，按成功项登记历史。退出时先取消，再等实际任务结束。
- [transfer](src/transfer.rs) 按项处理创建、改名、移动、复制、压缩、解压、回收、还原和永久删除。复制在目标目录暂存，完成后改名发布。跨文件系统移动按复制后删除处理。用户回收站为 `$XDG_DATA_HOME/Trash` 或 `$HOME/.local/share/Trash`，原路径及删除时间写入 `.trashinfo`。测试用 `Session::new` 指定临时回收站。
- [places](src/places.rs) 管理收藏和排序，序列化交宿主保存。[desktop](src/desktop.rs) 提供桌面目录、设备和系统打开命令。[preview](src/preview.rs) 输出文字、PNG 或 SVG。窗口持有控件、键鼠、剪贴板、缩略图缓存、渲染以及原选择请求的回执。

## 可选本机工具

| 入口 | 依赖与范围 |
| --- | --- |
| ZIP 压缩、归档清单和解压 | `bsdtar`，解压到独立目录 |
| 文档 | `pdftoppm` 提供 PDF 单页；`bsdtar` 提取 DOCX、PPTX、XLSX 共享字符串及 OpenDocument 内容；文档只展示文字 |
| 音视频 | `ffmpeg` 取帧或生成五秒波形，`ffprobe` 补媒体信息。完整播放沿系统打开 |
| 3D | OBJ、STL 正交线框；glTF、GLB 展示场景、节点和材质等结构 |
| 设备与网络 | `lsblk` 列卷，`udisksctl` 挂载或卸载；`gio` 连接网络位置，需要 GVfs 暴露本机路径 |
| 外部打开 | `xdg-open` 或用户指定应用，路径作为单独参数传递 |

桌面工具沿宿主系统提供。核心与 GPUI 的定向回归使用临时目录和无窗口宿主；实际桌面文件交换、设备、远端及外部应用另行验收。
