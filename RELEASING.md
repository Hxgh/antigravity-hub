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

## macOS 桌面构建与自动发布

- 目标环境为 **macOS 15+（Apple Silicon / `aarch64-apple-darwin`）**，构建脚本为 [`scripts/build-macos.sh`](scripts/build-macos.sh)。
- 本地打包（未签名）：`bash scripts/build-macos.sh --unsigned --dmg`（加 `--install` 可直接安装到 `/Applications`）。
- 推送 `v*` 标签或手动触发 [Release 工作流](.github/workflows/release.yml) 后，CI 会自动执行隐私与合规门禁、构建 macOS `.dmg` 与 `.app.tar.gz`、生成 `SHA256SUMS.txt` 与 `latest.json` 并发布到 GitHub Releases（若配置了 Apple 签名与公证 secrets，则自动执行正式签名）。
