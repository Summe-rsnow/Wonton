<div align="center">

<img src="assets/logo.svg" alt="Wonton Logo" width="104" />

# Wonton

**专为 Antigravity 打造的进程级独立代理与多账号额度管理工具**

基于 **Rust + [NSH](https://github.com/longbridge/nsh) `0.11.0` + [Bento](https://github.com/Summe-rsnow/Bento) `v2.2.0`** 构建，纯原生渲染，无 JavaScript 运行时开销。

<p>
  <a href="https://github.com/Summe-rsnow/Wonton/releases"><img src="https://img.shields.io/github/v/release/Summe-rsnow/Wonton?style=flat-square&label=Release&color=1a73e8" alt="Latest Release" /></a>
  <img src="https://img.shields.io/badge/Rust-2024-orange?style=flat-square&logo=rust" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/NSH-0.11.0-6366f1?style=flat-square" alt="NSH 0.11.0" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2B-0ea5e9?style=flat-square" alt="Platform Windows 10+" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-146c2e?style=flat-square" alt="License Apache-2.0" /></a>
</p>

<p>
  <a href="https://github.com/Summe-rsnow/Wonton/releases">下载 Release</a> ·
  <a href="#-界面预览">界面预览</a> ·
  <a href="https://github.com/Summe-rsnow/Bento#-家族工具集">Bento 家族工具集</a>
</p>

</div>

---

## 📸 界面预览

> 截图中的邮箱与示例数据均已脱敏处理。

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/main-light.png" alt="Wonton 浅色模式主界面" />
      <br />
      <sub><b>浅色模式</b></sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/main-dark.png" alt="Wonton 深色模式主界面" />
      <br />
      <sub><b>深色模式</b></sub>
    </td>
  </tr>
</table>

<div align="center">
  <img src="docs/screenshots/about-dialog.png" alt="Wonton 关于与检查更新弹窗" width="76%" />
</div>

---

## ✨ 核心特性

- **进程级独立代理**：无需修改系统代理或启用 TUN，启动 Antigravity 经典版、IDE 或 CLI (`agy`) 时自动向子进程树注入独立 HTTP 代理并绕过本地回环；支持一键测速与直连切换。
- **多账号额度监控**：实时展示订阅等级与各模型池的 5 小时 / 周剩余额度与重置倒计时，支持拖拽排序与「上次使用」高亮标记。
- **灵活导入导出**：支持 Google OAuth 网页授权、手动 Token / JSON 批量导入、原生保存对话框备份导出（`file_dialog().save_file()`）、Windows 本机 `state.vscdb` 一键提取，以及选中项局部刷新与批量删除。
- **多端切换启动（兼容统一会话客户端）**：支持为经典版 / IDE / CLI 独立配置附加启动参数，一键刷新凭证并写入匹配的 `gemini:antigravity` 槽位（自动清理 `gemini:antigravity-unified` 与 `~/.gemini/antigravity-unified-session` 避免 55 分钟续期出现 `unauthorized_client`），同时注入 `.gemini` 与 `state.vscdb`。
- **原生桌面体验**：贴边虚拟列表、浅色 / 深色 / 跟随系统主题、静默开机自启、系统托盘常驻、窗口位置记忆、搜索筛选（`Ctrl+F`）、可视化快捷键录制与解绑（`Ctrl+,`）、鼠标侧键导航及 GitHub Releases 更新检测。

---

## 🚀 快速开始

### 下载安装

前往 [GitHub Releases](https://github.com/Summe-rsnow/Wonton/releases) 下载 Windows 安装包（`.exe`）或便携包（`.zip`）。

### 从源码运行

需要 [Rust](https://www.rust-lang.org/tools/install)（Edition 2024）与 [NSH CLI](https://nsh.dev/docs/installation)：

```bash
nsh run                        # 运行开发版
nsh check && nsh test          # 检查与测试
nsh package --target windows   # 打包 Windows 发行版
```

---

## ⚠️ 说明

- 本地令牌与代理配置采用 `AES-256-GCM` 加密持久化，仍请妥善保管本机数据目录。
- 额度查询依赖 Google Cloud Code 内部接口，上游变更可能影响展示；客户端注入与 `state.vscdb` 读取当前主要面向 Windows。

## 📄 开源协议

[Apache License 2.0](LICENSE) · 属于 [Bento 家族工具集](https://github.com/Summe-rsnow/Bento#-家族工具集)
