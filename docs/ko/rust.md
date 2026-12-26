---
slug: "rust"
title: "Rust 라이브러리"
description: "Rust 서비스에 F-Office를 임베드해 Word 문서를 레이아웃하고, 경고를 검사하며, PDF 또는 래스터 페이지 이미지로 내보냅니다."
section: "SDK"
order: 5
---

`f-office`는 F-Office의 Rust 라이브러리입니다. Rust 프로그램은 이 라이브러리로 Word 문서를 레이아웃하고 페이지를 PDF나 페이지 이미지로 쓸 수 있으며, 문서를 편집할 수도 있습니다. 모든 결과에는 경고 목록이 함께 오는데, 예를 들어 라이브러리가 문서가 요구한 것과 다른 폰트를 썼을 때 알려 줍니다. 이 라이브러리는 C 의존성이 없고 컴퓨터에 다른 오피스 프로그램이 필요하지 않습니다.

이 페이지에서는 크레이트를 추가하고, 문서를 열고, 경고를 읽고, PDF를 쓰는 방법을 보여 줍니다. 이어서 신뢰할 수 없는 사용자의 파일에 제한을 두는 방법과, 같은 서체의 폰트 파일이 두 개일 때 라이브러리가 어느 쪽을 고르는지 설명합니다.

## 설치

```sh
cargo add f-office
```

## 문서 열기, 경고 검사 및 PDF 쓰기

라이브러리에는 폰트 파일이 포함되어 있지 않으므로, 로컬 폰트나 Compatifont 폰트 파일을 우선순위대로 `FontDatabase`에 로드합니다.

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

## 신뢰할 수 없는 입력과 안전 제한

외부 사용자가 업로드한 `.docx` 파일을 처리할 때는 `Options.limits`를 강화해 과도하게 큰 패키지나 깊게 중첩된 XML을 명확한 오류와 함께 즉시 중단하세요.

```rust
use f_office::Options;

let mut options = Options::default();
options.limits.max_total_size = 64 << 20; // 압축 해제 패키지 크기 상한 64 MiB
options.limits.xml.max_depth = 64;
```

## 폰트 해석 우선순위

`FontDatabase`에서는 굵기와 기울기가 동일한 서체가 여럿 있을 때 먼저 추가된 파일이 우선합니다. 줄 너비를 일치시키면서 자동 폴백을 적용하려면 라이선스가 있는 Windows 또는 기업 폰트를 먼저 추가하고, 오픈 Compatifont 폰트를 그다음에 추가하세요.
