# 发布指南

项目采用 [MIT 许可证](LICENSE) 开源。发布前请确认以下校验全部通过，且提交作者使用公开或 GitHub noreply 邮箱：

```sh
pnpm install --frozen-lockfile
pnpm check:compliance
pnpm check:privacy
pnpm typecheck
pnpm lint:rust
pnpm test
pnpm build
```

## 桌面发布

- [Release 工作流](.github/workflows/release.yml) 固定使用同一提交的 tauri-kit 元数据与收尾工作流。手动触发默认只并行构建 Windows 和 macOS；推送 `v*` 标签，或手动指定已有标签并勾选 `publish_release`，才执行签名、溯源和发布。发布前同步 [发布配置](release.config.json) 中四处版本，确保标签指向本次提交；CI 不改写版本、不覆盖已有 Release。
- 将应用专属的 `TAURI_SIGNING_PRIVATE_KEY` 与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 配置在受保护的 `release` 环境。仓库只保存对应的 [公钥](src-tauri/update.key.pub)。两平台各两个安装包均须生成并验证 Minisign 签名，另附四个 `.sig`、`SHA256SUMS.txt` 与 `latest.json`。开启 Immutable Releases。
- 迁移时先发布保留旧平台键且带签名的兼容版本，再发布强制验签客户端，实测旧版及强制验签版的升级链路。签名缺失、文件名或版本不匹配时禁止回退为仅校验 SHA-256。

## macOS 桌面构建

- 目标环境为 **macOS 15+（Apple Silicon / `aarch64-apple-darwin`）**，构建脚本为 [`scripts/build-macos.sh`](scripts/build-macos.sh)。
- 本地打包（ad-hoc 签名）：`bash scripts/build-macos.sh --unsigned --dmg`（加 `--install` 可直接安装到 `/Applications`）。
- Developer ID 签名需同时设置 `APPLE_SIGN_ID`、`APPLE_CERT_P12_BASE64`、`APPLE_CERT_PASSWORD`；CI 导入证书，本地须已导入钥匙串。公证另需同时设置 `APPLE_ID`、`APPLE_APP_PASSWORD`、`APPLE_TEAM_ID`。两组各自全有或全无，公证依赖正式签名；应用和 DMG 分别签名、公证并装订票据。无 Apple 凭据时使用 `-unsigned` 文件名，仍要求 Minisign。

## Windows 桌面构建

- 目标环境为 **Windows 10/11 x64**，平台配置位于 [`src-tauri/tauri.windows.conf.json`](src-tauri/tauri.windows.conf.json)，同时生成 NSIS 与 MSI 安装包。
- 本地打包：在 Windows 主机执行 `pnpm build:windows`。NSIS 安装包用于普通用户安装和应用内更新，MSI 用于企业分发或手动安装。
