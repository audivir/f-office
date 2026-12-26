---
slug: "cli"
title: "CLI 參考"
description: "F-Office CLI 完整指南：涵蓋指令、區塊位址、輸出格式、設定與結束代碼。"
section: "參考"
order: 2
---

`foffice` 是 F-Office 的命令列工具。它能建立新的 Word (`.docx`) 檔案，讀取與編輯既有檔案，把檔案轉換為 PDF 或 PNG，並逐頁比較兩個檔案。它還能檢查檔案結構、在瀏覽器中提供本機預覽，而 `foffice mcp` 會把它當作供程式開發代理使用的 MCP 伺服器來執行。相同的輸入一定得到相同的輸出，因此可以用在指令碼與 CI 中。

本頁列出所有指令並附上範例，接著說明區塊位址與輸出格式，最後列出結束代碼。區塊位址是 `p12` 或 `t2/r4/c1` 這類名稱，指向文件中的一個段落、表格、列或儲存格。

## 指令

| 指令 | 用途 |
| --- | --- |
| `foffice new <file>` | 建立有效的空白 `.docx` 文件（`--page letter` 或 `a4`） |
| `foffice read <file>` | 印出段落與表格及其區塊位址（`--at <addr>`） |
| `foffice edit <file>` | 精準套用 JSON 編輯清單，同時完整保留未修改的封裝 XML |
| `foffice convert <file>` | 將頁面匯出為 PDF（`--to pdf`）或 PNG（`--to png --dpi 144 --pages 1-3`） |
| `foffice diff <a> <b>` | 渲染兩個檔案並回報發生變動的精確頁面區域 |
| `foffice check <file>` | 驗證 OOXML 結構描述、關聯與封裝完整性 |
| `foffice config` | 顯示目前生效的排版、印表機、時區與字型設定 |
| `foffice serve` | 為磁碟上的文件啟動本機 F-Office Docs 瀏覽器預覽服務 |
| `foffice mcp` | 透過 stdio 將 `foffice` 指令公開為 Model Context Protocol 工具 |
| `foffice skill` | 印出或安裝供 AI 程式開發代理使用的 F-Office 技能指南 |
| `foffice update` | 檢查或安裝最新發佈的 CLI 版本 |

## 常用範例

```sh
# 將整份文件轉換為 PDF
foffice convert report.docx --to pdf --outdir out

# 將第 2 至第 4 頁渲染為 144 DPI 的 PNG 影像
foffice convert report.docx --to png --pages 2-4 --dpi 144 --outdir out

# 僅以 JSON 格式檢查第二個表格
foffice read report.docx --at t2 --format json

# 以視覺方式比對兩個版本，若有任何頁面不同則回傳結束代碼 1
foffice diff v1.docx v2.docx --outdir diff-out

# 在單次執行中覆寫某項排版設定值
foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
```

## 區塊位址

文件本文中的每個段落、表格、列與儲存格皆具備從 1 開始起算的位址：

```text
p12                  本文中的第 12 個段落
t2                   本文中的第 2 個表格
t2/r4/c1             第 2 個表格中第 4 列第 1 欄的儲存格
t2/r4/c1/p1          該儲存格內的第 1 個段落
t2/r4/c1/t1/r1/c1/p1 儲存格內巢狀表格中的段落
```

語法規則：

```text
block = "p" N | "t" N ["/r" N ["/c" N ["/" block]]]
```

所有旗標（例如 `--pages 1-3`）與輸出結果中的頁碼同樣從 1 開始起算。

## 輸出格式（`--format`）

資料一律輸出至 `stdout`；提示、警告與錯誤訊息則寫入 `stderr`。

| 模式 | 行為 |
| --- | --- |
| `human` | 易於閱讀的文字行；於互動式終端機中預設使用 |
| `agent` | 附帶標題列、不截斷的 Tab 分隔值；當偵測到代理環境變數（如 `CLAUDECODE`、`CODEX_SANDBOX`、`CURSOR_AGENT`、`GEMINI_CLI`、`AI_AGENT` 等）時自動選用 |
| `json` | 於 `stdout` 輸出單一 JSON 值，並於 `stderr` 輸出 JSON 行格式的警告與錯誤 |
| `quiet` | 僅輸出位址或寫入的檔案路徑，每行一筆，不顯示警告 |

## 結束代碼

| 代碼 | 含義 |
| --- | --- |
| `0` | 執行成功 |
| `1` | `diff` 偵測到變更、新增或移除的頁面，或 `check` 回報錯誤 |
| `2` | CLI 用法、旗標、頁碼範圍或位址無效 |
| `3` | 無法讀取輸入檔案 |
| `4` | 輸入並非有效的 `.docx` 封裝，或無法完成排版 |
| `5` | 在未內建開源字型的建置版本中找不到任何字型 |
| `6` | 無法讀取 `--fonts` 指定的資料夾 |
| `7` | 輸出檔案已存在且未傳入 `--overwrite` |
| `8` | 無法寫入輸出檔案或資料夾 |
| `9` | `--pages` 指定的頁碼超出文件總頁數 |
| `10` | `--at` 指定的區塊位址不存在於文件中 |
| `11` | PDF 或 PNG 渲染失敗 |
| `12` | 排版設定檔或字型環境載入失敗 |
| `13` | 編輯清單並非有效的 JSON，或包含無效操作 |
| `14` | 無法套用編輯，或產出的文件無法開啟 |
| `15` | 超出安全上限（例如 `--dpi` 高於 600） |
| `16` | 請求的路徑超出 `--allow` 允許的資料夾範圍 |
| `17` | 網路請求或版本下載失敗 |
