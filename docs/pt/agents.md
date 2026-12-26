---
slug: "agents"
title: "Agentes, edição e MCP"
description: "Dê a agentes de programação leitura determinística, edição cirúrgica e verificação visual de documentos Word via MCP ou CLI."
section: "Guias"
order: 3
---

Agentes de programação como Claude Code, Codex, Cursor e Gemini CLI podem usar o F-Office para ler e editar documentos do Word em um computador sem o Microsoft Word. O agente lê os parágrafos e as tabelas de um documento pelos seus endereços e altera apenas os blocos que nomeia. Depois desenha as páginas alteradas para olhar para elas. Todo o resto do arquivo, como os estilos e as imagens, fica como estava. O agente trabalha pelo servidor MCP, `foffice mcp`, ou executa comandos `foffice` em um terminal.

Esta página mostra como conectar um agente por MCP ou instalar a habilidade para agentes. Depois percorre os quatro passos do ciclo de edição habitual e explica por que os endereços são mais seguros do que editar à mão o XML do arquivo.

## Conecte via MCP

`foffice mcp` expõe os comandos do F-Office como ferramentas do Model Context Protocol (MCP) via `stdin`/`stdout`. Passe sempre `--allow <DIR>` para restringir toda leitura e gravação de arquivos ao seu workspace:

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### JSON genérico para clientes MCP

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

### Instale a habilidade para agentes

Você também pode emitir as instruções integradas para agentes que executam o `foffice` diretamente no shell:

```sh
foffice skill
```

## O ciclo read → edit → diff → render

Os agentes funcionam melhor com o F-Office em quatro etapas determinísticas:

1. **Inspecionar a estrutura (`read`):** obtenha endereços de bloco (`p1`, `p2`, `t1/r2/c3/p1`) com `--format agent` ou `--format json`.
2. **Aplicar edições cirúrgicas (`edit`):** envie uma lista JSON de edições direcionadas por endereço. Parágrafos, estilos, cabeçalhos, imagens e partes XML não alterados permanecem intactos.
3. **Verificar o impacto no layout (`diff`):** compare o `.docx` editado com o original para ver quais páginas mudaram de lugar ou transbordaram.
4. **Inspecionar visualmente (`convert`):** renderize as páginas alteradas como PNG (ou retorne-as diretamente pela ferramenta `convert` do MCP quando nenhum caminho de saída for informado) para que agentes multimodais inspecionem as páginas finais com os próprios olhos.

```sh
# 1. Ler a estrutura do documento
foffice read proposal.docx --format json

# 2. Aplicar edições estruturadas em um novo arquivo
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. Verificar quais páginas mudaram
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. Renderizar as páginas atualizadas para inspeção visual
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## Por que endereços estruturados importam

Em vez de reescrever OOXML bruto à mão — o que frequentemente corrompe relacionamentos, estilos ou numeração —, os agentes endereçam blocos diretamente (`t2/r4/c1/p1`), validam o pacote gerado com `foffice check` e verificam a fidelidade visual exata localmente.

Cada chamada aplica limites rígidos de memória e XML, e `--allow DIR` rejeita qualquer caminho fora do sandbox com o código de saída `16`.
