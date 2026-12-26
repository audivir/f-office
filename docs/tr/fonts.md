---
slug: "fonts"
title: "Yazı Tipleri ve Açık Yazı Tipleri"
description: "F-Office'in yazı tipi çözümlemesi, Compatifont açık yazı tipleriyle Microsoft Word satır sonu uyumu ve eksik yazı tipi bildirimleri."
section: "Kılavuzlar"
order: 4
---

F-Office satırları ve sayfaları Word ile aynı yerlerden ancak her karakteri Word ile aynı genişlikte ölçtüğünde böler. Calibri, Cambria, Aptos, Arial ve Times New Roman gibi Word'ün kendi yazı tipleri yalnızca Windows ve Office ile gelir. Bir belge bunlardan birini istediğinde ve bilgisayarda o yazı tipi yoksa, F-Office onun yerine [Compatifont](https://compatifont.com)'tan bir yazı tipi kullanır. Compatifont, SIL Open Font License altında ücretsiz bir açık yazı tipi derlemesidir ve bu yazı tiplerinin her biri her karaktere, yerini aldığı Word yazı tipiyle aynı genişliği verir.

Bu sayfa komut satırı aracının yazı tiplerini hangi sırayla aradığını açıklar ve Compatifont yazı tiplerini, yerlerini aldıkları Word yazı tipleriyle birlikte listeler. Ayrıca F-Office'in belgenin istediğinden başka bir yazı tipi kullandığında verdiği uyarıyı ve Rust kütüphanesine ve tarayıcı paketlerine yazı tiplerinin nasıl verileceğini anlatır.

## CLI'da yazı tipi yükleme sırası

`foffice` bir belgeyi açtığında, yazı tiplerini deterministik bir öncelik sırasıyla yükler:

1. **Açık klasörler (`--fonts <DIR>`):** En yüksek öncelik; alt klasörler taranır (sembolik bağlantılar izlenmez).
2. **Sistem yazı tipi klasörleri:** Microsoft Word yazı tipleri makinenizde zaten kuruluysa, F-Office bunları otomatik olarak kullanır.
3. **Gömülü belge yazı tipleri:** `.docx` içinde (`fontTable.xml`) depolanan gizlemesi kaldırılmış OpenType/TrueType yazı tipleri.
4. **Yerleşik Compatifont açık yazı tipleri:** İstenen bir Word yazı tipi ailesi makinede bulunmadığında kullanılır ve Word'ün tam karakter genişliklerini ve satır sonlarını korur.

```sh
# Önce özel veya lisanslı kurumsal yazı tiplerini sağlayın
foffice convert deck-brief.docx --to pdf --fonts ./company-fonts --outdir out
```

## Dahil edilen Compatifont açık yazı tipleri

Compatifont, en yaygın Microsoft Word yazı tipi aileleri için metrik uyumlu SIL OFL ikameleri sunar:

| Word yazı tipi                     | Açık yazı tipi ikamesi                      | Notlar                                      |
| ---------------------------------- | ------------------------------------------- | ------------------------------------------- |
| Calibri                            | Celeborn CF                                 | Aynı genişlikler ve satır sonları           |
| Cambria / Cambria Math             | Caladea CF / Cambria Math CF                | Gövde ve OMML denklem metrikleri            |
| Arial / Arial Narrow / Arial Black | Arimo CF / Arimo Narrow CF / Arimo Black CF | Sans-serif aile kapsamı                     |
| Times New Roman                    | Tinos CF                                    | Serif gövde metrikleri                      |
| Aptos / Aptos Display              | Aptos-compatible CF                         | Modern Office varsayılan tema yazı tipi     |
| Courier New                        | Liberation Mono / Cousine CF                | Eş aralıklı genişlik eşleşmesi              |
| Georgia, Segoe UI, Comic Sans MS   | Compatifont açık ikameleri                  | Metrik uyumlu yazı tipleri                  |
| Symbol / Wingdings / Webdings      | Açık sembol ikameleri                       | Madde işareti ve sembol ilerlemelerini korur |

## Yazı tipi ikame uyarıları

F-Office size haber vermeden asla sessizce bir yazı tipini değiştirmez. Bir belge, mevcut olmayan bir yazı tipi ailesi istediğinde ve başka bir yazı tipine geçtiğinde, F-Office `stderr` üzerinde (CLI'da) veya `Warned.warnings` içinde (Rust kütüphanesinde ve tarayıcı API'sinde) bir `font-substituted` uyarısı üretir.

## Rust ve Tarayıcı uygulamalarında yazı tiplerini kullanma

- **Rust kütüphanesi (`f-office`):** Çekirdek paket yazı tipi ikili dosyalarını içermez. Kendi klasörlerinizi veya Compatifont yazı tipi dosyalarınızı öncelik sırasına göre `FontDatabase` içine yükleyin.
- **Tarayıcı (`@f-office/core` / `@f-office/docs`):** Tarayıcıların sistem yazı tipi klasörü yoktur. Görüntüleyiciyi `@compatifont/fonts`, kendi barındırdığınız `.ttf`/`.otf`/`.woff2` dosyaları veya `https://cdn.compatifont.com` ile eşleştirin. OpenType tablolarının ve karakter aralığı ayarlarının (kerning) korunması için web alt kümelenmiş yazı tipleri yerine tam tablolu WOFF2 dosyaları kullanın.
