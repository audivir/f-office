---
slug: "fonts"
title: "字体与开源字体"
description: "了解 F-Office 如何解析字体、使用 Compatifont 开源字体匹配 Microsoft Word 换行，以及报告缺失字体。"
section: "指南"
order: 4
---

只有当 F-Office 测量出的每个字符宽度都与 Word 相同时，它才能在与 Word 相同的位置换行和分页。Word 自带的字体，例如 Calibri、Cambria、Aptos、Arial 和 Times New Roman，只随 Windows 和 Office 提供。当文档要求使用其中某种字体而计算机上没有时，F-Office 会改用 [Compatifont](https://compatifont.com) 中的字体。Compatifont 是一套基于 SIL Open Font License 的免费开源字体，其中每种字体都让每个字符的宽度与它所替代的 Word 字体一致。

本页说明命令行工具查找字体的顺序，并列出 Compatifont 字体及其替代的 Word 字体。本页还介绍 F-Office 在使用了与文档要求不同的字体时给出的警告，以及如何向 Rust 库和浏览器软件包提供字体。

## CLI 中的字体加载顺序

当 `foffice` 打开文档时，会按确定性的优先级顺序加载字体：

1. **显式指定的文件夹（`--fonts <DIR>`）：** 优先级最高；会递归扫描子文件夹（不会跟随符号链接）。
2. **系统字体文件夹：** 如果你的机器上已安装 Microsoft Word 的字体，F-Office 会自动使用它们。
3. **文档内嵌字体：** 存储在 `.docx` 内部（`fontTable.xml`）的去混淆 OpenType/TrueType 字体。
4. **内置 Compatifont 开源字体：** 当机器上缺少文档请求的 Word 字体家族时启用，保持与 Word 完全一致的字符宽度和换行位置。

```sh
# 优先提供自定义或已获授权的企业字体
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## 内置的 Compatifont 开源字体

Compatifont 为最常见的 Microsoft Word 字体家族提供基于 SIL OFL 且度量兼容的替代字体：

| Word 字体 | 开源替代字体 | 说明 |
| --- | --- | --- |
| Calibri | Celeborn CF | 相同的字符宽度与换行 |
| Cambria / Cambria Math | Caladea CF / Cambria Math CF | 正文与 OMML 公式度量 |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | 无衬线字体家族覆盖 |
| Times New Roman | Tinos CF | 衬线正文度量 |
| Aptos / Aptos Display | Aptos-compatible CF | 现代 Office 默认主题字体 |
| Courier New | Liberation Mono / Cousine CF | 等宽字符宽度匹配 |
| Georgia、Segoe UI、Comic Sans MS | Compatifont 开源替代字体 | 度量兼容字体 |
| Symbol / Wingdings / Webdings | 开源符号替代字体 | 保留项目符号与符号步进宽度 |

## 字体替换警告

F-Office 绝不会在不通知的情况下静默替换字体。每当文档请求的字体家族不可用并回退到其他字体时，F-Office 都会在 `stderr`（CLI 中）或 `Warned.warnings`（Rust 库与浏览器 API 中）发出 `font-substituted` 警告。

## 在 Rust 与浏览器应用中使用字体

- **Rust 库（`f-office`）：** 核心 crate 不内置字体二进制文件。请按优先级顺序将你自己的字体文件夹或 Compatifont 字体文件加载到 `FontDatabase` 中。
- **浏览器（`@f-office/core` / `@f-office/docs`）：** 浏览器没有系统字体文件夹。请将查看器与 `@compatifont/fonts`、自托管的 `.ttf`/`.otf`/`.woff2` 文件或 `https://cdn.compatifont.com` 配合使用。请使用完整表（full-table）的 WOFF2 文件，而非面向网页子集化的字体，以确保 OpenType 特性表与字距调整信息完整无缺。
