# 开发指南（Development Guide）

本文档说明 **aPaste** 在 Windows、macOS、Linux 上的开发环境搭建、仓库目录结构、本地运行与调试方法、测试编写规范及新增 NSH UI 组件流程。

---

## 1. 环境准备（Prerequisites）

### 1.1 Windows（第一优先开发与验证平台）

1. **C++ 构建工具与 Windows SDK**：安装 Visual Studio Build Tools（勾选「使用 C++ 的桌面开发」与最新 Windows 10/11 SDK）。
2. **WebView2 Runtime**：Windows 11 默认内置；Windows 10（1809+）如缺失请安装 Evergreen WebView2 Runtime。
3. **Rust 工具链**：通过 [rustup](https://rustup.rs/) 安装 `stable` 工具链（含 `rustfmt` 与 `clippy`）。
4. **`nsh` CLI**：在 PowerShell 中执行：
   ```powershell
   irm https://nsh.dev/install.ps1 | iex
   ```
5. **Inno Setup 6**（本地打包 `-setup.exe` 安装器需要）：安装 Inno Setup 6，并确认 `iscc.exe` 已加入 `PATH`。

### 1.2 macOS

1. **Xcode Command Line Tools**：
   ```bash
   xcode-select --install
   ```
2. **Rust 工具链**：通过 `rustup` 安装 `stable` 工具链。
3. **`nsh` CLI**：
   ```bash
   curl -fsSL https://nsh.dev/install.sh | sh
   ```

> **开发提醒**：在 macOS 上开发可以完整验证 TSX UI、SQLite/FTS5、媒体存储、Paste Stack 与 macOS 剪贴板逻辑，但涉及 Windows 隐私格式、Win32 `SendInput` Direct Paste 与多屏 DPI 行为时，务必通过 Windows 实机或 GitHub Actions `windows-latest` 进行最终验证。

### 1.3 Linux（Ubuntu / Debian 示例）

1. **系统与 GTK4 开发依赖**：
   ```bash
   sudo apt-get update
   sudo apt-get install -y \
     build-essential \
     pkg-config \
     libgtk-4-dev \
     libssl-dev \
     libsqlite3-dev \
     libx11-dev \
     libxfixes-dev \
     libxtst-dev
   ```
2. **Rust 工具链**：通过 `rustup` 安装 `stable` 工具链。
3. **`nsh` CLI**：
   ```bash
   curl -fsSL https://nsh.dev/install.sh | sh
   ```

---

## 2. 仓库目录结构（Project Layout）

```text
apaste/
├── AGENTS.md                   # 架构边界、NSH/Rust 编码规范与提交检查清单
├── README.md                   # 项目概览与快捷键速查
├── RELEASE.md                  # SemVer、发布通道与 nsh/updater 治理
├── CHANGELOG.md                # Keep a Changelog 变更记录
├── nsh.json                    # NSH 应用配置（名称、版本、图标、主题、入口、更新公钥）
├── theme.json                  # 语义化设计令牌（亮色/暗色主题变量）
├── tsconfig.json               # TypeScript 编译选项
├── App.tsx                     # 应用主入口与全局窗口调度
├── App.test.tsx                # 应用层 TSX 集成测试
├── assets/                     # 应用图标（SVG 源文件与生成的 PNG）、托盘图标等静态资源
├── locales/                    # 多语言本地化资源（中文/英文等）
├── src/
│   ├── windows/                # 窗口生命周期、托盘、全局快捷键与多屏抽屉定位
│   ├── ui/                     # 基于 nsh/base 封装的应用设计系统组件
│   ├── store/                  # 私有 signal 状态管理（只导出读访问器与语义 actions）
│   └── components/             # 领域 UI 组件（DrawerHeader, CardStrip, ClipCard 等）
├── ext/
│   └── apaste-native/          # Rust nshm 原生引擎 crate
│       ├── Cargo.toml
│       └── src/
│           ├── db/             # SQLite + FTS5 存储与迁移
│           ├── media/          # 内容寻址媒体存储与缩略图
│           ├── classifier/     # 剪贴板内容分类与元数据提取
│           ├── stack/          # Paste Stack 顺序粘贴队列
│           └── platform/       # windows / macos / linux 平台原生实现
├── docs/
│   ├── architecture.md         # 系统架构设计文档
│   └── development.md          # 本开发指南
└── .github/workflows/
    ├── ci.yml                  # 三端持续集成校验
    └── release.yml             # 标签触发打包、清单签名与 Release 发布
```

---

## 3. 本地运行与调试（Running Locally & Debugging）

### 常用开发命令

```bash
# 1. 类型检查与生成/校验原生桥接声明
nsh check

# 2. 启动开发运行（支持 TSX 热重载）
nsh run

# 3. 验证 Rust 引擎格式、静态检查与测试
cargo fmt --manifest-path ext/apaste-native/Cargo.toml --check
cargo clippy --manifest-path ext/apaste-native/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path ext/apaste-native/Cargo.toml

# 4. 运行 NSH 应用测试
nsh test
```

### 调试建议

- **日志输出**：运行 `nsh run` 前可设置 `RUST_LOG=apaste_native=debug` 查看 Rust 原生线程中的剪贴板变更事件、隐私标记过滤命中情况与数据库耗时。
- **避免污染个人剪贴板库**：调试破坏性迁移或测试批量写入时，建议为测试环境配置独立的临时数据目录，避免影响日常工作剪贴板数据。
- **Windows 全局快捷键排查**：若全局快捷键注册失败，检查是否与其他软件冲突，并确认托盘菜单仍可作为兜底呼出入口。含 Win 键的组合键（如 `Win + V`）在 `GlobalShortcut`（`RegisterHotKey`）被系统拒绝后，会改由 Rust 引擎的原生键盘钩子接管（`ext/apaste-native/src/hotkey.rs` 与 `platform/windows.rs`）；若此时仍提示“被占用”，说明钩子也无法服务该组合（例如不含 Win 键、与另一个热键重复，或钩子安装失败）。焦点在管理员权限窗口时钩子收不到按键，属于预期限制。
- **性能排查**：确保所有 SQLite 查询、图片缩略图读写与剪贴板读取均处于 `blocking(...)` 内执行，避免在 UI 主线程进行同步阻塞操作。

### 应用图标

应用图标以 `assets/app-icon.svg` 为唯一源文件，同步生成三份图标资产以保持跨平台与托盘完全一致：
- `assets/icon.png`（1024×1024 RGBA）：系统托盘图标（`crates/apaste-app/src/windows.rs` 的 `TRAY_ICON_PNG`）及 Linux 图标，同时作为 Windows `.ico` 的源图。
- `assets/icon.ico`（含 `16 / 24 / 32 / 48 / 64 / 128 / 256` 多分辨率帧）：由 `crates/apaste-app/build.rs` 通过 `winresource` 嵌入 `apaste.exe` 资源 ID `1`（供文件资源管理器、任务栏、Alt+Tab 与 `gpui-fast-windows` 窗口图标使用），并由 `packaging/windows/apaste.iss` 嵌入安装器。
- `assets/icon-macos.png`（1024×1024，图稿在透明画布内缩进到 824/1024）：macOS `.app` 图标。

修改 `assets/app-icon.svg` 后需重新生成 `assets/icon.png`、`assets/icon-macos.png` 与 `assets/icon.ico`：

```bash
rsvg-convert -w 1024 -h 1024 assets/app-icon.svg -o assets/icon.png
rsvg-convert -w 2048 -h 2048 assets/app-icon.svg \
  | magick png:- -crop 1792x1792+128+128 +repage -resize 824x824 \
      -background none -gravity center -extent 1024x1024 assets/icon-macos.png
```

- 裁剪参数 `1792x1792+128+128` 对应 SVG 中圆角方块占 128 单位画布的 8–120 范围；改动 SVG 外框尺寸时需同步调整。
- 系统托盘图标、Windows 可执行文件/任务栏/窗口图标与安装包图标统一源自 `assets/icon.png`。

---

## 4. 编写 Rust 与 TSX 测试

### 4.1 Rust 引擎测试

- 单元测试优先放在各子模块（`db`、`media`、`classifier`、`stack`、`platform`）的 `#[cfg(test)] mod tests` 中。
- 涉及 SQLite 与媒体文件读写的测试应使用临时目录（如 `tempfile::tempdir()`），确保测试之间完全隔离且不依赖宿主系统真实剪贴板状态。
- 平台隐私过滤与分类器逻辑应提炼为可跨平台单测的纯函数，这样在 macOS / Linux 上也能覆盖大部分业务分支测试。

### 4.2 TSX / 应用测试

- 在 `App.test.tsx` 及对应模块测试中，聚焦验证 `src/store/` 状态动作、搜索过滤、Pinboard 切换、Paste Stack 入队/出队流程以及核心 UI 交互。
- 确保测试断言清晰确定，禁止为绕过失败而放宽或跳过断言。

---

## 5. 新增 NSH UI 组件规范

在为 aPaste 添加新的界面元素时，请遵循以下步骤：

1. **先沉淀基础原语到 `src/ui/`**：
   - 检查所需控件是否已由 `nsh/base` 提供（如 `Button`、`Input`、`Popover`、`Tooltip`、`Switch`、`Tabs`、`Sheet` 等）。
   - 在 `src/ui/` 中完成无障碍包装与统一样式变体，再向业务层导出。
2. **严格遵守语义化主题 Token**：
   - 使用 `bg-surface`、`text-foreground`、`bg-primary`、`token(...)` 等语义令牌，自动适配浅色与深色模式；不要在 UI 壳体中硬编码颜色值或 Tailwind 调色板类名。
3. **遵循 Solid 风格响应式规则**：
   - 组件函数只运行一次；通过 `props.xxx` 直接读取属性，不要解构响应式 `props`。
   - 保持动态文本、样式类与条件渲染在信号访问器闭包中求值。
4. **运行全量检查**：
   - 完成后运行 `nsh check` 与 `nsh test`，确认类型生成与测试全部通过。
