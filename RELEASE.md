# 发布与自动更新治理（Release & Update Governance）

本文档定义 **aPaste** 的版本控制、提交规范、发布通道、自动更新签名架构、发版流程与应急回滚方案。

---

## 1. 版本规范（Versioning）

aPaste 严格遵循 **SemVer 2.0.0**（`MAJOR.MINOR.PATCH[-PRERELEASE]`）：

- `MAJOR`：不兼容的数据结构破坏性变更或架构级重构。
- `MINOR`：向下兼容的功能新增或重要体验升级。
- `PATCH`：向下兼容的问题修复、性能优化与安全补丁。
- `PRERELEASE`：预发布标识，如 `0.2.0-beta.1`、`0.2.0-rc.1`。

### 版本号强同步（Lockstep）

每次发版时，**必须同步修改并保持以下文件中的版本号完全一致**（不包含 tag 前缀 `v`）：

1. `nsh.json` 中的 `"version"` 字段
2. `ext/apaste-native/Cargo.toml` 中的 `package.version` 字段（以及对应更新后的 `Cargo.lock`）
3. `nsh.json` 中 `dependencies.apaste-native.version` 的版本要求（见下）

> **预发布版本与依赖版本要求**：`nsh check` 会校验 `ext/apaste-native` 的版本是否满足 `nsh.json` 中对它的版本要求。按 SemVer 规则，预发布版本（如 `0.1.2-beta.1`）只匹配**与自己同一个 `主.次.修`、且自带预发布标识**的要求，默认的 `*` 与 `>=0.1.0-0` 都不接受它，`nsh check` 会失败，发版工作流随之失败。因此 `dependencies.apaste-native.version` 要写成 `>=X.Y.Z-0`（`X.Y.Z` 为本次发布的 `主.次.修`）。它同时接受 `X.Y.Z-beta.N`、`X.Y.Z` 及更高版本，所以同一个 `主.次.修` 下的所有 beta 与正式版无需再改；**发布新的 `主.次.修` 时（例如从 `0.1.2` 到 `0.2.0-beta.1`）要同步改成 `>=0.2.0-0`**。

---

## 2. 提交与变更日志规范（Commits & Changelog）

### Conventional Commits

