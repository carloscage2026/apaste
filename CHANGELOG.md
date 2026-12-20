# 变更日志（Changelog）

本项目所有重要变更都将记录在此文件中。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本 2.0.0（SemVer）](https://semver.org/lang/zh-CN/)。

---

## [Unreleased]

## [0.2.0-beta.6] - 2026-12-20

> **Beta 预发布**：修复开机自启时自动呼出底部抽屉的问题，登录后静默驻留系统托盘；同步迁移并清理 Windows 旧版开机自启注册表项。

### 修复（Fixed）

- **开机自启不再自动呼出面板**：自启项现在带 `--minimized` 参数注册（Windows 与 Linux），带该参数启动时只驻留托盘，不再呼出底部抽屉；双击、安装后启动等手动启动仍会呼出一次抽屉。Windows 下自启项的可执行路径同时改为加引号写入，避免路径含空格时带参数的命令行产生歧义。macOS 登录项无法向进程传递参数，行为不变。
- **旧版自启项迁移（Windows）**：每次启动时，如果注册表里已有指向当前可执行文件的自启项，就把 0.1.x 以 `dev.apaste.app` 注册的项和 0.2.0 早期版本不带参数的 `aPaste` 项改写为 `"<exe>" --minimized`，并删除旧项。指向其他可执行文件的项（调试版、便携版副本）和在任务管理器中被禁用的项不会被改动。升级后若没有手动启动过新版本就直接重启电脑，那一次开机仍会弹出面板，之后恢复静默。
- **关闭「开机自启动」会同时删除旧版 `dev.apaste.app` 项**：此前开关只管理 `aPaste` 这个名字，从 0.1.x 升级的用户关闭开关后仍会开机自启。

## [0.2.0-beta.5] - 2026-12-14

> **Beta 预发布**：新增单条剪贴板记录打码遮蔽功能，在录屏、投屏或旁人在场时为敏感剪贴内容提供一键视觉防窥保护，同时保留搜索、直接粘贴与 S3 多设备云同步体验。

### 新增（Added）

- **剪贴板条目打码遮蔽**：支持通过卡片底部打码按钮、右键菜单及快捷键 `Ctrl+Shift+M`（macOS 为 `Cmd+Shift+M`）对单条剪贴板记录开启或取消打码遮蔽；覆盖文本、代码、链接、富文本、颜色、图片与文件全部类型。
- **临时明文查看与自动恢复遮蔽**：打码条目在抽屉卡片、快速预览、拖拽徽章及顺序粘贴栈条中均默认遮蔽（仅展示自定义名称或安全占位符），支持点击「临时查看 / 重新遮蔽」按需展开，关闭抽屉后自动恢复遮蔽；直接粘贴、纯文本粘贴与复制照常输出原始内容。
- **SQLite v4 持久化与 S3 云同步**：新增幂等数据库 v4 迁移（`clip_items.is_masked`），保留 FTS5/短词可搜索能力与去重打码状态，并随 S3 LWW 云同步在多设备间同步且向后兼容旧版数据。

## [0.2.0-beta.4] - 2026-12-12

> **Beta 预发布**：全面优化三层工作区代码架构，将核心数据库、Windows 平台后端、应用状态管理与抽屉/设置视图拆分为高内聚子模块树，提升可维护性与扩展性；同步加固部分边界安全性与 UI 线程隔离，保持原有数据格式与公开行为 100% 兼容。

### 变更（Changed）

- **核心层模块化（`apaste-core`）**：将 `db.rs` 拆分为 `db/`（`schema`、`clips`、`search`、`pinboards`、`settings`、`sync`、`tests`），抽离 `engine.rs`，模块化 `classifier/` 与 `updater/` 并复用底层工具函数，同时将 S3 同步周期拆分为清晰阶段方法。
- **平台层抽象与隔离（`apaste-platform`）**：在严格 `#[cfg(target_os = "windows")]` 隔离下将 `windows.rs` 拆分为 `windows/`（`clipboard`、`hooks`、`focus`、`display`），引入内部 `PlatformBackend` trait 统一 Windows/macOS/Linux 实现边界，并补齐键码/显示编解码单元测试。
- **应用层状态与视图模块化（`apaste-app`）**：将 `store.rs` 拆分为 `store/` 领域子模块，分离 `main.rs`、`runtime.rs` 与 `windows/{mod,events}.rs`；将 `views/drawer.rs` 与 `views/settings.rs` 分别拆分为按功能与设置页组织的子模块树，抽离 `views/shared.rs` 与 `views/settings/form.rs` 复用原语。

### 修复与加固（Fixed）

- **UI 线程与边界安全加固**：将开机自启设置（`set_launch_at_login`）移出 UI 线程执行；修复十六进制色值解析在非 ASCII 字符上的 UTF-8 字节切片风险；补充 27 个单元与模块测试（总测试数提升至 91）。

## [0.2.0-beta.3] - 2026-12-11

> **Beta 预发布**：全面修复抽屉右键菜单定位、Direct Paste 焦点还原、`Esc`/外点关闭、双击粘贴后二次呼出闪退、卡片流横向滚轮与滚动条缺失，以及 Windows 应用图标统一问题；补齐多格式剪贴板、`Win+V` 原生快捷键录制、键入即搜与云同步稳定性加固。

### 新增（Added）

- **统一应用图标**：由 `assets/icon.png` 生成多分辨率 `assets/icon.ico`（16–256px），嵌入 `apaste.exe` 资源 ID `1`、Windows 设置窗口大/小图标与 Inno Setup 安装器，使文件资源管理器、任务栏、`Alt+Tab`、窗口标题栏与系统托盘图标完全一致。
- **卡片流横向滚轮、触控板与可见横向滚动条**：卡片列表支持普通鼠标垂直滚轮与精密触控板垂直手势映射为横向滚动，并新增底部圆角横向滚动条（内容未溢出时自动隐藏，支持拖拽滑块与点击轨道跳转）；同步为快速预览正文区与设置页启用滚动条。
- **快捷键、键入即搜与托盘能力补齐**：补齐 `Home`/`End`、`Cmd/Ctrl+[`/`]`、`Cmd/Ctrl+Shift+S`、`Cmd/Ctrl+,`、`Cmd/Ctrl+1..9`、`Cmd/Ctrl+F`、抽屉内直接键入即搜（type-to-search）、`rich_text` 类型筛选、超 100 条历史自动分页加载、托盘「暂停/恢复剪贴板监听」以及设置页 Windows 原生 `Win+V` 快捷键录制。
- **Windows 多格式剪贴板支持**：补齐 `CF_HDROP`（文件）、`PNG` + `CF_DIB`（图片双向编解码）与 `HTML Format`（`CF_HTML` 双向包装/解包）读写。

### 修复（Fixed）

- **右键菜单定位与交互**：卡片与看板右键菜单改为基于点击坐标的 `beyond_window` 定位浮层，突破抽屉高度限制并支持左键外点关闭与看板子列表滚动；图片卡片隐藏纯文本粘贴选项。
- **抽屉激活、Direct Paste、`Esc` 与外点关闭**：通过 `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)` 持续追踪外部前台窗口、`raw-window-handle` 真实 `HWND` 激活（无 `VK_MENU` 副作用）、同步隐藏后再焦点还原并注入带硬件扫描码的 `Ctrl+V`、`capture_key_down` 严格 `Esc` 优先链，以及独立消息泵 `WH_MOUSE_LL` 外点监听，彻底修复呼出后无法直接粘贴到光标位置及 `Esc`/点击外部不关闭的问题。
- **双击粘贴后二次呼出闪退**：修复在 `DrawerView` 回调内重入 `handle.update` 静默失败导致隐藏幽灵窗口泄漏的问题，引入代际隔离与 220ms 激活稳定宽限期，重构 `activate_drawer_window` 消除前台锁下 `WM_ACTIVATE` 震荡，并防止长按原生热键连发。
- **数据库与 S3 云同步可靠性**：修复远端看板同步 `INSERT OR REPLACE` 级联误删 `pinboard_items` 与取消固定不同步的问题；S3 HTTP I/O 期间不再持有 SQLite 锁；收窄 FTS5 触发器与检索列避免命中 `metadata_json` 键名；加固媒体路径校验、隐私黑名单完整路径/名称匹配与敏感凭据内存清零。

## [0.2.0-beta.2] - 2026-12-11

> **Beta 预发布**：加入自动更新。从 `0.2.0-beta.1` 升级请到 Release 页面手动下载安装：该版本的「安装并重启」只会退出应用，不会真正安装更新。装上本版本之后，应用会自行检查、下载后续版本，并在你退出时安装。

### 新增（Added）

- **自动更新**：应用在启动 30 秒后检查更新，之后每 6 小时检查一次。发现新版本会在后台下载并校验（SHA-256 与大小），提示「更新已就绪」，并在你从托盘退出 aPaste 时自动安装；也可以在设置的「更新」页点「安装并重启」立即安装。设置里新增「自动下载更新」开关，默认开启，关闭后只在手动检查时才联网。
- **发布时自动签名更新清单**：发布工作流为每个版本生成并校验 `latest.json` 与 `latest.json.sig`，并更新 `beta-channel`；新增 `apaste-manifest` 命令行工具（签名、验证、生成变更说明、生成密钥）。

### 修复（Fixed）

- **更新包安全检查**：下载地址必须是 https，清单必须带 SHA-256；下载先写入临时文件，校验通过才落盘，失败不会留下半截文件。安装只从压缩包里取出 `aPaste.exe`，其余条目一律忽略。
- **更新器版本比较**：改为按 SemVer 2.0 比较预发布版本号。此前按字符串比较，`beta.10` 会被判断为比 `beta.9` 旧，到那时更新会无声停止，反向还会把旧版本当成更新提示；带构建元数据（`+...`）的版本号也会被错误解析。版本号格式无效时现在会报错，不再被当作有更新或没有更新。

## [0.2.0-beta.1] - 2026-12-11

> **Beta 预发布**：首个基于 Rust 重写（`gpui-kit` + `gpui-fast`）的 Beta 版本，取代 0.1.x 的 `nsh` 实现，并修复 `0.2.0-alpha.2` 在 Windows 上启动即退出的问题。本版本未附带签名更新清单（`latest.json`），应用内更新检查不会提示它，请在 Release 页面手动下载安装。

### 变更（Changed）

- **纯 Rust 重写**：应用改为基于 `gpui-kit` 0.13 与 `gpui-fast` 0.1.22 的原生桌面应用，工作区拆分为 `apaste-core`、`apaste-platform`、`apaste-app` 三个 crate；沿用原有数据目录（`dev.apaste.app`）与现有数据库。

### 修复（Fixed）

- **Windows 启动即退出**：`0.2.0-alpha.2` 的可执行文件缺少应用清单，系统加载旧版 `comctl32`（没有 `TaskDialogIndirect`），进程在 `main` 之前以 `0xC0000139` 退出。现在可执行文件内嵌清单（Common-Controls 6.0、Windows 10/11、PerMonitorV2 DPI），资源嵌入失败时构建会直接报错。
- **关闭抽屉后托盘消失**：抽屉是唯一的窗口，关闭它会让整个应用退出。现在应用常驻托盘，只有托盘菜单的「退出」会结束进程。
- **卡片拖拽至看板**：拖拽预览显示在光标右下方的单行徽标中（最宽 224px，超出以省略号截断，优先显示自定义标题），不再远离光标、被裁到窗口外或一字一行；拖回来源看板时不再高亮，也不接受放下。

## [0.1.2-beta.6] - 2026-12-10

> **Beta 预发布**：修复剪贴板内联命名在回车保存与看板非最新记录场景下的交互问题，呼出抽屉时默认选中并定位到最新记录；新增卡片拖拽至看板、看板快捷移出及底栏快捷键角标对齐优化。

### 新增（Added）

- **卡片拖拽至看板**：支持将剪贴板卡片向上拖拽到顶部看板标签（带悬浮预览与目标高亮）；从「剪贴板历史」拖入为添加到目标看板，从看板 A 拖入看板 B 为移动到目标看板。
- **看板快捷移出**：在自定义看板视图下，卡片底部操作栏的删除图标切换为「从看板移除」（永久删除保留在右键菜单中），同时右键菜单顶层新增「从看板移除」选项，仅移出当前看板并保留历史记录。
- **内联重命名确认与取消按钮**：内联重命名输入框旁新增 `✓` 保存与 `×` 取消快捷按钮，并在切换卡片、聚焦搜索框、切换看板/筛选或点击抽屉外部时自动保存。

### 优化（Changed）

- **呼出抽屉自动定位最新记录**：每次呼出剪贴板抽屉时保留上次所在的看板与筛选条件，同时默认选中第一条（最新）记录并将列表滚动回到最左侧。
- **卡片底栏 `Ctrl+N` 视觉对齐**：修复快捷键角标因 `self-start` 导致的垂直偏上问题，使其与底栏字数统计及图标按钮严格居中对齐。

### 修复（Fixed）

- **内联重命名回车无响应**：将 `CardStrip` 的 `enter` / `shift+enter` 快捷键作用域收窄为 `when: "notEditing"` 并显式配置 `submitBehavior="submit"`，确保重命名输入框及新建看板弹窗中按回车可直接提交。
- **看板非最新记录命名闪退**：将内联重命名状态上移至 `store` 避免 `<List>` 复用的单元格状态被后台轮询覆盖，移除脆弱的 `onFocusOut` 自动关闭并在点击卡片进入重命名时跳过列表滚动，彻底消除 Windows 上输入框瞬间变回不可编辑的问题。

## [0.1.2-beta.5] - 2026-12-09

> **Beta 预发布**：接替因发布工作流失败而未能发布的 `v0.1.2-beta.4`，包含其全部变更，并修复 NSH 0.9 类型检查失败的问题。新增剪贴记录自定义命名与搜索、卡片快捷删除按钮、呼出面板内看板增删与拖拽排序，以及托盘图标统一。

### 新增（Added）

- **剪贴记录自定义命名与全文搜索**：
  - 卡片顶部标题旁新增修改图标按钮，点击（或右键「重命名」 / 按 `F2` / 快速预览点「重命名」）直接在卡片头部内联输入名称并回车保存；支持输入空字符串回车清除名称并恢复默认显示。
  - SQLite 新增 v3 迁移（`custom_title`、`captured_at`），重命名不改变记录原有时间顺序，同时支持通过搜索框检索中英文自定义名称（1–2 字短词及 3+ 字子串）与原始内容，并自动参与 S3 云同步。
- **卡片快捷删除按钮**：卡片底部工具栏新增删除图标按钮，支持一键删除单条粘贴记录。
- **呼出面板看板管理与拖拽排序**：
  - 呼出面板顶部看板栏支持直接按住自定义看板标签左右拖动排序（「剪贴板历史」固定在首位），松手后通过 `APasteEngine.reorderPinboards` 单事务原子持久化并支持 S3 云同步。
  - 支持在呼出面板内右键编辑、左移/右移或删除看板，选中自定义看板时显示快捷删除按钮，所有看板删除均弹出二次确认弹窗（仅删除看板分类，保留剪贴历史记录）。

### 优化（Changed）

- **托盘图标与应用图标统一**：系统托盘图标改为复用 `assets/icon.png`，与任务栏及应用窗口图标保持一致。

### 修复（Fixed）

- **NSH 0.9 `KeyEvent` 类型兼容**：NSH 0.9.0 为 `KeyEvent` 新增必填字段 `timestamp` 与 `cancelled`，发布工作流的 `nsh check` 因此失败，`v0.1.2-beta.4` 未能生成 GitHub Release。原生按键捕获的 `KeyEvent` 转换（`src/ui/ShortcutRecorder.tsx`）与 UI 测试夹具（`src/ui/ui.harness.tsx`）补齐这两个字段后以本版本重新发布。

## [0.1.2-beta.3] - 2026-12-09

> **Beta 预发布**：修复设置页选择「测试版」更新通道后检查更新报错的问题。已安装的 `0.1.2-beta.2` 及更早版本需要手动安装本版本一次，之后测试版通道才能自动更新。

### 修复（Fixed）

- **测试版更新通道报错**：`nsh.json` 补充 `updater.channels.beta`，修复检查更新时出现 `channel "beta": the package declares no such channel` 的问题。
- **发布流程**：发布工作流把每次发布的签名清单同步到滚动 Release `beta-channel`，作为测试版通道的固定清单地址；正式版也会写入，测试版用户可以升级到正式版。

## [0.1.2-beta.2] - 2026-12-08

> **Beta 预发布**：新增多显示器支持（含 Windows 混合 DPI 适配），并修复抽屉呼出后点击屏幕其他位置不自动收起的问题。请在 Windows 多屏环境下重点验证：
> 在副屏应用中按快捷键或点击副屏托盘图标时，抽屉准确贴底显示在目标显示器且不遮挡任务栏；设置页支持切换「跟随焦点窗口 / 跟随鼠标 / 仅主显示器」；
> 呼出抽屉后点击其他应用、桌面空白处、任务栏或副屏时抽屉立即收起，点击托盘收起不会闪回重开。

### 新增（Added）

- **多显示器与混合 DPI 定位支持**：
  - 原生引擎新增 `APasteEngine.getActiveDisplayContext()`（Windows 基于 Win32 `GetMonitorInfoW` + `GetDpiForMonitor` 采集物理/逻辑几何，macOS 基于 CoreGraphics 采集光标与前台窗口位置），修复此前因 `focusedWindow()` 仅识别本应用窗口而始终回退主屏的问题。
  - 在「设置 -> 通用」新增「显示位置」选项：支持 **跟随焦点窗口**（默认，获取不到时自动回退到鼠标所在屏）、**跟随鼠标**、**仅主显示器**。
  - 托盘图标点击跟随 `TrayClickEvent.bounds` 所在显示器，设置窗口从抽屉或托盘打开时同步在当前活动显示器居中显示。

### 修复（Fixed）

- **呼出抽屉后点击屏幕其他位置不自动收起**：
  - Windows 下呼出抽屉时新增 `APasteEngine.activateDrawerWindow()`（通过 `AttachThreadInput` + `SetForegroundWindow` 绕过后台热键轮询触发的前台锁），并结合 `closeOnBlur` + `onFocusChange` 双保险，确保呼出即获焦且失焦立即收起。
  - 新增仅在抽屉打开期间运行的 Windows `WH_MOUSE_LL` 外部点击监听（不吞咽鼠标事件、关闭即卸载），确保在提权窗口、桌面与任务栏等场景下点击外部也能可靠收起。
  - 为托盘点击新增 250ms 外部收起防抖，避免点击托盘收起抽屉后松手瞬间又重新弹出。

## [0.1.2-beta.1] - 2026-12-08

> **Beta 预发布**：新增 Windows 键组合快捷键与应用图标，请在 Windows 上重点验证：
> 录制 `Win + V` 后不弹开始菜单或系统剪贴板历史；`Win + V` 能在任意应用中呼出抽屉；松开 Win 键不弹开始菜单；
> 按住不重复触发；窗口、任务栏、安装器与开始菜单显示应用图标。
> 焦点在管理员权限窗口时 `Win + V` 不会触发（UIPI），属预期限制。遇到问题请到 Issues 反馈。

### 新增（Added）

- **Windows 键组合快捷键（如 `Win + V`）**：设置页可以录制含 Win 键的组合，并真正生效。`GlobalShortcut`（`RegisterHotKey`）被系统拒绝后，由新增的原生键盘钩子（`ext/apaste-native/src/hotkey.rs`、`platform/windows.rs`）接管，匹配时吞掉按键并注入掩码键避免弹出开始菜单；前端新增 `src/store/nativeHotkeys.ts` 负责注册与 50 ms 轮询。焦点在管理员权限窗口时钩子不触发（UIPI），属预期限制。
- **应用图标**：`nsh.json` 新增 `icon`，由 `assets/app-icon.svg` 生成 `assets/icon.png`（Windows / Linux）与 `assets/icon-macos.png`（macOS）。此前打包出的 `aPaste.exe` 不含图标资源，窗口、任务栏与安装器均显示系统默认图标。

### 修复（Fixed）

- **录制快捷键时丢失 Win 修饰键**：Windows 捕获钩子吞掉 Win 键按下后仍用 `GetAsyncKeyState` 读取其状态，导致随后的 `V` 被判为“需要修饰键”，`Win + V` 无法录制。现由钩子自行记录被吞掉的 Win 键；Win 键的抬起仅在其按下被吞掉时才吞掉。
- Direct Paste 注入的按键现在带有应用自有标记，避免被原生热键钩子误判为用户输入。

## [0.1.1] - 2026-12-07

### 新增（Added）

- **原生快捷键捕获与失焦恢复**：在 `ext/apaste-native` 新增底层键盘捕获钩子（Windows `WH_KEYBOARD_LL` 与 macOS `CGEventTap`）及 `ShortcutRecorder` 失焦暂停/恢复与中断提示，支持录制时拦截系统或第三方热键抢占。

### 修复（Fixed）

- **测试隔离**：为 `SettingsWindow` / `settings.harness.tsx` 与 `App.test.tsx` 增加原生快捷键捕获适配器隔离，确保无头 UI 测试在 Windows 宿主环境下稳定通过。

## [0.1.0] - 2026-12-07

### 新增（Added）

- **项目工程与治理基线（M0）**：建立 `AGENTS.md` 开发与架构规范、`README.md`、`RELEASE.md` 发布与自动更新治理文档、`docs/architecture.md` 架构设计文档与 `docs/development.md` 开发指南。
- **CI/CD 自动化流水线**：新增 `.github/workflows/ci.yml`（覆盖 `windows-latest`、`macos-latest`、`ubuntu-latest` 的 Rust 与 NSH 检查/测试）及 `.github/workflows/release.yml`（三端打包、Inno Setup 安装器生成、Ed25519 更新清单签名与 GitHub Release 发布）。
- **核心应用与设计系统规划**：确立基于 `nsh.dev` + `nsh/base` 的应用设计系统（`src/ui/`）、单向信号状态管理（`src/store/`）、底部悬浮抽屉与横向卡片界面（`src/components/`、`src/windows/`）。
- **Rust 原生剪贴板引擎规划（`ext/apaste-native`）**：基于 SQLite + FTS5 全文索引、内容寻址媒体存储、内容分类器、Paste Stack 队列以及 Windows-first（含 macOS / Linux）平台剪贴板监听、隐私过滤与 Direct Paste 能力。
- **自动更新支持**：集成 `nsh/updater` 更新检查、下载与重启/退出安装流程。
- **交互式快捷键录制**：在 `src/ui/ShortcutRecorder.tsx` 与设置页常规标签页支持直接按键录制组合键、实时修饰键预览、系统保留键与热键冲突检测、录制期间自动暂停全局快捷键监听以及 `Esc` 取消 / `Backspace` 清空 / 一键恢复默认。
- **S3 协议远程存储与同步**：在 `ext/apaste-native/src/sync/` 实现纯 Rust AWS Signature V4 + `rustls`（零 OpenSSL 依赖）S3 兼容客户端、可选 AES-256-GCM 端到端加密、系统凭据库优先存储（降级本地 `0600` 凭据文件）、SQLite v2 软删除墓碑与 LWW 增量同步，并在设置页新增「云同步 / S3」标签页（支持 AWS S3 / Cloudflare R2 / MinIO / 阿里云 OSS / 腾讯云 COS 预设、连接测试、定时自动同步与托盘快捷同步）。
