# 变更日志（Changelog）

本项目所有重要变更都将记录在此文件中。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本 2.0.0（SemVer）](https://semver.org/lang/zh-CN/)。

---

## [Unreleased]

目标初始版本：`0.1.0`

### 新增（Added）

- **项目工程与治理基线（M0）**：建立 `AGENTS.md` 开发与架构规范、`README.md`、`RELEASE.md` 发布与自动更新治理文档、`docs/architecture.md` 架构设计文档与 `docs/development.md` 开发指南。
- **CI/CD 自动化流水线**：新增 `.github/workflows/ci.yml`（覆盖 `windows-latest`、`macos-latest`、`ubuntu-latest` 的 Rust 与 NSH 检查/测试）及 `.github/workflows/release.yml`（三端打包、Inno Setup 安装器生成、Ed25519 更新清单签名与 GitHub Release 发布）。
- **核心应用与设计系统规划**：确立基于 `nsh.dev` + `nsh/base` 的应用设计系统（`src/ui/`）、单向信号状态管理（`src/store/`）、底部悬浮抽屉与横向卡片界面（`src/components/`、`src/windows/`）。
- **Rust 原生剪贴板引擎规划（`ext/apaste-native`）**：基于 SQLite + FTS5 全文索引、内容寻址媒体存储、内容分类器、Paste Stack 队列以及 Windows-first（含 macOS / Linux）平台剪贴板监听、隐私过滤与 Direct Paste 能力。
- **自动更新支持**：集成 `nsh/updater` 更新检查、下载与重启/退出安装流程规划。
