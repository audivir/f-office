---
slug: "fonts"
title: "폰트 및 오픈 폰트"
description: "F-Office의 폰트 해석 방식, Compatifont 오픈 폰트로 Microsoft Word 줄바꿈을 맞추는 방법, 누락 폰트 경고를 안내합니다."
section: "가이드"
order: 4
---

F-Office는 각 문자의 너비를 Word와 똑같이 잴 때에만 Word와 같은 위치에서 줄과 페이지를 나눕니다. Calibri, Cambria, Aptos, Arial, Times New Roman 같은 Word의 폰트는 Windows와 Office에만 들어 있습니다. 문서가 이런 폰트를 요구하는데 컴퓨터에 없으면, F-Office는 그 대신 [Compatifont](https://compatifont.com)의 폰트를 씁니다. Compatifont는 SIL Open Font License로 배포되는 무료 오픈 폰트 모음이며, 각 폰트는 대신하는 Word 폰트와 같은 너비로 모든 문자를 그립니다.

이 페이지에서는 커맨드라인 도구가 폰트를 찾는 순서를 설명하고, Compatifont 폰트와 그 폰트가 대신하는 Word 폰트를 나열합니다. 또한 문서가 요구한 것과 다른 폰트를 쓸 때 F-Office가 내는 경고와, Rust 라이브러리와 브라우저 패키지에 폰트를 넘기는 방법도 설명합니다.

## CLI의 폰트 로드 순서

`foffice`가 문서를 열 때 폰트는 다음의 결정론적 우선순위에 따라 로드됩니다.

1. **명시적 폴더 (`--fonts <DIR>`):** 최우선 순위입니다. 하위 폴더까지 스캔합니다(심볼릭 링크는 따라가지 않음).
2. **시스템 폰트 폴더:** 기기에 Microsoft Word 폰트가 이미 설치되어 있다면 F-Office가 자동으로 해당 폰트를 사용합니다.
3. **문서 내장 폰트:** `.docx` 내부(`fontTable.xml`)에 저장된 난독화 해제 OpenType/TrueType 폰트.
4. **내장 Compatifont 오픈 폰트:** 요청된 Word 폰트 패밀리가 기기에 없을 때 사용되며, Word와 동일한 문자 너비와 줄바꿈을 유지합니다.

```sh
# 커스텀 폰트 또는 라이선스가 있는 기업 폰트를 최우선으로 지정
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## 포함된 Compatifont 오픈 폰트

Compatifont는 가장 널리 쓰이는 Microsoft Word 폰트 패밀리에 대해 메트릭 호환 SIL OFL 대체 폰트를 제공합니다.

| Word 폰트                          | 오픈 폰트 대체                              | 비고                                |
| ---------------------------------- | ------------------------------------------- | ----------------------------------- |
| Calibri                            | Celeborn CF                                 | 동일한 문자 너비와 줄바꿈           |
| Cambria / Cambria Math             | Caladea CF / Cambria Math CF                | 본문 및 OMML 수식 메트릭            |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | 산세리프 패밀리 전반 지원           |
| Times New Roman                    | Tinos CF                                    | 세리프 본문 메트릭                  |
| Aptos / Aptos Display              | Aptos-compatible CF                         | 최신 Office 기본 테마 폰트          |
| Courier New                        | Liberation Mono / Cousine CF                | 고정폭 폰트 너비 일치               |
| Georgia, Segoe UI, Comic Sans MS   | Compatifont 오픈 대체 폰트                  | 메트릭 호환 서체                    |
| Symbol / Wingdings / Webdings      | 오픈 심볼 대체 폰트                         | 글머리 기호 및 심볼 진행폭 유지     |

## 폰트 대체 경고

F-Office는 알림 없이 조용히 폰트를 대체하지 않습니다. 문서가 요청한 폰트 패밀리를 찾을 수 없어 다른 서체로 폴백할 때마다 CLI에서는 `stderr`에, Rust 라이브러리 및 브라우저 API에서는 `Warned.warnings`에 `font-substituted` 경고를 기록합니다.

## Rust 및 브라우저 앱에서 폰트 사용하기

- **Rust 라이브러리 (`f-office`):** 코어 크레이트에는 폰트 바이너리가 번들되어 있지 않습니다. 자체 폴더나 Compatifont 폰트 파일을 우선순위대로 `FontDatabase`에 로드하세요.
- **브라우저 (`@f-office/core` / `@f-office/docs`):** 브라우저에는 시스템 폰트 폴더가 없습니다. 뷰어를 `@compatifont/fonts`, 자체 호스팅한 `.ttf`/`.otf`/`.woff2` 파일, 또는 `https://cdn.compatifont.com`과 함께 사용하세요. OpenType 테이블과 커닝을 온전히 유지하려면 웹 서브셋 폰트가 아니라 전체 테이블이 포함된 WOFF2 파일을 사용해야 합니다.
