# aPaste 系统架构设计

本文档阐述 **aPaste** 的分层架构、数据存储与全文检索设计、内容寻址媒体库、Paste Stack 状态机、跨平台剪贴板与 Direct Paste 机制，以及隐私与安全模型。

---

## 1. 分层架构（Layered Architecture）

aPaste 采用纯 Rust 三层 Cargo Workspace 单向分层架构（`apaste-app` -> `apaste-platform` + `apaste-core`）：

- **UI 与窗口壳体层（`crates/apaste-app`）**：
  - `windows.rs`：窗口协调器，管理底部抽屉窗口与设置窗口生命周期、系统托盘（`TrayAction`）、全局快捷键轮询、多显示器底部工作区停靠定位与焦点交接。
  - `theme.rs` & `ui/`：将语义化 Light/Dark 色板注入 `gpui_kit::component::Theme`，封装按钮、徽章、切换开关等通用原语。
  - `views/`：`DrawerView`（含虚拟化横向卡片流、固定看板标签、定位浮层右键菜单、QuickPreview、PasteStackBar 与对话框）及 5 页 `SettingsView`（General / Privacy / Pinboards / Cloud Sync / Updates）。
  - `store.rs`：通过 GPUI `Entity<AppStore>` 暴露只读访问器与异步 Action，所有 SQLite / 媒体 / S3 / 平台 I/O 均在后台执行器完成，严禁阻塞 UI 线程。
- **跨平台原生集成层（`crates/apaste-platform`）**：
  - 所有 OS API 调用严格隔离在 `windows.rs` / `macos.rs` / `linux.rs` 并以 `#[cfg(target_os = "...")]` 条件编译，不依赖 SQLite 或 `gpui-kit`。
  - 提供剪贴板监听与多格式读写（`codecs.rs` 含 `CF_DIB` ↔ PNG 与 `CF_HTML` 编解码）、隐私格式检查、全局热键与低级钩子（`hotkey.rs` / `keycodes.rs`）、前台焦点跟踪还原与 Direct Paste、多屏 DPI 枚举、系统托盘（`tray.rs`）、单实例锁（`single_instance.rs`）与开机自启（`autostart.rs`：自启项带 `--minimized` 注册，登录启动只驻留托盘、不呼出抽屉；Windows 下由 `windows/run_key.rs` 迁移旧版自启项）。
- **核心领域引擎层（`crates/apaste-core`）**：
  - 零 GUI、零 OS 窗口/钩子依赖；封装 `db`（SQLite WAL + FTS5 trigram）、`media`（内容寻址媒体存储与缩略图）、`classifier`（内容分类与元数据提取）、`privacy`（黑名单匹配）、`stack`（FIFO Paste Stack）、`sync`（S3 `APST` v1 加密云同步）与 `updater`（Ed25519 签名更新校验）。

```mermaid
flowchart TB
  subgraph App["UI 与窗口层 (crates/apaste-app · gpui-kit + gpui-fast)"]
    Win["windows.rs (WindowCoordinator / Tray / Multi-Display)"]
    Views["views/ (DrawerView / SettingsView / Context Menus / QuickPreview)"]
    DS["theme.rs + ui/ (语义化主题 Token 与通用原语)"]
    Store["store.rs (Entity AppStore -> 只读访问器 + 异步 Actions)"]
  end

  subgraph Platform["跨平台原生集成层 (crates/apaste-platform)"]
    OSMod["windows.rs / macos.rs / linux.rs (剪贴板 / 隐私过滤 / 焦点还原 / Direct Paste / 低级钩子)"]
    Codec["codecs.rs + hotkey.rs + keycodes.rs + tray.rs + autostart.rs"]
  end

  subgraph Core["核心领域引擎层 (crates/apaste-core)"]
    Classifier["classifier (内容分类与元数据提取)"]
    Stack["stack (FIFO Paste Stack 队列)"]
    DB["db (SQLite WAL + FTS5 trigram)"]
    Media["media (内容寻址媒体存储与缩略图)"]
    Sync["sync + updater (S3 APST v1 加密同步 / Ed25519 更新)"]
  end

  subgraph OS["操作系统与持久化边界"]
    SQLite["apaste.sqlite3 (v1-v3 Schema)"]
    Blob["内容寻址媒体目录 (media/)"]
    SysClip["OS Clipboard / Foreground HWND / SendInput"]
  end

  Win --> Store
  Views --> DS
  Views --> Store
  Store --> Platform
  Store --> Core
  OSMod --> Codec
  OSMod --> SysClip
  Core --> SQLite
  Media --> Blob
```

---

## 2. SQLite + FTS5 数据模型设计

数据库开启 `WAL` 日志模式与外键约束（`PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;`），所有写入与检索均由 `crates/apaste-core/src/db.rs` 在后台线程中执行，保持与 `dev.apaste.app/apaste.sqlite3` v1–v3 Schema 的 100% 兼容。

### 核心表结构

