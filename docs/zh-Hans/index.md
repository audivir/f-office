---
slug: ""
title: "快速入门"
description: "在一分钟内安装 F-Office，并完成首个 Microsoft Word (.docx) 文档的转换、检查或编辑。"
section: "快速入门"
order: 1
---

F-Office 是一款免费开源的 Microsoft Word (`.docx`) 文档排版引擎。它可以编辑 Word 文件，并在与 Windows 版 Word 相同的位置换行和分页来绘制页面，所在的计算机上既不需要 Word，也不需要 Windows。它以命令行工具、面向编程代理的 MCP 服务器、Rust 库和浏览器软件包的形式提供，全部采用 MIT 许可证。

本页先安装命令行工具 `foffice`，然后用它处理第一个文档，大约需要一分钟。这些命令会新建一个空白文件，并列出其中的段落和表格。然后把文件转换为 PDF 和 PNG，并检查文件结构。下方的表格列出了使用 F-Office 的其他方式，并指向各自的指南。

## 安装 CLI

选择你的平台或包管理器：

### macOS 与 Linux

```sh
curl -LsSf https://f-office.org/install.sh | sh
```

### Windows (PowerShell)

```powershell
iex (irm https://f-office.org/install.ps1)
```

### Rust (`cargo-binstall` 或 `cargo`)

```sh
cargo binstall f-office-cli
# 或从源码构建：
cargo install f-office-cli
```

## 快速体验 60 秒

创建一个空白文档，读取其块地址，将其转换为 PDF 和 PNG，并校验结构：

```sh
# 1. 创建空白 .docx 文件
foffice new report.docx --page letter

# 2. 列出段落和表格及其地址 (p1, t1/r1/c1/p1, ...)
foffice read report.docx

# 3. 渲染为 PDF 或页面 PNG
foffice convert report.docx --to pdf --outdir out
foffice convert report.docx --to png --pages 1 --dpi 144 --outdir out

# 4. 校验 OOXML 结构与引用关系
foffice check report.docx
```

## 选择集成方式

| 使用方式 | 包 / 命令 | 适用场景 |
| --- | --- | --- |
| **CLI** | `foffice` | 将 `.docx` 转换为 PDF/PNG、脚本化编辑、视觉差异对比、CI 校验 |
| **编程代理 (MCP)** | `foffice mcp --allow .` | 为 Claude Code、Cursor 或 Codex 提供结构化的 Word 读取、编辑与渲染工具 |
| **Rust 库** | `cargo add f-office` | 直接在 Rust 服务中嵌入排版、PDF 导出和 DOCX 编辑能力 |
| **浏览器与 React** | `@f-office/docs-react`、`@f-office/core` | 使用 WebAssembly 在浏览器本地渲染 `.docx` 文件 |
| **功能矩阵** | [功能支持清单](https://f-office.org/dev/features) | 查看各项 Word 功能、图表、公式与文字脚本的精确支持情况 |

## 与 Microsoft Word 对比验证

想检查 F-Office 对特定 `.docx` 文件的渲染结果与 Windows 版 Microsoft Word 相比如何？将文件拖入 [Fidelity Check](https://f-office.org/check) 进行逐页、逐像素的并排对比，或在浏览器中使用 [F-Office Docs](https://f-office.org/docs) 进行本地渲染体验。
