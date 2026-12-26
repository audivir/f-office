---
slug: "fonts"
title: "字型與開源字型"
description: "了解 F-Office 如何解析字型、運用 Compatifont 開源字型對齊 Microsoft Word 換行，以及回報缺少的字型。"
section: "指南"
order: 4
---

只有當 F-Office 量測出的每個字元寬度都與 Word 相同時，它才能在與 Word 相同的位置換行與分頁。Word 自己的字型，例如 Calibri、Cambria、Aptos、Arial 與 Times New Roman，只隨 Windows 與 Office 提供。當文件要求使用其中某種字型而電腦上沒有時，F-Office 會改用 [Compatifont](https://compatifont.com) 的字型。Compatifont 是一套採 SIL Open Font License 授權的免費開源字型，其中每種字型都讓每個字元的寬度與它所取代的 Word 字型一致。

本頁說明命令列工具尋找字型的順序，並列出 Compatifont 字型及其取代的 Word 字型。本頁也介紹 F-Office 在使用了與文件要求不同的字型時發出的警告，以及如何把字型提供給 Rust 函式庫與瀏覽器套件。

## CLI 中的字型載入順序

當 `foffice` 開啟文件時，會依照具確定性的優先順序載入字型：

1. **明確指定的資料夾（`--fonts <DIR>`）：** 優先權最高；會掃描子資料夾（不追蹤符號連結）。
2. **系統字型資料夾：** 若機器上已安裝 Microsoft Word 的字型，F-Office 會自動採用。
3. **文件內嵌字型：** 儲存於 `.docx` 內部（`fontTable.xml`）的去混淆 OpenType/TrueType 字型。
4. **內建 Compatifont 開源字型：** 當機器上缺少文件請求的 Word 字型家族時自動接手，完整維持與 Word 一致的字元寬度與換行位置。

```sh
# 優先提供自訂或已獲授權的企業字型
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## 內建的 Compatifont 開源字型

Compatifont 為最常見的 Microsoft Word 字型家族提供採 SIL OFL 授權且度量相容的替代字型：

| Word 字型 | 開源替代字型 | 說明 |
| --- | --- | --- |
| Calibri | Celeborn CF | 相同的字元寬度與換行 |
| Cambria / Cambria Math | Caladea CF / Cambria Math CF | 本文與 OMML 方程式度量 |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | 無襯線字型家族涵蓋 |
| Times New Roman | Tinos CF | 襯線本文度量 |
| Aptos / Aptos Display | Aptos-compatible CF | 現代 Office 預設佈景主題字型 |
| Courier New | Liberation Mono / Cousine CF | 等寬字元寬度對齊 |
| Georgia、Segoe UI、Comic Sans MS | Compatifont 開源替代字型 | 度量相容字型 |
| Symbol / Wingdings / Webdings | 開源符號替代字型 | 保留項目符號與符號步進寬度 |

## 字型替代警告

F-Office 絕不會在未通知的情況下靜默替換字型。每當文件請求的字型家族無法使用而備援至其他字型時，F-Office 都會於 `stderr`（CLI 中）或 `Warned.warnings`（Rust 函式庫與瀏覽器 API 中）發出 `font-substituted` 警告。

## 在 Rust 與瀏覽器應用程式中使用字型

- **Rust 函式庫（`f-office`）：** 核心 crate 不內建字型二進位檔。請依優先順序將你自己的字型資料夾或 Compatifont 字型檔案載入 `FontDatabase`。
- **瀏覽器（`@f-office/core` / `@f-office/docs`）：** 瀏覽器沒有系統字型資料夾。請將檢視器搭配 `@compatifont/fonts`、自架的 `.ttf`/`.otf`/`.woff2` 檔案或 `https://cdn.compatifont.com` 使用。請選用完整字型表（full-table）的 WOFF2 檔案，而非經網頁子集化的字型，以確保 OpenType 表格與字距微調完整保留。
