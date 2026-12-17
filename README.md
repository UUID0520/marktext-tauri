<p align="center">
  <img src="docs/assets/logo-small.png" alt="MyMark" width="108" height="108" />
</p>

<h1 align="center">MyMark</h1>

<p align="center">
  <strong>轻量、高速的桌面端所见即所得 Markdown 编辑器</strong><br />
  基于 <strong>Tauri 2 + Rust + Vue 3 + Vite 8 + Muya</strong> 原生重构，在保留完整 MarkText 编辑体验的同时实现亚秒级冷启动、更小安装包与更低内存占用。
</p>

<p align="center">
  <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2.x-24C8DB?logo=tauri&logoColor=white" />
  <img alt="Rust" src="https://img.shields.io/badge/Rust-Backend-DEA584?logo=rust&logoColor=white" />
  <img alt="Vue 3" src="https://img.shields.io/badge/Vue-3.5-4FC08D?logo=vuedotjs&logoColor=white" />
  <img alt="TypeScript" src="https://img.shields.io/badge/TypeScript-6.0-3178C6?logo=typescript&logoColor=white" />
  <img alt="License" src="https://img.shields.io/badge/License-MIT-green" />
</p>

---

## 核心特性

- **实时所见即所得编辑（WYSIWYG）**：基于 `@muyajs/core`（OT + Snabbdom），完整支持 CommonMark、GitHub Flavored Markdown（GFM）、表格、任务列表、脚注、GitHub Alerts、YAML Front Matter。
- **数学公式与图表**：内置 KaTeX 数学公式，以及按需懒加载的 Mermaid、Flowchart、Sequence、Vega-Lite、PlantUML 图表渲染。
- **多模式写作**：支持所见即所得模式、源码模式（CodeMirror 懒加载）、阅读只读模式、专注模式（Focus）与打字机模式（Typewriter）。
- **工作区与高速检索**：支持多根目录侧边栏文件树、批量扫描、文件监听自动重载（带基准哈希防冲突）、内置 Ripgrep 全文搜索与结果行跳转、快捷命令面板（Quick Open / Command Palette）。
- **本地图片与剪贴板**：支持相对路径及含 `#`/`%`/空格路径图片通过 `mtasset://` 协议安全加载、原生 Win32 剪贴板图片/富文本粘贴、拖拽图片保存及图床上传。
- **导入与导出**：支持导出带样式的 HTML、基于 WebView2 原生 `PrintToPdf` 导出自定义页边距/页眉页脚的 PDF、打印预览，以及通过 Pandoc 导入/导出多种文档格式。
- **双语界面与主题**：内置 **简体中文（`zh-CN`）** 与 **英文（`en`）** 双语支持，随系统语言自动识别；提供亮色/暗色及多款精选主题按需懒加载。
- **本地优先**：已关闭自动更新检查与远程版本探测，专注本地安全流畅写作。

## Tauri 2 性能与架构优势

相比原 Electron 架构，MyMark 完成了全面原生 Tauri 2 重构：

| 维度               | 优化措施                                                                                                                                                                                                                                       |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **启动速度**       | Rust 启动阶段一次性注入 `__MARKTEXT_TAURI_BOOT__` 初始状态（偏好、语言译文、快捷键、窗口态），合并启动落盘；前端路由、CodeMirror、弹窗组件、64 份主题 CSS、导出字体全部懒加载，Element Plus 按需引入。实测 Windows Release 冷启动约 **0.8s**。 |
| **安装包体积**     | Rust Release 开启 Thin LTO + `strip`，关闭发布版 DevTools，精简静态资源与双语包；Windows NSIS 安装包约 **11.5 MiB**。                                                                                                                          |
| **文件与图片 I/O** | 二进制文件读写、剪贴板图像与 PlantUML 获取采用原生 Tauri `ipc::Response/Request` 零拷贝字节传输；移除阻塞主线程的同步 XHR；目录树采用批量快照事件；同目录多标签共享单个文件监听器。                                                            |
| **安全性**         | `mtasset://` 自定义协议采用异步 I/O + `ETag/304` 缓存，并强制路径规范化、媒体/字体扩展名白名单与 64 MiB 体积上限，拒绝读取 `.env` 等非媒体敏感文件。                                                                                           |

## 目录结构

```text
.
├── package.json                 # Monorepo 根脚本与 lint/format 工具链
├── pnpm-workspace.yaml          # pnpm 工作区配置
├── scripts/                     # 国际化校验、postinstall 与许可证脚本
├── docs/                        # 文档与展示素材
└── packages/
    ├── desktop/                 # MyMark 桌面端（package: mymark）
    │   ├── src/
    │   │   ├── common/          # 通用路径、快捷键、i18n 辅助工具
    │   │   ├── shared/          # 前后端共享 IPC 与偏好类型定义
    │   │   └── renderer/        # Vue 3 + Pinia 渲染层（含原生 src/platform/ 桥接）
    │   ├── src-tauri/           # Rust / Tauri 2 原生后端（文件 I/O、菜单、监听、搜索、导出等）
    │   ├── static/              # 偏好默认值与中/英文 locale JSON（编译期嵌入 Rust）
    │   ├── build/icons/         # 应用图标（PNG / ICO / ICNS）
    │   └── test/                # Vitest 单元测试与 Playwright WebView2 真机 E2E 测试
    └── muya/                    # @muyajs/core TypeScript Markdown 编辑引擎
```

## 环境要求

- **Node.js** >= 22.12.0
- **pnpm** >= 10（推荐 `10.33.4`）
- **Rust** 工具链（`cargo` / `rustc`）与平台对应的 Tauri 2 构建依赖（Windows 需 MSVC Build Tools + WebView2 Runtime）
- **Pandoc**（可选，用于 `.docx` / `.html` / `.epub` / `.tex` 等格式的导入与导出）

## 开发与构建

在仓库根目录执行：

```bash
# 安装依赖（自动校验中英文词条并生成 @muyajs/core 类型定义）
pnpm install

# 启动开发环境（Vite HMR + Tauri Rust 后端热重载）
pnpm run dev

# 仅构建前端资源
pnpm run build

# 构建 Windows Release 可执行文件与 NSIS 安装包
pnpm run build:win

# 构建其他平台安装包
pnpm run build:mac
pnpm run build:linux
```

Windows Release 产物路径：

- 独立可执行文件：`packages/desktop/src-tauri/target/x86_64-pc-windows-msvc/release/MyMark.exe`
- NSIS 安装程序：`packages/desktop/src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/MyMark_0.25.0-dev_x64-setup.exe`

## 测试与检查

```bash
# 静态检查与类型校验
pnpm run lint
pnpm run typecheck
pnpm run minify-locales

# 前端单元测试（Vitest）
pnpm run test:unit

# Rust 后端测试
cd packages/desktop/src-tauri && cargo test

# 真机端到端测试（Playwright + WebView2 CDP，需先构建 MyMark.exe）
pnpm run test:e2e
```

## 开源协议

本项目基于 [MIT License](LICENSE) 开源，核心编辑引擎与基础设计源自开源项目 MarkText，特此致谢。
