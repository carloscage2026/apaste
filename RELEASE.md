# 发布与自动更新治理（Release & Update Governance）

本文档定义 **aPaste** 的版本控制、提交规范、发布通道、自动更新签名架构、发版流程与应急回滚方案。

---

## 1. 版本规范（Versioning）

aPaste 严格遵循 **SemVer 2.0.0**（`MAJOR.MINOR.PATCH[-PRERELEASE]`）：

- `MAJOR`：不兼容的数据结构破坏性变更或架构级重构。
- `MINOR`：向下兼容的功能新增或重要体验升级。
- `PATCH`：向下兼容的问题修复、性能优化与安全补丁。
- `PRERELEASE`：预发布标识，如 `0.2.0-beta.1`、`0.2.0-rc.1`。

应用内更新器按 SemVer 优先级比较版本号：预发布标识中的纯数字段按数值比较（`beta.10` 高于 `beta.9`），构建元数据（`+...`）不参与比较，格式无效的版本号会报错。

### 版本号唯一来源

版本号只写在根目录 `Cargo.toml` 的 `[workspace.package].version`，三个 crate 通过 `version.workspace = true` 继承，`Cargo.lock` 随之更新。应用用编译进去的这个版本号判断有没有更新，所以 **tag 必须与它完全一致**（不含前缀 `v`）。发布工作流在构建前比较两者，不一致就直接失败，否则应用升级后仍会报告旧版本号，反复提示同一个更新。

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
- `chore:` 杂项维护（如 `chore(release): prepare v0.2.0`）

### CHANGELOG.md（Keep a Changelog）

所有面向用户的可见变更须持续记录在 [CHANGELOG.md](CHANGELOG.md) 的 `[Unreleased]` 小节中。发版时将 `[Unreleased]` 整理迁移至对应版本号与日期下（`## [X.Y.Z] - YYYY-MM-DD`），并保留空的 `[Unreleased]` 供后续迭代使用。

发布工作流会取 `## [X.Y.Z]` 这一段，同时作为 GitHub Release 说明和签名清单里的更新说明（应用内更新页显示）。**打标签前必须先写好这一段**，否则 Release 说明只是一句占位文字，工作流会给出警告。

---

## 3. 发布通道（Release Channels）

| 通道 | Git Tag 格式 | GitHub Release 属性 | 目标受众 |
| --- | --- | --- | --- |
| `stable` | `vX.Y.Z`（如 `v0.2.0`） | 正式发布（`prerelease: false`） | 所有生产用户；`releases/latest/download/latest.json` 默认指向此通道 |
| `beta` | `vX.Y.Z-beta.N` / `vX.Y.Z-rc.N` | 预发布（`prerelease: true`） | 尝鲜与回归测试用户；不会覆盖稳定版 `latest` 指针 |

应用内「更新通道」设置决定读取哪个清单：

- **稳定版**：`https://github.com/carloscage2026/apaste/releases/latest/download/latest.json`。GitHub 的 `latest` 只指向最新的**正式** Release，会跳过预发布。
- **测试版**：固定地址 `https://github.com/carloscage2026/apaste/releases/download/beta-channel/latest.json`。

`beta-channel` 是一个**滚动 Release**（预发布，非 latest），只存放最新的 `latest.json` 与 `latest.json.sig`，不存放安装包；清单里的安装包 URL 是指向对应版本化 Release 的绝对地址。发布工作流在**每次**打标签发布时都会覆盖它，包括正式版：测试版用户只查询这个清单，正式版也必须写入，他们才能升级到它。

这两个地址和下面的公钥都编译进客户端，**已安装的旧版本无法通过更新获得改动**。

---

## 4. 自动更新架构

### 4.1 Ed25519 签名密钥

更新清单用 Ed25519 签名，客户端用内置公钥验证，防止中间人篡改或未授权覆盖。

- **公钥**有两处，必须一致：`keys/update.pub`，和 `crates/apaste-core/src/updater.rs` 里的 `UPDATE_PUBLIC_KEY_B64`。单元测试会检查两者相同，换密钥时只改一处会直接测试失败。
- **私钥**是 32 字节种子的 base64。**严禁提交到 Git**（`keys/*.secret` 已被忽略）。它只保存在 GitHub Actions 仓库密钥 **`NSH_UPDATE_SECRET_KEY`** 中（名字沿用早期工具链，没有改），并另行做好离线加密备份。
- **检查某个密钥是否对应内置公钥**：

  ```bash
  NSH_UPDATE_SECRET_KEY=<种子> cargo run -p apaste-core --bin apaste-manifest -- pubkey
  ```

