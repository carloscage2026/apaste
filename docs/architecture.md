# aPaste 系统架构设计

本文档阐述 **aPaste** 的分层架构、数据存储与全文检索设计、内容寻址媒体库、Paste Stack 状态机、跨平台剪贴板与 Direct Paste 机制，以及隐私与安全模型。

---

## 1. 分层架构（Layered Architecture）

aPaste 采用「轻 UI 壳 + 响应式信号状态 + Rust `nshm` 原生引擎」的严格单向分层架构：

- **窗口与系统集成层（`App.tsx`、`src/windows/`）**：管理抽屉窗口生命周期、系统托盘（Tray）、全局快捷键（GlobalShortcut）、多显示器底部停靠定位，以及设置窗口与 `nsh/updater` 自动更新调度。
- **应用设计系统层（`src/ui/`）**：基于 `nsh/base` 构建主题化无障碍原语（Button、Input、Popover、Toast 等），使用语义化主题 Token，被所有业务组件复用。
- **领域组件层（`src/components/`）**：包括 `DrawerHeader`、`CardStrip`、`ClipCard`、`QuickPreview`、`PasteStackBar` 等，负责底部横向虚拟化卡片列表与快捷交互。
- **响应式状态层（`src/store/`）**：持有私有 `signal`，仅暴露只读访问器与语义化操作函数，防止视图层直接篡改状态或反向依赖原生实现。
- **Rust `nshm` 原生引擎层（`ext/apaste-native/`）**：通过 `blocking(...)` 将全部磁盘 I/O、SQLite 查询、图像解码、剪贴板监听与输入注入移出 UI 线程，按模块隔离 `db`、`media`、`classifier`、`stack`、`hotkey`（原生全局热键判定与注册表）与 `platform/{windows,macos,linux}`。

```mermaid
flowchart TB
  subgraph UI["UI 与窗口层 (NSH TSX)"]
    Win["App.tsx / src/windows (Tray, GlobalShortcut, Multi-Display)"]
    Comp["src/components (DrawerHeader, CardStrip, ClipCard, QuickPreview, PasteStackBar)"]
    DS["src/ui (封装 nsh/base + 语义化主题 Token)"]
  end

  subgraph State["状态管理层"]
    Store["src/store (私有 signal -> 只读访问器 + 语义化 Actions)"]
  end

  subgraph Engine["Rust nshm 原生引擎 (ext/apaste-native, blocking I/O)"]
    Classifier["classifier (内容类型识别与元数据提取)"]
    Stack["stack (Paste Stack 队列调度)"]
    DB["db (SQLite WAL + FTS5 全文检索)"]
    Media["media (内容寻址媒体存储与缩略图)"]
    Platform["platform/{windows,macos,linux} (剪贴板监听 / 隐私过滤 / Direct Paste / 快捷键捕获与原生热键钩子)"]
  end

  subgraph OS["操作系统与持久化边界"]
    SQLite["SQLite 数据库文件"]
    Blob["内容寻址媒体目录 (media/)"]
    SysClip["OS Clipboard / Foreground Window / SendInput"]
  end

  Win --> Store
  Comp --> DS
  Comp --> Store
  Store --> Classifier
  Store --> Stack
  Store --> DB
  Store --> Media
  Store --> Platform
  Platform --> Classifier
  Classifier --> DB
  Classifier --> Media
  DB --> SQLite
  Media --> Blob
  Platform --> SysClip
```

---

## 2. SQLite + FTS5 数据模型设计

数据库开启 `WAL` 日志模式与外键约束（`PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;`），所有写入与检索均由 `db` 模块在 `blocking(...)` 线程池中执行。

### 核心表结构

```sql
-- 剪贴板主记录表
CREATE TABLE IF NOT EXISTS clips (
  id                TEXT PRIMARY KEY,
  content_hash      TEXT NOT NULL,
  kind              TEXT NOT NULL,          -- text | link | code | image | file | color
  text_content      TEXT,                   -- 纯文本/链接/代码/文件路径摘要
  preview_text      TEXT,                   -- 裁剪后的卡片展示文本
  byte_size         INTEGER NOT NULL DEFAULT 0,
  source_app        TEXT,                   -- 来源应用展示名
  source_app_id     TEXT,                   -- Windows 进程/路径 或 macOS Bundle ID
  source_accent     TEXT,                   -- 数据层来源应用识别色值
  media_hash        TEXT,                   -- 关联内容寻址媒体文件哈希（如图片）
  metadata_json     TEXT,                   -- 扩展元数据（宽高、颜色格式、域名、语言等）
  created_at        INTEGER NOT NULL,       -- Unix 毫秒时间戳
  last_pasted_at    INTEGER,
  paste_count       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_clips_created_at ON clips (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_clips_content_hash ON clips (content_hash);

-- FTS5 全文检索虚拟表（外部内容表模式，避免重复存储正文）
CREATE VIRTUAL TABLE IF NOT EXISTS clips_fts USING fts5(
  text_content,
  source_app,
  metadata_json,
  content='clips',
  content_rowid='rowid',
  tokenize='unicode61 remove_diacritics 1'
);

-- 固定看板表（Pinboards）
CREATE TABLE IF NOT EXISTS pinboards (
  id                TEXT PRIMARY KEY,
  name              TEXT NOT NULL,
  color             TEXT,
  icon              TEXT,
  sort_order        INTEGER NOT NULL DEFAULT 0,
  created_at        INTEGER NOT NULL
);

-- 看板条目关联表
CREATE TABLE IF NOT EXISTS pinboard_items (
  pinboard_id       TEXT NOT NULL REFERENCES pinboards(id) ON DELETE CASCADE,
  clip_id           TEXT NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
  sort_order        INTEGER NOT NULL DEFAULT 0,
  pinned_at         INTEGER NOT NULL,
  PRIMARY KEY (pinboard_id, clip_id)
);

-- 应用设置与隐私忽略列表
CREATE TABLE IF NOT EXISTS ignored_apps (
  app_id            TEXT PRIMARY KEY,       -- 进程名/路径/Bundle ID
  display_name      TEXT,
  created_at        INTEGER NOT NULL
);
```

