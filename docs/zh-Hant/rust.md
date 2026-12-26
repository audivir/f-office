---
slug: "rust"
title: "Rust 函式庫"
description: "在 Rust 服務中嵌入 F-Office，進行 Word 文件排版、檢視警告並匯出 PDF 或點陣頁面影像。"
section: "SDK"
order: 5
---

`f-office` 是 F-Office 的 Rust 函式庫。Rust 程式可以用它為 Word 文件排版，並把頁面寫成 PDF 或頁面影像，也可以用它編輯文件。每個結果都附帶一份警告清單，例如函式庫使用了與文件要求不同的字型時會發出警告。這個函式庫沒有任何 C 相依性，電腦上也不需要其他文書軟體。

本頁說明如何加入這個 crate、開啟文件、讀取警告並輸出 PDF。接著說明如何為來自不可信任使用者的檔案設定上限，以及同一字型樣式有兩個字型檔時函式庫如何選擇。

## 安裝

```sh
cargo add f-office
```

## 開啟文件、檢視警告並輸出 PDF

此函式庫不內建字型檔案——請依優先順序將本機字型或 Compatifont 字型檔案載入 `FontDatabase`：

```rust
use f_office::{Document, FontDatabase, Options, Warned};
use std::error::Error;

fn render_to_pdf(docx_path: &str, pdf_path: &str) -> Result<(), Box<dyn Error>> {
    let mut fonts = FontDatabase::new();
    fonts.add_files(&[
        "/path/to/fonts/CelebornCF-Regular.ttf".into(),
        "/path/to/fonts/CelebornCF-Bold.ttf".into(),
    ])?;

    let docx = std::fs::read(docx_path)?;
    let Warned {
        value: document,
        warnings,
    } = Document::open(&docx, &fonts, &Options::default())?;

    for (warning, count) in warnings.iter() {
        eprintln!("{warning} ({count} times)");
    }

    for page in document.pages() {
        println!("{:?} by {:?}", page.width, page.height);
    }

    let pdf = document.write_pdf(&fonts)?.value;
    std::fs::write(pdf_path, pdf)?;
    Ok(())
}
```

## 不可信任輸入與安全上限

處理外部使用者上傳的 `.docx` 檔案時，請收緊 `Options.limits`，讓過大的封裝或過深巢狀的 XML 能立即中止並回傳明確錯誤：

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // 64 MiB 未壓縮封裝大小上限
options.limits.xml.max_depth = 64;
```

## 字型解析優先順序

在 `FontDatabase` 中，當兩個字型具有相同的字重與斜體樣式時，先加入的檔案會優先採用。若希望在維持一致行寬的前提下自動備援，請先加入已獲授權的 Windows 或企業字型，再加入開源的 Compatifont 字型。
