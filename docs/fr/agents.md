---
slug: "agents"
title: "Agents, édition & MCP"
description: "Offrez aux agents de code IA une lecture déterministe, une édition ciblée et une vérification visuelle des documents Word via MCP ou la CLI."
section: "Guides"
order: 3
---

Les agents de code comme Claude Code, Codex, Cursor et Gemini CLI peuvent utiliser F-Office pour lire et modifier des documents Word sur une machine sans Microsoft Word. L'agent lit les paragraphes et les tableaux d'un document par leurs adresses et ne modifie que les blocs qu'il désigne. Il dessine ensuite les pages modifiées pour les regarder. Tout le reste du fichier, comme les styles et les images, reste tel quel. L'agent passe par le serveur MCP, `foffice mcp`, ou lance des commandes `foffice` dans un terminal.

Cette page montre comment connecter un agent par MCP ou installer la compétence d'agent. Elle parcourt ensuite les quatre étapes de la boucle de modification habituelle et explique pourquoi les adresses sont plus sûres qu'une modification à la main du XML du fichier.

## Se connecter via MCP

`foffice mcp` expose les commandes de F-Office sous forme d'outils Model Context Protocol (MCP) sur `stdin`/`stdout`. Passez toujours `--allow <DIR>` pour confiner chaque lecture et écriture de fichier dans votre espace de travail :

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### JSON pour client MCP générique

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

### Installer la compétence d'agent

Vous pouvez également afficher les instructions de compétence intégrées pour les agents qui pilotent `foffice` directement dans le shell :

```sh
foffice skill
```

## La boucle read → edit → diff → render

Les agents tirent le meilleur parti de F-Office en quatre étapes déterministes :

1. **Inspecter la structure (`read`) :** récupérez les adresses de bloc (`p1`, `p2`, `t1/r2/c3/p1`) avec `--format agent` ou `--format json`.
2. **Appliquer des éditions chirurgicales (`edit`) :** transmettez une liste JSON de modifications ciblées par adresse. Les paragraphes, styles, en-têtes, images et parties XML non touchés restent intacts lors de la réécriture.
3. **Vérifier l'impact sur la mise en page (`diff`) :** comparez le `.docx` modifié à l'original pour voir quelles pages ont bougé ou débordé.
4. **Inspecter visuellement (`convert`) :** rendez les pages modifiées en PNG (ou renvoyez-les directement depuis l'outil MCP `convert` lorsqu'aucun chemin de sortie n'est spécifié) afin que les agents multimodaux puissent observer les pages finales par eux-mêmes.

```sh
# 1. Lire la structure du document
foffice read proposal.docx --format json

# 2. Appliquer des modifications structurées dans un nouveau fichier
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Vérifier quelles pages ont changé
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. Rendre les pages mises à jour pour une inspection visuelle
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## Pourquoi les adresses structurées comptent

Plutôt que de réécrire à la main du XML OOXML brut — ce qui corrompt fréquemment les relations, les styles ou la numérotation — les agents ciblent directement les blocs (`t2/r4/c1/p1`), valident le paquet résultant avec `foffice check` et vérifient la fidélité visuelle exacte en local.

Chaque appel applique des limites strictes de mémoire et de XML, et `--allow DIR` rejette tout chemin situé hors du bac à sable avec le code de sortie `16`.
