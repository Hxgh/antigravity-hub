# Antigravity Hub

本地 Antigravity 账号与代理管理工具，支持 **T3 Code** 多实例调度与官方 **`agy` CLI**。桌面端基于 Tauri、Rust 与 React 构建，预构建安装包支持 **macOS 15+（Apple Silicon）** 与 **Windows 10/11（x64）**，源码采用 [MIT 许可证](LICENSE)。

请仅导入你有权使用的账号，并遵守所用服务的条款。

## 核心功能

- **多方式接入与导入导出**：支持官方 `agy` 登录（带邮箱校验防误覆盖）、Refresh Token 自动识别，以及 **CLIProxyAPI (CPA) / Cockpit / Sub2API** 批量 JSON 导入（支持覆盖合并或跳过）与脱敏/完整导出。
- **按需查额与交互测活**：严格通过本机官方 `agy` CLI 隔离运行，**绝不逆向私有协议，绝不后台定时轮询**。支持手动查额、进入时按间隔自动查额、可调并发查额与模型同步，以及交互式单账号/批量测活与诊断详情。
- **代理管理与账号视图**：不内置代理内核；支持全局基础代理与单账号独立覆盖（继承全局 / 独立代理 / 直连）。提供卡片与表格双视图、多维度排序、多选批量操作、停用/恢复与锁定保护。
- **T3 Code 与 `agy` CLI 联动**：支持单账号配置（命名模板、配色、启用模型）与「一键应用到 T3 Code」（按目标启用数量、最低可用余量门槛与剩余最多/最早重置/剩余最少策略排序并支持锁定跳过）。写入前自动 `0600` 备份 `settings.json`，在 T3 Code「设置 → 智能体提供方」右上角刷新生效；同时支持一键切换本机 `agy` CLI 默认账号。
- **桌面托盘与内嵌 Web / PWA**：桌面端支持关闭窗口保留系统托盘；内嵌本地 / 局域网 Web 服务（默认 `0.0.0.0:2520`，可在「系统设置 → Web 访问」调整）。桌面宿主拥有内置授权，外部浏览器与移动设备通过「系统设置 → 授权设备」签发一设备一 Key（`ahd_...`）或 2 分钟一次性配对链接访问，并支持浏览器原生安装为 PWA。

## 下载与运行

从 [GitHub Releases](https://github.com/Hxgh/antigravity-hub/releases/latest) 下载对应平台安装包。macOS 使用 `*-macos-arm64*.dmg`，Windows 使用 `*_x64-setup.exe` 或 `*_x64_en-US.msi`。macOS 未签名包 `*-unsigned.*` 需在「系统设置 → 隐私与安全性」放行后打开，Windows NSIS 安装包默认安装到当前用户目录。

源码运行或本地打包需准备 **Node.js 24**、**pnpm 11.24.0**、**Rust >= 1.90**（含 [Tauri v2 依赖](https://v2.tauri.app/start/prerequisites/)）及本机官方 **`agy` CLI**：

```sh
pnpm install --frozen-lockfile
pnpm dev          # 启动桌面端开发模式
pnpm build:macos  # 打包 macOS 15+ (Apple Silicon) .app 与 .dmg
# Windows PowerShell
pnpm build:windows # 打包 Windows x64 NSIS 与 MSI 安装包
```

无头 HTTP 服务模式（默认监听 `0.0.0.0:2520`）：

```sh
pnpm build
cargo run --manifest-path src-tauri/Cargo.toml -- --serve --host 0.0.0.0 --port 2520
cargo run --manifest-path src-tauri/Cargo.toml -- --issue-device-key "Work Laptop"
```

提交或修改代码后运行完整校验：

```sh
pnpm check:compliance && pnpm check:privacy && pnpm typecheck && pnpm lint:rust && pnpm test
```

## 安全与同步边界

- **本地隔离与权限**：账号号池、设置、设备会话（`sessions.json`）与沙盒默认存于 `~/.t3-antigravity-manager/data`（目录 `0700`，配置与凭据原子写 `0600`）。
- **不修改宿主本体**：仅读写 `~/.t3/userdata/settings.json`、`client-settings.json`、`caches/` 与 `~/.gemini/antigravity-cli/antigravity-oauth-token`，不修改 T3 Code 或 `agy` 二进制本体。
- **Web 鉴权**：服务端仅存设备密钥与会话令牌的 SHA-256 摘要，浏览器使用 `HttpOnly` Cookie；局域网明文 HTTP 仅建议在可信网络中使用。

[贡献指南](CONTRIBUTING.md) · [安全报告](SECURITY.md) · [发布指南](RELEASING.md)
