# 变更日志（Changelog）

本项目所有重要变更都将记录在此文件中。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本 2.0.0（SemVer）](https://semver.org/lang/zh-CN/)。

---

## [Unreleased]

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