### 检索与去重策略

- **触发器同步**：通过 `AFTER INSERT`、`AFTER DELETE`、`AFTER UPDATE` 触发器保持 `clips_fts` 与 `clips` 原子同步，检索时直接关联 `clips_fts MATCH ?` 并按 `created_at DESC` / `bm25` 排序返回。
- **连续重复合并**：当新采集内容的 `content_hash` 与最近一条未固定记录一致时，刷新其 `created_at` 与来源元数据，避免连续误触复制产生冗余卡片。

---

## 3. 内容寻址媒体存储（Content-Addressed Media Store）

图片、富媒体二进制负载与缩略图不直接塞入 SQLite BLOB，而是交由 `media` 模块进行内容寻址落盘：

1. **哈希计算与分片路径**：对原始字节计算密码学哈希（如 SHA-256），按前两位与三四位分片保存至 `<app_data>/media/<ab>/<cd>/<hash>.<ext>`，缩略图按固定后缀（如 `<hash>.thumb.webp` 或 `.png`）并列存放。
2. **自动去重**：相同截图或重复复制的图片共享同一份物理文件，数据库仅保存 `media_hash` 与尺寸元数据。
3. **异步解码与缩略图**：图像缩放与编码全部在 `blocking(...)` 中完成，前端卡片流仅加载轻量缩略图，打开 `QuickPreview` 时再按需读取原图。
4. **安全清理（GC）**：当历史条目因超出保留上限或用户手动删除而从 `clips` 移除时，仅当没有任何 `clips` 记录继续引用同一 `media_hash` 时才清理磁盘文件。

---

## 4. Paste Stack 状态机

Paste Stack 用于支持「连续收集多项内容 -> 按顺序逐条自动粘贴」的工作流，状态由 `ext/apaste-native/src/stack` 维护：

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

所有平台差异代码均严格隔离在 `ext/apaste-native/src/platform/{windows,macos,linux}` 并通过 `#[cfg(target_os = ...)]` 条件编译。

### 5.1 Windows（第一优先平台）

- **剪贴板监听**：创建独立后台消息线程与隐藏消息窗口（`HWND_MESSAGE`），调用 `AddClipboardFormatListener` 订阅 `WM_CLIPBOARDUPDATE` 事件；结合 `GetClipboardSequenceNumber()` 跳过自身写入引起的回调。
- **来源应用识别**：读取 `GetForegroundWindow()` 对应进程 PID，提取可执行路径、进程名与窗口信息，用于来源标签显示及 `ignored_apps` 过滤。
- **多显示器抽屉定位**：在呼出抽屉前捕获光标或当前前台窗口所在监视器工作区（`MonitorFromPoint` / `MonitorFromWindow` + `GetMonitorInfoW`），按当前监视器 DPI 计算底部工作区坐标（避让任务栏）。
- **快捷键录制与原生热键钩子**：
  1. **录制**：设置页录制快捷键时启动 `WH_KEYBOARD_LL` 捕获钩子，吞掉被录制的按键，避免系统或其他应用抢占。被吞掉的 Win 键按下系统从未见到，`GetAsyncKeyState` 读不到它，所以钩子自己记录哪些 Win 键被吞掉（`platform/keycodes.rs` 的 `WinSwallowState`），否则随后的 `V` 会丢失 Win 修饰键，录不成 `Win + V`。
  2. **注册**：全局快捷键先走 `GlobalShortcut`（`RegisterHotKey`，焦点在管理员窗口时也能触发）。含 Win 键的组合（典型是被系统剪贴板历史占用的 `Win + V`）被拒绝后，回退到第二个 `WH_KEYBOARD_LL` 钩子（`hotkey.rs` 的纯逻辑 + `platform/windows.rs` 的钩子线程）：精确匹配已注册的修饰键与主键后吞掉该按键，并注入一个未分配的 `vkE8` 掩码键，防止松开 Win 键时弹出开始菜单。钩子回调只读原子变量，不加锁、不分配，超时会被系统静默摘除。
  3. **通知**：引擎无法回调 JS，命中的热键置位标志，`src/store/nativeHotkeys.ts` 每 50 ms 轮询一次（仅在有原生热键注册时）。
  4. **限制与隐私**：钩子收不到发往更高权限（管理员）窗口的按键（UIPI），此时系统自带行为照常；钩子只比较按键与已注册组合，不记录、不外传按键内容。
- **Direct Paste 与安全回退**：
  1. 呼出抽屉前记录原焦点窗口句柄 `target_hwnd`。
  2. 用户选择卡片后，先写入系统剪贴板，隐藏抽屉并将焦点还原给 `target_hwnd`（必要时通过 `AttachThreadInput` / `SetForegroundWindow` 协作）。
  3. 注入 `SendInput` 组合键 `Ctrl + V`（若为纯文本粘贴模式则仅写入纯文本格式后注入）。
  4. **安全回退**：当目标窗口属于更高权限进程（UIPI 隔离，如管理员权限终端/任务管理器）或系统拒绝注入时，不报错崩溃，回退为「内容已保留在剪贴板，请手动 `Ctrl + V`」并展示轻量提示。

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