所有合入 `main` 分支的提交须遵循 [Conventional Commits](https://www.conventionalcommits.org/)：

- `feat:` 新功能（对应 `MINOR`）
- `fix:` 缺陷修复（对应 `PATCH`）
- `perf:` 性能优化
- `refactor:` 重构（无功能变化）
- `docs:` 文档更新
- `test:` 测试增补或修复
- `ci:` / `build:` CI/CD 与构建脚本变更
- `chore:` 杂项维护（如 `chore(release): prepare v0.1.0`）

### CHANGELOG.md（Keep a Changelog）

所有面向用户的可见变更须持续记录在 [CHANGELOG.md](CHANGELOG.md) 的 `[Unreleased]` 小节中。发版时将 `[Unreleased]` 整理迁移至对应版本号与日期下，并保留空的 `[Unreleased]` 供后续迭代使用。

---

## 3. 发布通道（Release Channels）

| 通道 | Git Tag 格式 | GitHub Release 属性 | 目标受众 |
| --- | --- | --- | --- |
| `stable` | `vX.Y.Z`（如 `v0.1.0`） | 正式发布（`prerelease: false`） | 所有生产用户；`releases/latest/download/latest.json` 默认指向此通道 |
| `beta` | `vX.Y.Z-beta.N` / `vX.Y.Z-rc.N` | 预发布（`prerelease: true`） | 尝鲜与回归测试用户；不会覆盖稳定版 `latest` 指针 |

**应用内测试版通道的清单托管**：`nsh.json` 的 `updater.github` 只读取最新**正式** Release 的 `latest.json`，会跳过 prerelease，所以 beta 版本不会出现在默认源里。应用内「测试版」通道（`checkForUpdate({ channel: "beta" })`）读取 `nsh.json` 中 `updater.channels.beta` 声明的固定地址：

```
https://github.com/carloscage2026/apaste/releases/download/beta-channel/latest.json
```

- `beta-channel` 是一个**滚动 Release**（prerelease，非 latest），只存放最新的 `latest.json` 与 `latest.json.sig`，不存放安装包。清单中的安装包 URL 是指向对应版本化 Release 的绝对地址。
- 发布工作流在**每次**打标签发布时都会覆盖它，包括正式版。通道之间不会回退，测试版用户只查询这个清单，所以正式版也必须写入，测试版用户才能升级到它。
- `channels` 打包进客户端的 `nsh.json`，**已安装的旧版本无法通过更新获得**。新增或改名通道后，用户需要手动安装一次新版本。

---

## 4. 内置自动更新架构（`nsh/updater`）

aPaste 基于 `nsh` 框架内置的 `nsh/updater` 模块实现安全的客户端自动更新。

### 4.1 Ed25519 签名密钥管理

更新清单与升级包均采用 Ed25519 非对称签名保护，防止中间人篡改或未授权覆盖：

1. **生成密钥对**（仅首次初始化或密钥轮换时在可信环境执行）：
   ```bash
   nsh keygen keys/update
   ```
   该命令将生成公钥文件（如 `keys/update.public`）与私钥文件 `keys/update.secret`。
2. **密钥托管原则**：
   - **公钥**：配置于 `nsh.json` 中随客户端发行，用于在本地校验 `latest.json.sig`。
   - **私钥（`.secret`）**：**严禁提交至 Git 仓库**。必须仅配置在 GitHub Actions 仓库密钥 **`NSH_UPDATE_SECRET_KEY`**（GitHub Secrets）中，并另行做好离线加密备份。

### 4.2 多平台打包产物

通过 `.github/workflows/release.yml` 执行 `nsh package`（当前 GitHub Actions 仅启用 **Windows** 构建矩阵，`macos-latest` 与 `ubuntu-latest` 已在工作流矩阵中以注释方式暂时禁用，需要时取消注释即可恢复）：

| 平台 | 打包命令 | 产出形式 | 说明 |
| --- | --- | --- | --- |
| Windows | `nsh package --target windows` | `aPaste-<ver>-windows-x86_64-setup.exe`（单文件安装器）+ `aPaste-<ver>-windows-x86_64.zip`（便携归档 / 自动更新包） | 需 Runner 安装 Inno Setup 6（`iscc.exe`）；安装器支持免管理员权限安装、覆盖升级与干净卸载。便携 `.zip` 解压后包含静态链接的 `aPaste.exe`（零 `.dll` 依赖）与同级 `nsh/` 运行时目录（含 `bundle.nshc` 与 `app.json`），**不可将裸 `aPaste.exe` 单独抽离分发或运行** |
| macOS | `nsh package --target macos` | `aPaste-<ver>-macos-<arch>.tar.gz` / `.zip`（内含 `.app`） | 包含完整原生二进制与前端资源 |
| Linux | `nsh package --target linux` | `aPaste-<ver>-linux-<arch>.tar.gz` | 基于 GTK4 运行环境构建 |

> **Windows 产物发布红线**：`.github/workflows/release.yml` 已通过按平台白名单与防线断言确保只发布版本化的 `aPaste-<ver>-windows-x86_64-setup.exe` 与 `aPaste-<ver>-windows-x86_64.zip`，自动过滤重复的 `aPaste.zip` 并拒绝上传目录内不可单独运行的裸 `aPaste.exe`。

### 4.3 生成签名更新清单（`latest.json` 与 `latest.json.sig`）

所有平台构建完成后，发布作业在统一收集产物目录执行 `nsh update-manifest`：

```bash
nsh update-manifest *.zip *.tar.gz \
  --notes RELEASE_NOTES.md \
  --key keys/update.secret \
  --base-url https://github.com/carloscage2026/apaste/releases/download/vX.Y.Z \
  -o dist
```

- **`latest.json`**：描述新版本号、发布说明、各 `<os>-<arch>` 目标产物的下载 URL、体积与校验和。
- **`latest.json.sig`**：使用 `keys/update.secret` 对清单生成的 Ed25519 分离签名文件。

> 若仓库尚未配置 `secrets.NSH_UPDATE_SECRET_KEY`，发布工作流仍会完成三端构建并上传 GitHub Release 产物，但会跳过 `latest.json` / `latest.json.sig` 生成步骤（并在日志中提示）。正式开启自动更新前务必补齐该 Secret。

### 4.4 应用内更新生命周期

客户端通过 `nsh/updater` 提供的四个核心接口协同完成无感或受控升级：

1. **`checkForUpdate()`**：请求发布源的 `latest.json` 并使用内置公钥校验 `latest.json.sig`，比对版本与当前通道策略。
2. **`downloadUpdate()`**：异步下载与当前平台/架构匹配的更新归档并校验完整性。
3. **`installAndRestart()`**：当用户在提示弹窗/设置页点击「立即更新并重启」时，执行替换并重启 aPaste。
4. **`installOnQuit()`**：对于已静默下载完成的更新包，支持延迟到用户主动退出应用时自动完成安装，避免打断当前剪贴与工作流。

---

## 5. 发布步骤清单（Release Checklist）

### 发布前检查

- [ ] `main` 分支 CI（当前启用 `windows-latest`）全部通过。
- [ ] Windows 实机冒烟测试通过（全局快捷键、剪贴板采集与隐私标记过滤、Direct Paste、托盘退出、升级覆盖）。
- [ ] 所有面向用户的变更已补充到 `CHANGELOG.md`。

### 版本号与标签发布

1. 同步更新 `nsh.json` 与 `ext/apaste-native/Cargo.toml` 中的版本号为 `X.Y.Z`（或 `X.Y.Z-beta.N`），并运行一次 `cargo check --manifest-path ext/apaste-native/Cargo.toml` 更新 `Cargo.lock`。
2. 在 `CHANGELOG.md` 中将 `[Unreleased]` 转换为 `## [X.Y.Z] - YYYY-MM-DD`，补充空 `[Unreleased]` 段。
3. 提交发布准备变更：
   ```bash
   git add nsh.json ext/apaste-native/Cargo.toml ext/apaste-native/Cargo.lock CHANGELOG.md
   git commit -m "chore(release): prepare vX.Y.Z"
   git push origin main
   ```
4. 创建并推送带注释的语义化标签，触发 `.github/workflows/release.yml`：
   ```bash
   git tag -a vX.Y.Z -m "Release vX.Y.Z"
   git push origin vX.Y.Z
   ```

### 发布后验证

- [ ] 确认 GitHub Actions `Release` 工作流三端构建、`update-manifest` 签名与 Release 创建全部成功。
- [ ] 确认 Release 页面包含 Windows（`aPaste-<ver>-windows-x86_64.zip`、`aPaste-<ver>-windows-x86_64-setup.exe`）以及 `latest.json`、`latest.json.sig`（若已重新启用 macOS / Linux 构建矩阵，则同步核对其 `.tar.gz` 归档）。
- [ ] 若为 `-beta` / `-rc` 标签，核对 GitHub Release 已被标记为 **Pre-release**。
- [ ] 核对 `beta-channel` Release 中的 `latest.json` 与 `latest.json.sig` 已更新为本次版本（`https://github.com/carloscage2026/apaste/releases/download/beta-channel/latest.json` 中的 `version` 字段）。
- [ ] 在已安装测试版的客户端选择「测试版」通道并检查更新，确认不再报 `the package declares no such channel`。
- [ ] 在旧版本客户端实测 `checkForUpdate()` -> `downloadUpdate()` -> `installAndRestart()` / `installOnQuit()` 完整链路。

---

## 6. 回滚流程（Rollback Procedure）

当已发布版本出现严重崩溃、数据损坏或高危隐私缺陷时，按以下步骤快速止损：

1. **立即切断自动更新入口**：
   - 在 GitHub Releases 中将问题版本切换为 Draft / Prerelease，或移除问题 Release 资产中的 `latest.json`（对于 `stable` 版本，防止 `releases/latest/download/latest.json` 继续向存量用户推送坏版本）。
2. **禁止复用坏版本号**：
   - 严禁删除旧 tag 后用同一个 `vX.Y.Z` 重新发布（客户端与 CDN 可能已缓存该版本号或文件摘要）。
3. **快速发布递增补丁版（Forward Rollback）**：
   - 从最后一个已知稳定的提交拉出修复分支或 `git revert` 引入回归的提交。
   - 按正常流程升级版本号至 **`vX.Y.(Z+1)`**（同步 `nsh.json` 与 `Cargo.toml`），推送新 tag 发布修复版本，使所有已升级的客户端通过 `nsh/updater` 自动平滑修复。
4. **密钥泄露应急处理**：
   - 若怀疑 `NSH_UPDATE_SECRET_KEY` 泄露，立即撤回异常 Release，使用 `nsh keygen` 生成新密钥对，更新 GitHub Secret 与客户端内置公钥并发布强制安全补丁版本。
