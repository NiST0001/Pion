# Oneiron 文件核心

`oneiron-files` 是独立 Rust 库，单独维护 Cargo 清单和锁文件。Linux、Windows 与 macOS 共用目录、查询、传输和撤销模型。Windows GNU 与 macOS 的 x86_64 目标已通过离线 `cargo check`（含测试代码），链接和实机验证待各平台执行。当前宿主是 [GPUI 文件选择器](../gpui/src/system/file_picker.rs)。独立桌面程序可直接复用这套模型，另接窗口、文件操作入口和偏好存储。

## 接入

- [directory](src/directory.rs) 在工作线程扫描目录。宿主把最新请求的 `Listing` 交给 `Directory::accept`；搜索、筛选、排序和分组复用条目快照。管理操作取 `marks()`，确认选择取符合调用模式的 `paths()`。[completion](src/completion.rs) 只处理路径候选，Windows 保留地址中的 `\` 或 `/`，区分 `D:目录` 和 `D:\目录`。点号隐藏项之外，Windows 读取隐藏属性，macOS 读取 `UF_HIDDEN`。
- 快照按实际扫描的目录登记监听，宿主取到变更后重新扫描。[Linux](src/watch.rs) 用 inotify，[Windows](src/watch/windows.rs) 用目录变更通知，[macOS](src/watch/macos.rs) 用 kqueue。macOS 目录监听覆盖目录项增删、改名等变化，已有文件的原地写入可手动刷新。目录、搜索结果和分栏各用自己的滚动位置。
- [session](src/session.rs) 维护窗口内最近位置、当前任务、撤销及重做。每次只运行一个批次；`begin` 交出 `Job`，宿主在后台调用 `run`，用 `Control` 查看进度、暂停、取消或答复冲突。收到 `Report` 后调 `complete`，按成功项登记历史。退出时先取消，再等实际任务结束。
- [transfer](src/transfer.rs) 按项处理创建、改名、移动、复制、压缩、解压、回收、还原和永久删除。复制在目标目录暂存，完成后以 Linux `renameat2`、macOS `renamex_np` 或 [Windows `MoveFileExW`](src/windows.rs) 无覆盖发布。跨文件系统移动按复制后删除处理。撤销按 Unix 设备与 inode，或 Windows 卷序列号与文件索引核对原项目。Windows 复制符号链接沿系统授予的创建权限。
- 回收站在 `files/` 保留原件，`info/*.trashinfo` 保存原路径及删除时间。Linux 使用 `$XDG_DATA_HOME/Trash` 或 `$HOME/.local/share/Trash`。Windows 使用 `%LOCALAPPDATA%\oneiron\Trash`，macOS 使用 `~/Library/Application Support/oneiron/Trash`；后两者由 Oneiron 单独管理，与资源管理器、Finder 的系统回收站分开。测试用 `Session::new` 指定临时回收站。
- [places](src/places.rs) 管理收藏和排序，序列化交宿主保存。[desktop](src/desktop.rs) 提供桌面目录、设备和系统打开命令。[preview](src/preview.rs) 输出文字、PNG 或 SVG。窗口持有控件、键鼠、剪贴板、缩略图缓存、渲染以及原选择请求的回执。

## 可选本机工具

| 入口 | 依赖与范围 |
| --- | --- |
| ZIP 压缩、归档清单和解压 | Linux 使用 `bsdtar`，macOS 与 Windows 使用系统 `tar`（libarchive），解压到独立目录。Windows 暂停时已启动的 `tar` 可继续写入暂存区，待恢复后才发布 |
| 文档 | `pdftoppm` 提供 PDF 单页；同一归档工具提取 DOCX、PPTX、XLSX 共享字符串及 OpenDocument 内容；文档只展示文字 |
| 音视频 | `ffmpeg` 取帧或生成五秒波形，`ffprobe` 补媒体信息。完整播放沿系统打开 |
| 3D | OBJ、STL 正交线框；glTF、GLB 展示场景、节点和材质等结构 |
| 设备与网络 | Linux 用 `lsblk`、`udisksctl` 和 `gio`，网络位置需要 GVfs 暴露本机路径。Windows 列出逻辑驱动器，支持 SMB 地址和 UNC 路径，装卸交资源管理器。macOS 列 `/Volumes` 下的卷，`diskutil` 卸载，网络地址交系统 `open` |
| 外部打开 | Linux `xdg-open`、Windows `ShellExecuteW`、macOS `open` 或用户指定应用，文件路径单独传递 |

桌面工具沿宿主系统提供。核心与 GPUI 的定向回归使用临时目录和无窗口宿主；实际桌面文件交换、设备、远端及外部应用另行验收。