- **`clip_items`**：主记录表（`id`、`item_type`、`title`、`custom_title`、`plain_text`、`html_content`、`blob_path`、`thumb_path`、`byte_size`、`content_hash`、`source_app_name`、`source_app_id`、`source_app_color`、`metadata_json`、`is_pinned`、`use_count`、`captured_at`、`last_used_at`、`updated_at`、`deleted_at`、`sync_version`）。
- **`clip_items_fts`**：基于 `trigram` 分词器的外部内容 FTS5 虚表，索引 `title`、`custom_title`、`plain_text`、`source_app_name`、`metadata_json`；更新触发器 `clip_items_au` 仅监听内容列变更，查询时将 FTS5 匹配限定在 `{title plain_text source_app_name}` 以避免命中 JSON 键名。
- **`pinboards`** 与 **`pinboard_items`**：自定义看板及多对多关联表（同步远端看板更新使用 `ON CONFLICT(id) DO UPDATE` 避免级联误删条目）。
- **`ignored_apps`**、**`app_settings`**、**`s3_config`** 与 **`sync_state`**：隐私忽略列表、应用设置、S3 同步配置与本地同步状态。

### 检索与去重策略

- **触发器同步**：通过 `AFTER INSERT`、`AFTER DELETE` 与内容列级 `AFTER UPDATE` 触发器保持 `clip_items_fts` 与 `clip_items` 原子同步，对超短词（< 3 字符）自动回退子串匹配以弥补 trigram 长度下限。
- **连续重复合并与软删除**：新采集内容按 `content_hash` 去重，刷新时间戳与缺失媒体路径；支持逻辑删除标记（`deleted_at`）以实现跨设备删除同步与保留策略自动清理。

---

## 3. 内容寻址媒体存储（Content-Addressed Media Store）

图片、富媒体二进制负载与缩略图不直接塞入 SQLite BLOB，而是交由 `crates/apaste-core/src/media.rs` 进行内容寻址落盘：

1. **哈希计算与安全原子写入**：对原始字节计算 SHA-256，严格校验哈希字符防止路径穿越，通过进程 PID + 原子序号临时文件原子落盘至 `<app_data>/media/<hash>.png` 与缩略图 `<hash>_thumb.png`。
2. **自动去重**：相同截图或重复复制的图片共享同一份物理文件，数据库仅保存相对路径与尺寸元数据。
3. **异步解码与缩略图**：图像缩放与编码全部在后台线程完成，卡片流优先加载缩略图，打开 `QuickPreview` 时按需读取原图。
4. **安全清理（GC）**：当历史条目因超出保留上限或用户手动删除被清除时，跳过进行中的 `.tmp_*` 文件并仅清理无引用孤立文件。

---

## 4. Paste Stack 状态机

Paste Stack 用于支持「连续收集多项内容 -> 按顺序逐条自动粘贴」的工作流，状态由 `crates/apaste-core/src/stack.rs` 维护：

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Collecting: "启用 Paste Stack"
  Collecting --> Collecting: "新剪贴板条目自动入队 (FIFO)"
  Collecting --> Pasting: "触发栈粘贴 (快捷键 / 点击)"
  Pasting --> Collecting: "出队写入剪贴板并 Direct Paste，队列非空"
  Pasting --> Idle: "队列已清空且配置自动退出"
  Collecting --> Idle: "用户清空或手动关闭 Paste Stack"
```

- **入队去重与上限保护**：栈模式激活期间，新捕获的合法条目追加至队列尾部，同时仍保留正常历史记录可追溯性。
- **粘贴推进**：每次触发栈粘贴，原子弹出队首项写入系统剪贴板并执行 Direct Paste；前端 `PasteStackBar` 实时反映剩余待粘贴数量与下一项预览。
- **防回环机制**：向系统剪贴板写入待粘贴项前标记内部序列号/忽略标记，避免系统把本次出队写入再次当作「用户新复制」压回栈尾。

---

## 5. 多平台剪贴板与自动粘贴设计

所有平台差异代码均严格隔离在 `crates/apaste-platform/src/{windows,macos,linux}.rs` 并通过 `#[cfg(target_os = ...)]` 条件编译。

### 5.1 Windows（第一优先平台）