- **生成新密钥对**（仅首次初始化或密钥轮换时，在可信环境执行；它不会覆盖已有文件）：

  ```bash
  cargo run -p apaste-core --bin apaste-manifest -- keygen --out keys/new
  ```

  然后把 `keys/new.pub` 的内容写入 `keys/update.pub` 和 `UPDATE_PUBLIC_KEY_B64`，把 `keys/new.secret` 的内容写入 GitHub 密钥，并删除本地的 `.secret` 文件。轮换之后，内置旧公钥的已发布版本验证不了新清单，用户需要手动安装一次新版本，所以轮换要尽早做。

### 4.2 发布产物

`.github/workflows/release.yml` 在 `windows-latest` 上构建，产出：

| 文件 | 用途 |
| --- | --- |
| `aPaste-<ver>-windows-x86_64-setup.exe` | Inno Setup 安装器，首次安装用 |
| `aPaste-<ver>-windows-x86_64.zip` | 只含 `aPaste.exe`，便携版，同时是自动更新的更新包 |
| `latest.json` | 更新清单 |
| `latest.json.sig` | 清单的 Ed25519 分离签名 |

macOS 与 Linux 暂无发布构建。

### 4.3 签名更新清单

清单由发布工作流调用 `apaste-manifest sign`（源码 `crates/apaste-core/src/bin/apaste-manifest.rs`）生成：

```json
{
  "version": "0.2.0-beta.2",
  "notes": "<CHANGELOG.md 里对应版本的段落>",
  "pub_date": "2026-12-11T03:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "url": "https://github.com/carloscage2026/apaste/releases/download/v0.2.0-beta.2/aPaste-0.2.0-beta.2-windows-x86_64.zip",
      "sha256": "<更新包的 SHA-256>",
      "size": 13498454
    }
  }
}
```

`latest.json.sig` 是对 `latest.json` **原始字节**的 Ed25519 签名（base64），客户端对下载到的字节原样验证，所以不能在发布后改动、重新格式化这个文件。

签名工具有三道保护：

1. **拒绝不匹配的密钥**：种子对应的公钥必须等于应用内置的公钥，否则不签，因为这样签出的清单所有客户端都会拒绝。
2. **签完立即验证**：用客户端同一个函数验证刚写出的文件。
3. **下载地址必须是 https**，且清单里必须带 SHA-256。

发布工作流在发布后还会从公网地址取回清单，按客户端的方式验证签名，并确认更新包能下载、大小一致（`apaste-manifest verify`）。

### 4.4 客户端如何更新（仅 Windows）

1. **检查**：启动 30 秒后，之后每 6 小时一次；设置里「自动下载更新」默认开启，关闭后只在手动点「检查更新」时联网。清单必须由内置公钥签名，版本号按 SemVer 比较，只有更高的版本才会提示。
2. **下载**：只接受 https 地址，并且清单必须带 SHA-256。先写入 `<文件>.part`，校验哈希和大小通过后才改名，所以不会留下半截的更新包。
3. **暂存**：下载完成后，立刻把压缩包里的 `aPaste.exe`（只取这一项）解压到 `aPaste.exe.new`，并检查它是 Windows 可执行文件。这一步放在下载阶段，是因为退出时 gpui 只给 200 ms，写 37 MB 的文件做不完。
4. **安装**：只有两次改名。运行中的 exe 不能覆盖，但可以改名，所以先把 `aPaste.exe` 改名为 `aPaste.exe.old`，再把 `.new` 改名为 `aPaste.exe`，第二步失败会把旧文件改回来。时机有两种：
   - 设置里点「安装并重启」：改名后调用 gpui 的 `restart()`，它会等当前进程退出再启动新 exe。必须这样，新进程若先于旧进程启动，会被单实例锁挡住而无声退出。
   - 从托盘「退出」时（自动更新开启，或点了「退出时安装」）。
5. **清理**：下次启动时删除 `aPaste.exe.old`、残留的 `.new`，以及不比当前版本更新的下载。

不会自动更新的情况：安装目录不可写（例如装在 `Program Files`），此时「下载更新」按钮改为打开 Release 页面；macOS 和 Linux。

### 4.5 本地端到端测试

改动更新器、清单格式或发布工作流之后，除了单元测试，要在 Windows 上实际走一遍：

