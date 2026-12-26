---
slug: "cli"
title: "Referência da CLI"
description: "Guia completo da CLI do F-Office: comandos, endereços de bloco, formatos de saída, configuração e códigos de saída."
section: "Referência"
order: 2
---

`foffice` é a ferramenta de linha de comando do F-Office. Ela cria arquivos do Word (`.docx`) novos, lê e edita os existentes, converte-os para PDF ou PNG e compara dois arquivos página por página. Ela também verifica a estrutura de um arquivo e serve uma prévia local no navegador, e `foffice mcp` a executa como servidor MCP para agentes de programação. Para a mesma entrada, ela sempre dá a mesma saída, então você pode usá-la em scripts e em CI.

Esta página lista cada comando com exemplos. Depois explica os endereços de bloco e os formatos de saída, e termina com os códigos de saída. Um endereço de bloco, como `p12` ou `t2/r4/c1`, nomeia um parágrafo, uma tabela, uma linha ou uma célula de um documento.

## Comandos

| Comando                  | Finalidade                                                                                       |
| ------------------------ | ------------------------------------------------------------------------------------------------ |
| `foffice new <file>`     | Cria um documento `.docx` em branco válido (`--page letter` ou `a4`)                             |
| `foffice read <file>`    | Exibe parágrafos e tabelas com seus endereços de bloco (`--at <addr>`)                           |
| `foffice edit <file>`    | Aplica uma lista de edições em JSON de forma limpa, preservando o XML não alterado do pacote     |
| `foffice convert <file>` | Exporta páginas para PDF (`--to pdf`) ou PNG (`--to png --dpi 144 --pages 1-3`)                  |
| `foffice diff <a> <b>`   | Renderiza ambos os arquivos e relata exatamente quais regiões de página mudaram                  |
| `foffice check <file>`   | Valida esquemas OOXML, relacionamentos e integridade do pacote                                   |
| `foffice config`         | Mostra as configurações ativas de layout, impressora, fuso horário e fontes                      |
| `foffice serve`          | Sobe uma prévia local do F-Office Docs no navegador para documentos em disco                     |
| `foffice mcp`            | Expõe os comandos do `foffice` como ferramentas do Model Context Protocol via stdio              |
| `foffice skill`          | Exibe ou instala o guia de habilidades do F-Office para agentes de programação com IA            |
| `foffice update`         | Verifica ou instala a versão publicada mais recente da CLI                                       |

## Exemplos comuns

```sh
# Converter um documento inteiro para PDF
foffice convert report.docx --to pdf --outdir out

# Renderizar as páginas 2 a 4 como PNGs a 144 DPI
foffice convert report.docx --to png --pages 2-4 --dpi 144 --outdir out

# Inspecionar apenas a segunda tabela em JSON
foffice read report.docx --at t2 --format json

# Comparar duas revisões visualmente e sair com código 1 se alguma página diferir
foffice diff v1.docx v2.docx --outdir diff-out

# Sobrescrever um valor de configuração de layout em uma única execução
foffice convert report.docx --to pdf --set printer.dots_per_inch=1200
```

## Endereços de bloco

Cada parágrafo, tabela, linha e célula no corpo do documento tem um endereço baseado em 1:

```text
p12                  12º parágrafo do corpo
t2                   2ª tabela do corpo
t2/r4/c1             1ª célula da 4ª linha da tabela 2
t2/r4/c1/p1          1º parágrafo dentro dessa célula
t2/r4/c1/t1/r1/c1/p1 Parágrafo de uma tabela aninhada dentro de uma célula
```

Gramática:

```text
block = "p" N | "t" N ["/r" N ["/c" N ["/" block]]]
```

As páginas também são numeradas a partir de 1 em todas as flags (`--pages 1-3`) e saídas.

## Formatos de saída (`--format`)

Os dados são sempre gravados em `stdout`; dicas, avisos e erros vão para `stderr`.

| Modo    | Comportamento                                                                                                                                                                                                    |
| ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `human` | Linhas legíveis; padrão em terminais interativos                                                                                                                                                                 |
| `agent` | Valores separados por tabulação sem truncamento com linha de cabeçalho; selecionado automaticamente quando variáveis de ambiente de agentes (`CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `AI_AGENT`, etc.) estão presentes |
| `json`  | Um único valor JSON em `stdout` e avisos/erros em linhas JSON em `stderr`                                                                                                                                        |
| `quiet` | Apenas endereços ou caminhos de arquivos gravados, um por linha, sem avisos                                                                                                                                      |

## Códigos de saída

| Código | Significado                                                                       |
| ------ | --------------------------------------------------------------------------------- |
| `0`    | Sucesso                                                                           |
| `1`    | `diff` encontrou páginas alteradas, adicionadas ou removidas, ou `check` acusou um erro |
| `2`    | Uso inválido da CLI, flag, intervalo de páginas ou endereço                       |
| `3`    | Não foi possível ler o arquivo de entrada                                         |
| `4`    | A entrada não é um pacote `.docx` válido ou não pôde ser diagramada               |
| `5`    | Nenhuma fonte encontrada em uma compilação sem fontes abertas embutidas           |
| `6`    | Não foi possível ler uma pasta informada em `--fonts`                             |
| `7`    | O arquivo de saída já existe e `--overwrite` não foi passado                      |
| `8`    | Não foi possível gravar o arquivo ou a pasta de saída                             |
| `9`    | `--pages` referenciou uma página além do final do documento                       |
| `10`   | `--at` indicou um endereço de bloco inexistente no documento                      |
| `11`   | Falha na renderização para PDF ou PNG                                             |
| `12`   | Falha ao carregar o perfil de layout ou o ambiente de fontes                      |
| `13`   | A lista de edições não era um JSON válido ou continha uma operação inválida       |
| `14`   | Não foi possível aplicar a edição ou o documento resultante não abriu             |
| `15`   | Um limite de segurança foi excedido (por exemplo, `--dpi` acima de 600)           |
| `16`   | O caminho solicitado ficou fora das pastas permitidas por `--allow`               |
| `17`   | Falha em requisição de rede ou download de versão                                 |