- **剪贴板监听与多格式读写**：创建独立后台消息线程与隐藏消息窗口（`HWND_MESSAGE`），调用 `AddClipboardFormatListener` 订阅 `WM_CLIPBOARDUPDATE` 事件；结合 `WritingSelfGuard` 与 `GetClipboardSequenceNumber()` 跳过自身写入引起的回调。支持 `CF_HDROP`（文件）、`PNG` + `CF_DIB`（图片双向编解码）、`HTML Format`（`CF_HTML` 双向包装/解包）与 `CF_UNICODETEXT`。
- **来源应用识别与外部前台追踪**：通过 `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` 持续记录最近一个有效外部前台窗口 `HWND`（过滤本进程、任务栏与桌面窗口类），确保点击系统托盘图标呼出抽屉后仍能准确还原到先前编辑器。
- **多显示器抽屉定位与外点关闭**：通过 `EnumDisplayMonitors` 与 `MonitorFromPoint` / `MonitorFromWindow` + `GetMonitorInfoW` 获取当前活动显示器工作区，底部停靠避让任务栏；抽屉打开时由 `WH_MOUSE_LL`（独立 `LlHookThread` 消息泵）基于 `GetAncestor(GA_ROOT / GA_ROOTOWNER)` 区分抽屉及其 `beyond_window` 浮层与外部窗口，点击外部或抽屉失焦即刻收起。
- **快捷键录制与原生热键钩子**：
  1. **录制**：设置页录制快捷键时启动 `WH_KEYBOARD_LL` 捕获钩子，吞掉被录制的按键，避免系统或其他应用抢占。通过 `crates/apaste-platform/src/keycodes.rs` 的 `WinSwallowState` 显式追踪被吞掉的 Win 键，从而完整支持 `Win + V` 录制。
  2. **注册**：全局快捷键优先走 `global_hotkey`（`RegisterHotKey`）。含 Win 键的组合被系统占用后回退到原生 `WH_KEYBOARD_LL` 钩子：精确匹配修饰键与主键并吞掉对应 `keyDown` / `keyUp`，同时注入未分配的 `0xE8` 掩码键防止松开 Win 键弹出开始菜单。钩子回调仅读写原子状态，无锁无分配。
  3. **抽屉激活**：抽屉呼出时直接通过 `raw-window-handle` 获取真实 Win32 `HWND`，使用 `AllowSetForegroundWindow` + `AttachThreadInput` + `SetForegroundWindow` + `0xE8` 掩码键（不使用会误触菜单栏的 `VK_MENU`）稳定获取键盘焦点，确保 `Esc` 与导航快捷键立即可用。
- **Direct Paste 与安全回退**：
  1. 呼出抽屉前记录原前台窗口句柄 `target_hwnd`。
  2. 用户选择卡片后，先同步隐藏（`SW_HIDE`）并关闭抽屉，再写入系统剪贴板、在独立工作线程调用 `AttachThreadInput` + `SetForegroundWindow` 还原焦点并轮询确认前台就绪、释放残留修饰键后通过 `SendInput`（带 `MapVirtualKeyW` 硬件扫描码）注入 `Ctrl + V`。
  3. **安全回退**：当目标窗口属于更高权限进程（UIPI 隔离）或系统拒绝注入时，不报错崩溃，回退为「内容已保留在剪贴板，请手动 `Ctrl + V`」并展示轻量提示。

### 5.2 macOS

- **剪贴板监听**：后台定时轮询 `NSPasteboard.general.changeCount`，仅当计数递增时读取变化内容，同时记录内部写入后的 `changeCount` 防止自循环。
- **来源应用识别**：读取 `NSWorkspace.shared.frontmostApplication` 获取应用名称与 `bundleIdentifier`。
- **Direct Paste 与权限降级**：通过 `CGEventCreateKeyboardEvent` 模拟 `Cmd + V`；由于 macOS 模拟全局按键需要「辅助功能（Accessibility）」授权，若尚未授权，应用安全回退为仅写入剪贴板并在引导中提示用户开启权限。

### 5.3 Linux

- **剪贴板监听**：X11 环境下通过 `XFixesSelectSelectionInput` 监听 `CLIPBOARD` 所有权变更；Wayland 环境下通过 `zwlr_data_control_manager_v1` 等数据控制协议或 `wl-paste` 机制监听。
- **Direct Paste**：X11 下通过 XTest 模拟 `Ctrl + V`；受限 Wayland 合成器不允许跨客户端伪造输入时，自动降级为写入剪贴板并提示手动粘贴。

---

## 6. 隐私与安全模型（Privacy & Security Model）

### 6.1 平台隐私标记强制过滤

采集剪贴板时**优先于分类与落盘执行**：

| 平台 | 检测格式 / 标记 | 语义与处理 |
| --- | --- | --- |
| Windows | `ExcludeClipboardContentFromMonitorProcessing` | 存在该格式即表示源应用禁止剪贴板工具处理，立即跳过 |
| Windows | `CanIncludeInClipboardHistory` | 读取 `DWORD` 值，为 `0` 时表示禁止记录历史，立即跳过 |
| macOS | `org.nspasteboard.ConcealedType` | 密码管理器等敏感隐藏数据，立即跳过 |
| macOS | `org.nspasteboard.TransientType` | 临时中间剪贴板数据，立即跳过 |
| macOS | `org.nspasteboard.AutoGeneratedType` | 自动生成的临时片段，立即跳过 |

### 6.2 应用黑名单（`ignored_apps`）

用户可在设置中维护 `ignored_apps`（支持按进程名/可执行路径或 Bundle ID 匹配）。监听线程在读取剪贴板负载前先核对当前前台应用，命中即直接丢弃，不进入 SQLite 与媒体库。

### 6.3 本地优先与更新完整性

- **完全本地化存储**：剪贴板历史与媒体文件仅保存于用户本地应用数据目录，不发起任何遥测或未授权网络传输。
- **更新包可信验证**：自动更新清单 `latest.json` 必须通过内置 Ed25519 公钥验证 `latest.json.sig`，校验失败立即拒绝下载或安装。
