---
slug: "cli"
title: "Référence CLI"
description: "Guide complet de l'outil en ligne de commande F-Office : commandes, adresses de bloc, formats de sortie, configuration et codes de sortie."
section: "Référence"
order: 2
---

`foffice` est l'outil en ligne de commande de F-Office. Il crée de nouveaux fichiers Word (`.docx`), lit et modifie les fichiers existants, les convertit en PDF ou en PNG et compare deux fichiers page par page. Il vérifie aussi la structure d'un fichier et sert un aperçu local dans le navigateur, et `foffice mcp` le lance comme serveur MCP pour les agents de code. Pour une même entrée, il donne toujours la même sortie, vous pouvez donc l'utiliser dans des scripts et en CI.

Cette page liste chaque commande avec des exemples. Elle explique ensuite les adresses de bloc et les formats de sortie, et se termine par les codes de sortie. Une adresse de bloc, comme `p12` ou `t2/r4/c1`, désigne un paragraphe, un tableau, une ligne ou une cellule d'un document.

## Commandes

| Commande                 | Rôle                                                                                    |
| ------------------------ | --------------------------------------------------------------------------------------- |
| `foffice new <file>`     | Crée un document `.docx` vierge et valide (`--page letter` ou `a4`)                     |
| `foffice read <file>`    | Affiche les paragraphes et tableaux avec leurs adresses de bloc (`--at <addr>`)         |
| `foffice edit <file>`    | Applique proprement une liste d'éditions JSON en préservant le XML intact du paquet     |
| `foffice convert <file>` | Exporte les pages en PDF (`--to pdf`) ou en PNG (`--to png --dpi 144 --pages 1-3`)      |
| `foffice diff <a> <b>`   | Rend les deux fichiers et signale précisément les zones de page modifiées               |
| `foffice check <file>`   | Valide les schémas OOXML, les relations et l'intégrité du paquet                        |
| `foffice config`         | Affiche les paramètres actifs de mise en page, d'imprimante, de fuseau horaire et de polices |
| `foffice serve`          | Lance un aperçu navigateur local F-Office Docs pour les documents présents sur disque   |
| `foffice mcp`            | Expose les commandes `foffice` comme outils Model Context Protocol sur stdio            |
| `foffice skill`          | Affiche ou installe le guide de compétence F-Office pour les agents de code IA          |
| `foffice update`         | Vérifie ou installe la dernière version publiée de la CLI                               |

## Exemples courants

```sh
# Convertir un document entier en PDF
foffice convert report.docx --to pdf --outdir out

# Rendre les pages 2 à 4 en PNG à 144 DPI
foffice convert report.docx --to png --pages 2-4 --dpi 144 --outdir out

# Inspecter uniquement le deuxième tableau au format JSON
foffice read report.docx --at t2 --format json

# Comparer visuellement deux révisions et quitter avec le code 1 si une page diffère
foffice diff v1.docx v2.docx --outdir diff-out

# Surcharger une valeur de configuration de mise en page pour une seule exécution
foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
```

## Adresses de bloc

Chaque paragraphe, tableau, ligne et cellule du corps du document possède une adresse indexée à partir de 1 :

```text
p12                  12e paragraphe du corps
t2                   2e tableau du corps
t2/r4/c1             1re cellule de la 4e ligne du tableau 2
t2/r4/c1/p1          1er paragraphe dans cette cellule
t2/r4/c1/t1/r1/c1/p1 Paragraphe d'un tableau imbriqué dans une cellule
```

Grammaire :

```text
block = "p" N | "t" N ["/r" N ["/c" N ["/" block]]]
```

Les pages sont également numérotées à partir de 1 dans tous les drapeaux (`--pages 1-3`) et toutes les sorties.

## Formats de sortie (`--format`)

Les données sont toujours écrites sur `stdout` ; les indications, avertissements et erreurs vont sur `stderr`.

| Mode    | Comportement                                                                                                                                                                                                  |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `human` | Lignes lisibles ; mode par défaut dans les terminaux interactifs                                                                                                                                              |
| `agent` | Valeurs séparées par des tabulations, sans troncature, avec ligne d'en-tête ; sélectionné automatiquement lorsque des variables d'environnement d'agent (`CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `AI_AGENT`, etc.) sont présentes |
| `json`  | Une seule valeur JSON sur `stdout`, avertissements et erreurs au format JSON par ligne sur `stderr`                                                                                                           |
| `quiet` | Uniquement les adresses ou chemins de fichiers écrits, un par ligne, sans avertissements                                                                                                                      |

## Codes de sortie

| Code | Signification                                                                              |
| ---- | ------------------------------------------------------------------------------------------ |
| `0`  | Succès                                                                                     |
| `1`  | `diff` a détecté des pages modifiées, ajoutées ou supprimées, ou `check` a signalé une erreur |
| `2`  | Utilisation CLI, drapeau, plage de pages ou adresse invalide                               |
| `3`  | Impossible de lire le fichier d'entrée                                                     |
| `4`  | L'entrée n'est pas un paquet `.docx` valide ou n'a pas pu être mise en page                |
| `5`  | Aucune police trouvée dans une compilation sans polices libres intégrées                   |
| `6`  | Un dossier `--fonts` n'a pas pu être lu                                                    |
| `7`  | Le fichier de sortie existe déjà et `--overwrite` n'a pas été fourni                       |
| `8`  | Impossible d'écrire le fichier ou le dossier de sortie                                     |
| `9`  | `--pages` a référencé une page au-delà de la fin du document                               |
| `10` | `--at` a désigné une adresse de bloc absente du document                                   |
| `11` | Échec du rendu PDF ou PNG                                                                  |
| `12` | Impossible de charger le profil de mise en page ou l'environnement de polices              |
| `13` | La liste d'éditions n'était pas un JSON valide ou contenait une opération invalide         |
| `14` | Impossible d'appliquer l'édition ou d'ouvrir le document résultant                         |
| `15` | Une limite de sécurité a été dépassée (par exemple `--dpi` supérieur à 600)                |
| `16` | Le chemin demandé se trouvait hors des dossiers autorisés par `--allow`                    |
| `17` | Échec de la requête réseau ou du téléchargement de la version                              |