1. 用 `apaste-manifest keygen` 生成一次性密钥，用 `apaste-manifest sign --allow-http --expect-pub <一次性公钥>` 给一个本地的 zip 签名，在 `127.0.0.1` 上用任意静态服务器提供。
2. 启动**调试版**的 `apaste.exe`，并设置环境变量：`APASTE_UPDATE_MANIFEST_URL`（本地清单地址）、`APASTE_UPDATE_PUBLIC_KEY`（一次性公钥）、`APASTE_UPDATE_CURRENT_VERSION`（假装自己是更旧的版本）、`APASTE_INSTANCE_NAME`（避开已安装的 aPaste 的单实例锁）、`APASTE_DATA_DIR`（隔离数据）。等它自己下载并暂存，然后从托盘退出，确认 exe 已被替换、旧的在 `.old`。
3. 再设置 `APASTE_E2E_RESTART_AFTER_STAGE=1`，确认「安装并重启」路径：旧进程自己退出，新进程启动并持有单实例锁。
4. 反向用例：被篡改的清单、由陌生密钥签名的清单都必须被拒绝，且不留下任何下载文件。

这些环境变量只在带调试断言的构建里存在，发布版的可执行文件里没有这些名字，因此无法把正式版指向别的更新源。

---

## 5. 发布步骤清单

### 发布前检查

- [ ] `main` 分支 CI（`windows-latest`、`macos-latest`）全部通过。
- [ ] Windows 实机冒烟测试通过（全局快捷键、剪贴板采集与隐私标记过滤、Direct Paste、托盘常驻与退出、升级覆盖）。
- [ ] 所有面向用户的变更已补充到 `CHANGELOG.md`。
- [ ] 改动过签名、打包或发布工作流之后，先做一次**干跑**：在 GitHub 的 Actions 页面选择 *Release* → *Run workflow*，或

  ```bash
  gh workflow run release.yml --ref main
  ```

  干跑会用真实密钥构建、打包并签名，不发布任何东西。

### 版本号与标签发布

1. 修改根目录 `Cargo.toml` 的 `[workspace.package].version` 为 `X.Y.Z`（或 `X.Y.Z-beta.N`），运行 `cargo check` 更新 `Cargo.lock`。
2. 在 `CHANGELOG.md` 中将 `[Unreleased]` 转换为 `## [X.Y.Z] - YYYY-MM-DD`，并补充空的 `[Unreleased]` 段。
3. 提交发布准备变更：

   ```bash
   git add Cargo.toml Cargo.lock CHANGELOG.md
   git commit -m "chore(release): prepare vX.Y.Z"
   git push origin main
   ```

4. 等 `main` 上的 CI 通过，再创建并推送带注释的标签，触发发布工作流：

   ```bash
   git tag -a vX.Y.Z -m "Release vX.Y.Z"
   git push origin vX.Y.Z
   ```

### 发布后验证

- [ ] `Release` 工作流全部成功，包括最后的 *Verify what clients will download* 步骤。
- [ ] Release 页面包含 `.zip`、`-setup.exe`、`latest.json`、`latest.json.sig`。
- [ ] 若为 `-beta` / `-rc` 标签，核对 Release 已被标记为 **Pre-release**，并且没有抢走 `Latest` 标记。
- [ ] `beta-channel` Release 中的 `latest.json` 的 `version` 已更新为本次版本。
- [ ] 在装着上一个版本的客户端上检查更新，确认能发现并安装本次版本。

---

## 6. 回滚流程（Rollback Procedure）

当已发布版本出现严重崩溃、数据损坏或高危隐私缺陷时，按以下步骤快速止损：

1. **立即切断自动更新入口**：
   - 把问题版本对应的 Release 切换为 Draft 或 Pre-release（正式版需要这一步，否则 `releases/latest/download/latest.json` 会继续推送坏版本）。
   - 把 `beta-channel` 的 `latest.json` 与 `latest.json.sig` 换回上一个好版本的那一对：

     ```bash
     gh release download vX.Y.(Z-1) --pattern "latest.json*" --dir rollback
     gh release upload beta-channel rollback/latest.json rollback/latest.json.sig --clobber
     ```

     已经升级到坏版本的用户不会被降级，客户端只提示更高的版本。
2. **禁止复用坏版本号**：严禁删除旧 tag 后用同一个 `vX.Y.Z` 重新发布（客户端与 CDN 可能已缓存该版本号或文件摘要）。
3. **快速发布递增版本（Forward Rollback）**：从最后一个已知稳定的提交拉出修复分支或 `git revert` 引入回归的提交，按正常流程升级版本号至 `X.Y.(Z+1)`（或下一个 `-beta.N`）并推送新标签，已升级的客户端会自动更新到修复版本。
4. **密钥泄露应急处理**：若怀疑 `NSH_UPDATE_SECRET_KEY` 泄露，立即撤回异常 Release，按 4.1 生成新密钥对，更新 GitHub 密钥和客户端内置公钥，并发布安全补丁版本。内置旧公钥的版本无法自动升级，需要通知用户手动安装。
