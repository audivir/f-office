---
slug: "rust"
title: "Rust 库"
description: "在 Rust 服务中嵌入 F-Office，实现 Word 文档排版、检查警告以及导出 PDF 或光栅页面图像。"
section: "SDK"
order: 5
---

`f-office` 是 F-Office 的 Rust 库。Rust 程序可以用它为 Word 文档排版，并把页面写成 PDF 或页面图像，也可以用它编辑文档。每个结果都附带一份警告列表，例如当库使用了与文档要求不同的字体时会给出警告。该库没有任何 C 依赖，计算机上也不需要其他办公软件。

本页介绍如何添加该 crate、打开文档、读取警告并写出 PDF。接着介绍如何为来自不可信用户的文件设置限制，以及当同一字体样式有两个字体文件时库如何选择。

## 安装

```sh
cargo add f-office
```

## 打开文档、检查警告并写出 PDF

该库不内置字体文件——请按优先级顺序将本地字体或 Compatifont 字体文件加载到 `FontDatabase` 中：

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

## 不可信输入与安全限制

处理来自外部用户上传的 `.docx` 文件时，应收紧 `Options.limits`，确保超大文档包或过深嵌套的 XML 能够立即中止并返回清晰错误：

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // 64 MiB 未压缩文档包上限
options.limits.xml.max_depth = 64;
```

## 字体解析优先级

在 `FontDatabase` 中，当两个字体具有相同的字重和倾斜样式时，先加载的文件优先匹配。如果你希望在保持一致行宽的前提下实现自动回退，请先添加已获授权的 Windows 或企业字体，再添加开源的 Compatifont 字体。
