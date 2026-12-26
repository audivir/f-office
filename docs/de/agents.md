---
slug: "agents"
title: "Agenten, Bearbeitung & MCP"
description: "Geben Sie KI-Coding-Agenten deterministisches Lesen, gezieltes Bearbeiten und visuelle Prüfung von Word-Dokumenten über MCP oder CLI."
section: "Leitfäden"
order: 3
---

Coding-Agenten wie Claude Code, Codex, Cursor und Gemini CLI können mit F-Office Word-Dokumente lesen und bearbeiten, auch auf einem Rechner ohne Microsoft Word. Der Agent liest die Absätze und Tabellen eines Dokuments über ihre Adressen und ändert nur die Blöcke, die er nennt. Danach zeichnet er die geänderten Seiten, um sie anzusehen. Alles andere in der Datei, etwa die Formatvorlagen und die Bilder, bleibt, wie es war. Der Agent arbeitet über den MCP-Server `foffice mcp` oder führt `foffice`-Befehle in einer Shell aus.

Diese Seite zeigt, wie Sie einen Agenten über MCP verbinden oder den Agenten-Skill installieren. Danach geht sie die vier Schritte der üblichen Bearbeitungsschleife durch und erklärt, warum Adressen sicherer sind, als das XML der Datei von Hand zu bearbeiten.

## Verbindung über MCP

`foffice mcp` stellt die Befehle von F-Office als Model-Context-Protocol-(MCP)-Tools über `stdin`/`stdout` bereit. Übergeben Sie immer `--allow <DIR>`, um jeden Dateizugriff auf Ihren Arbeitsbereich zu beschränken:

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### Generische MCP-Client-JSON-Konfiguration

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

### Agenten-Skill installieren

Sie können auch die integrierten Skill-Anweisungen für Agenten ausgeben, die `foffice` direkt in der Shell ausführen:

```sh
foffice skill
```

## Der Zyklus: read → edit → diff → render

Agenten arbeiten mit F-Office am besten in vier deterministischen Schritten:

1. **Struktur untersuchen (`read`):** Blockadressen (`p1`, `p2`, `t1/r2/c3/p1`) mit `--format agent` oder `--format json` abrufen.
2. **Gezielte Änderungen anwenden (`edit`):** Eine JSON-Liste präziser Änderungen anhand der Adressen übergeben. Unberührte Absätze, Formatvorlagen, Kopfzeilen, Bilder und XML-Teile bleiben unverändert erhalten.
3. **Layout-Auswirkungen prüfen (`diff`):** Die bearbeitete `.docx`-Datei mit dem Original vergleichen, um zu sehen, welche Seiten sich verschoben haben oder übergelaufen sind.
4. **Visuell prüfen (`convert`):** Geänderte Seiten als PNG rendern (oder sie direkt vom MCP-Tool `convert` zurückgeben lassen, wenn kein Ausgabepfad angegeben ist), damit multimodale Agenten die fertigen Seiten selbst begutachten können.

```sh
# 1. Dokumentstruktur auslesen
foffice read proposal.docx --format json

# 2. Strukturierte Änderungen in eine neue Datei schreiben
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Prüfen, welche Seiten sich geändert haben
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. Aktualisierte Seiten zur visuellen Prüfung rendern
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## Warum strukturierte Adressen entscheidend sind

Statt rohes OOXML von Hand umzuschreiben – was häufig Beziehungen, Formatvorlagen oder Nummerierungen beschädigt – sprechen Agenten Blöcke direkt an (`t2/r4/c1/p1`), validieren das Ausgabepaket mit `foffice check` und prüfen die exakte visuelle Wiedergabe lokal.

Jeder Aufruf erzwingt begrenzte Speicher- und XML-Limits, und `--allow DIR` weist jeden Pfad außerhalb der Sandbox mit Exit-Code `16` zurück.
