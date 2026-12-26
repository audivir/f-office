---
slug: "rust"
title: "Библиотека Rust"
description: "Встраивайте F-Office в сервисы на Rust для вёрстки документов Word, анализа предупреждений и экспорта в PDF или растровые изображения страниц."
section: "SDK"
order: 5
---

Библиотека Rust для F-Office называется `f-office`. Программа на Rust использует её, чтобы сверстать документы Word и записать их страницы в PDF или в изображения страниц, а также чтобы редактировать документы. Каждый результат приходит со списком предупреждений, например когда библиотека использовала не тот шрифт, который запросил документ. У библиотеки нет зависимостей от C, и ей не нужна другая офисная программа на компьютере.

На этой странице показано, как добавить крейт, открыть документ, прочитать его предупреждения и записать PDF. Затем показано, как задать пределы для файлов от пользователей, которым вы не доверяете, и как библиотека выбирает между двумя файлами шрифта одного начертания.

## Установка

```sh
cargo add f-office
```

## Открытие, проверка предупреждений и запись PDF

Библиотека не включает файлы шрифтов — загрузите локальные шрифты или файлы Compatifont в `FontDatabase` в порядке приоритета:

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

## Недоверенные входные данные и пределы безопасности

При обработке загрузок `.docx` от внешних пользователей ужесточите параметры `Options.limits`, чтобы чрезмерно большие пакеты или слишком глубоко вложенный XML немедленно останавливались с понятной ошибкой:

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // Ограничение 64 МиБ для распакованного пакета
options.limits.xml.max_depth = 64;
```

## Приоритет разрешения шрифтов

В `FontDatabase` при одинаковом начертании (насыщенности и наклоне) преимущество получают файлы, добавленные раньше. Добавьте лицензированные шрифты Windows или корпоративные шрифты первыми, а открытые шрифты Compatifont вторыми, если нужен автоматический откат с сохранением ширины строк.
