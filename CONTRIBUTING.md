# 贡献指南

提交前请先阅读 [项目规则](AGENTS.md)，并确认本地检查全部通过：

```sh
pnpm install --frozen-lockfile
pnpm check:compliance
pnpm check:privacy
pnpm typecheck
pnpm lint:rust
pnpm test
pnpm build
```

- **测试隔离**：测试必须使用临时目录、保留域名（如 `user@example.com`）、合成凭据与模拟 `agy` 脚本，不得访问真实 `~/.t3` 或 `~/.gemini`。
- **脱敏要求**：提交 Issue 或 PR 时请附上版本、系统环境与最小复现步骤，先去除邮箱、Token、代理认证信息与本机路径。安全漏洞请按 [安全报告](SECURITY.md) 私下提交。
