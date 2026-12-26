---
slug: ""
title: "Início rápido"
description: "Instale o F-Office e converta, inspecione ou edite seu primeiro documento do Microsoft Word (.docx) em menos de um minuto."
section: "Primeiros passos"
order: 1
---

O F-Office é um motor de layout gratuito e de código aberto para documentos do Microsoft Word (`.docx`). Ele edita arquivos do Word e desenha suas páginas com as mesmas quebras de linha e de página do Word para Windows, em um computador que não tem nem Word nem Windows. Ele vem como ferramenta de linha de comando, servidor MCP para agentes de programação, biblioteca Rust e pacotes para o navegador, todos sob a licença MIT.

Nesta página, você instala a ferramenta de linha de comando, `foffice`, e depois a usa em um primeiro documento, o que leva cerca de um minuto. Os comandos criam um arquivo em branco e listam seus parágrafos e tabelas. Depois convertem o arquivo para PDF e PNG e verificam sua estrutura. Uma tabela mais abaixo leva ao guia de cada uma das outras formas de usar o F-Office.

## Instale a CLI

Escolha sua plataforma ou gerenciador de pacotes:

### macOS e Linux

```sh
curl -LsSf https://f-office.org/install.sh | sh
```

### Windows (PowerShell)

```powershell
iex (irm https://f-office.org/install.ps1)
```

### Rust (`cargo-binstall` ou `cargo`)

```sh
cargo binstall f-office-cli
# ou compile a partir do código-fonte:
cargo install f-office-cli
```

## Seus primeiros 60 segundos

Crie um documento em branco, leia os endereços de seus blocos, converta-o para PDF e PNG e valide o arquivo:

```sh
# 1. Criar um arquivo .docx em branco
foffice new report.docx --page letter

# 2. Listar parágrafos e tabelas com seus endereços (p1, t1/r1/c1/p1, ...)
foffice read report.docx

# 3. Renderizar para PDF ou PNGs de página
foffice convert report.docx --to pdf --outdir out
foffice convert report.docx --to png --pages 1 --dpi 144 --outdir out

# 4. Validar a estrutura e as referências OOXML
foffice check report.docx
```

## Escolha sua integração

| Superfície                    | Pacote / Comando                                            | Ideal para                                                                                    |
| ----------------------------- | ----------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| **CLI**                       | `foffice`                                                   | Converter `.docx` para PDF/PNG, edições por script, diffs visuais e validação em CI           |
| **Agentes de código (MCP)**   | `foffice mcp --allow .`                                     | Dar ao Claude Code, Cursor ou Codex ferramentas estruturadas de leitura, edição e renderização de Word |
| **Biblioteca Rust**           | `cargo add f-office`                                        | Incorporar layout, exportação de PDF e edição de DOCX diretamente em serviços Rust            |
| **Navegador e React**         | `@f-office/docs-react`, `@f-office/core`                    | Renderizar arquivos `.docx` localmente no navegador com WebAssembly                           |
| **Matriz de recursos**        | [Cobertura de recursos](https://f-office.org/dev/features)  | Consultar o suporte exato a recursos do Word, gráficos, equações e sistemas de escrita        |

## Verifique em relação ao Microsoft Word

Quer conferir como o F-Office renderiza um arquivo `.docx` específico em comparação ao Microsoft Word para Windows? Envie-o no [Fidelity Check](https://f-office.org/check) para uma comparação lado a lado, página por página e pixel a pixel, ou teste a renderização local no navegador com o [F-Office Docs](https://f-office.org/docs).
