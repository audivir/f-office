---
slug: "agents"
title: "Ajanlar, Düzenleme ve MCP"
description: "Yapay zeka kodlama ajanlarına MCP veya CLI üzerinden deterministik Word okuma, hassas düzenleme ve görsel doğrulama kazandırın."
section: "Kılavuzlar"
order: 3
---

Claude Code, Codex, Cursor ve Gemini CLI gibi kodlama ajanları, F-Office ile Microsoft Word kurulu olmayan bir bilgisayarda Word belgelerini okuyup düzenleyebilir. Ajan bir belgenin paragraflarını ve tablolarını adresleriyle okur ve yalnızca adını verdiği blokları değiştirir. Sonra değişen sayfaları çizip onlara bakar. Dosyadaki diğer her şey, örneğin stiller ve görseller, olduğu gibi kalır. Ajan MCP sunucusu `foffice mcp` üzerinden çalışır ya da bir kabukta `foffice` komutlarını çalıştırır.

Bu sayfa bir ajanı MCP ile bağlamayı ya da ajan becerisini kurmayı gösterir. Ardından olağan düzenleme döngüsünün dört adımını izler ve adres kullanmanın, dosyanın XML'ini elle düzenlemekten neden daha güvenli olduğunu açıklar.

## MCP üzerinden bağlanın

`foffice mcp`, F-Office komutlarını `stdin`/`stdout` üzerinden Model Context Protocol (MCP) araçları olarak sunar. Her dosya okuma ve yazma işlemini çalışma alanınızla sınırlandırmak için her zaman `--allow <DIR>` parametresini verin:

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### Genel MCP istemcisi JSON'u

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

### Ajan becerisini kurun

`foffice` komutunu doğrudan kabukta çalıştıran ajanlar için yerleşik beceri yönergelerini de yazdırabilirsiniz:

```sh
foffice skill
```

## Oku → düzenle → fark al → işle döngüsü

Ajanlar, F-Office ile en iyi dört deterministik adımda çalışır:

1. **Yapıyı inceleyin (`read`):** `--format agent` veya `--format json` ile blok adreslerini (`p1`, `p2`, `t1/r2/c3/p1`) alın.
2. **Hassas düzenlemeler uygulayın (`edit`):** Adrese göre hedeflenmiş bir JSON düzenleme listesi verin. Dokunulmayan paragraflar, stiller, üstbilgiler, görseller ve XML parçaları değişmeden korunur.
3. **Mizanpaj etkisini kontrol edin (`diff`):** Hangi sayfaların kaydığını veya taştığını görmek için düzenlenen `.docx` dosyasını orijinaliyle karşılaştırın.
4. **Görsel olarak inceleyin (`convert`):** Çok modlu ajanların son sayfaları kendi gözleriyle inceleyebilmesi için değişen sayfaları PNG olarak işleyin (veya çıktı yolu belirtilmediğinde bunları doğrudan MCP `convert` aracından döndürün).

```sh
# 1. Belge yapısını okuyun
foffice read proposal.docx --format json

# 2. Yapılandırılmış düzenlemeleri yeni bir dosyaya uygulayın
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Hangi sayfaların değiştiğini doğrulayın
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. Görsel inceleme için güncellenen sayfaları işleyin
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## Yapılandırılmış adresler neden önemlidir

Ajanlar, ilişkileri, stilleri veya numaralandırmayı sıkça bozan ham OOXML XML'ini elle yeniden yazmak yerine blokları doğrudan adresler (`t2/r4/c1/p1`), çıktı paketini `foffice check` ile doğrular ve tam görsel doğruluğu yerel olarak kontrol eder.

Her çağrı sınırlı bellek ve XML limitleri uygular; `--allow DIR` ise korumalı alan dışındaki herhangi bir yolu çıkış kodu `16` ile reddeder.
