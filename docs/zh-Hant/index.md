---
slug: ""
title: "快速開始"
description: "不到一分鐘即可安裝 F-Office，並完成第一份 Microsoft Word (.docx) 文件的轉換、檢查或編輯。"
section: "快速開始"
order: 1
---

F-Office 是一款免費開源的 Microsoft Word (`.docx`) 文件排版引擎。它能編輯 Word 檔案，並在與 Windows 版 Word 相同的位置換行與分頁來繪製頁面，所在的電腦既不需要 Word，也不需要 Windows。它以命令列工具、供程式開發代理使用的 MCP 伺服器、Rust 函式庫與瀏覽器套件的形式提供，全部採用 MIT 授權條款。

本頁會先安裝命令列工具 `foffice`，再用它處理第一份文件，大約需要一分鐘。這些指令會建立一個空白檔案，並列出其中的段落與表格。接著把檔案轉換為 PDF 與 PNG，並檢查檔案結構。下方的表格列出使用 F-Office 的其他方式，並指向各自的指南。

## 安裝 CLI

選擇你的作業平台或套件管理工具：

### macOS 與 Linux

```sh
curl -LsSf https://f-office.org/install.sh | sh
```

### Windows (PowerShell)

```powershell
iex (irm https://f-office.org/install.ps1)
```

### Rust（`cargo-binstall` 或 `cargo`）

```sh
cargo binstall f-office-cli
# 或從原始碼建置：
cargo install f-office-cli
```

## 快速上手 60 秒

建立一份空白文件、讀取其中的區塊位址、轉換為 PDF 與 PNG，並驗證結構完整性：

```sh
# 1. 建立空白 .docx 檔案
foffice new report.docx --page letter

# 2. 列出段落與表格及其位址 (p1, t1/r1/c1/p1, ...)
foffice read report.docx

# 3. 渲染為 PDF 或頁面 PNG
foffice convert report.docx --to pdf --outdir out
foffice convert report.docx --to png --pages 1 --dpi 144 --outdir out

# 4. 驗證 OOXML 結構與關聯參考
foffice check report.docx
```

## 選擇整合方式

| 使用方式 | 套件 / 指令 | 適用情境 |
| --- | --- | --- |
| **CLI** | `foffice` | 將 `.docx` 轉換為 PDF/PNG、腳本自動化編輯、視覺差異比對、CI 驗證 |
| **程式開發代理 (MCP)** | `foffice mcp --allow .` | 為 Claude Code、Cursor 或 Codex 提供結構化的 Word 讀取、編輯與渲染工具 |
| **Rust 函式庫** | `cargo add f-office` | 直接在 Rust 服務中嵌入排版、PDF 匯出與 DOCX 編輯功能 |
| **瀏覽器與 React** | `@f-office/docs-react`、`@f-office/core` | 透過 WebAssembly 在瀏覽器本機渲染 `.docx` 檔案 |
| **功能矩陣** | [功能支援總覽](https://f-office.org/dev/features) | 查詢各項 Word 功能、圖表、方程式與文字系統的確切支援狀態 |

## 與 Microsoft Word 比對驗證

想確認 F-Office 針對特定 `.docx` 檔案的渲染結果與 Windows 版 Microsoft Word 有何差異？可將檔案拖入 [Fidelity Check](https://f-office.org/check) 進行逐頁、逐像素的並排比對，或使用 [F-Office Docs](https://f-office.org/docs) 直接在瀏覽器本機體驗渲染效果。
