---
slug: "agents"
title: "開發代理、編輯與 MCP"
description: "透過 MCP 或 CLI 為 AI 程式開發代理提供具確定性的 Word 讀取、精準編輯與視覺驗證能力。"
section: "指南"
order: 3
---

Claude Code、Codex、Cursor、Gemini CLI 等程式開發代理可以透過 F-Office，在沒有安裝 Microsoft Word 的電腦上讀取與編輯 Word 文件。代理依位址讀取文件中的段落與表格，只修改它指定的區塊，然後繪製修改過的頁面來檢視。檔案中的其他內容，例如樣式與圖片，都維持原樣。代理透過 MCP 伺服器 `foffice mcp` 工作，或在 shell 中執行 `foffice` 指令。

本頁說明如何透過 MCP 連接代理或安裝代理技能指南，接著逐一說明常用編輯循環的四個步驟，並解釋為什麼使用位址比手動編輯檔案的 XML 更安全。

## 透過 MCP 連線

`foffice mcp` 透過 `stdin`/`stdout` 將 F-Office 的指令公開為 Model Context Protocol (MCP) 工具。請務必傳入 `--allow <DIR>`，將所有檔案讀寫操作限制於工作區沙盒之內：

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### 通用 MCP 用戶端 JSON 設定

```json
{
  "mcpServers": {
    "foffice": {
      "command": "foffice",
      "args": ["mcp", "--allow", "."]
    }
  }
}
```

### 安裝代理技能指南

針對直接在 Shell 中操作 `foffice` 的開發代理，也可以輸出內建的技能說明：

```sh
foffice skill
```

## 讀取 → 編輯 → 比對 → 渲染循環

開發代理搭配 F-Office 時，最有效率的工作流程分為四個具確定性的步驟：

1. **檢查結構（`read`）：** 使用 `--format agent` 或 `--format json` 取得區塊位址（`p1`、`p2`、`t1/r2/c3/p1`）。
2. **套用精準編輯（`edit`）：** 依據位址傳入定向修改的 JSON 清單。未觸及的段落、樣式、頁首、圖片與 XML 組件都會原封不動完整保留。
3. **檢查排版影響（`diff`）：** 將編輯後的 `.docx` 與原檔比對，確認哪些頁面發生位移或溢版。
4. **視覺檢視（`convert`）：** 將變動頁面渲染為 PNG（或在未指定輸出路徑時直接由 MCP `convert` 工具回傳影像），讓多模態代理親自檢視最終版面。

```sh
# 1. 讀取文件結構
foffice read proposal.docx --format json

# 2. 將結構化編輯套用至新檔案
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. 驗證哪些頁面發生變動
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. 渲染更新後的頁面以進行視覺檢視
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## 為什麼結構化位址至關重要

相較於手動改寫原始 OOXML XML（這往往會破壞關聯、樣式或編號），開發代理可以直接透過區塊位址（`t2/r4/c1/p1`）定位內容、以 `foffice check` 驗證輸出封裝，並在本機確認精確的視覺還原度。

每次呼叫皆會強制套用受控的記憶體與 XML 限制，且 `--allow DIR` 會拒絕任何超出沙盒範圍的路徑並回傳結束代碼 `16`。
