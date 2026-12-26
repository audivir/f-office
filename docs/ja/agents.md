---
slug: "agents"
title: "エージェント・編集・MCP"
description: "MCP または CLI を通じて、AI コーディングエージェントに決定論的な Word 読み取り、精密な編集、視覚的検証機能を提供します。"
section: "ガイド"
order: 3
---

Claude Code、Codex、Cursor、Gemini CLI などのコーディングエージェントは、F-Office を使って、Microsoft Word のないマシンで Word ドキュメントを読み取り、編集できます。エージェントはドキュメントの段落と表をアドレスで読み取り、指定したブロックだけを変更します。そのあと変更したページを描画して確認します。スタイルや画像など、ファイルのほかの部分はそのまま残ります。エージェントは MCP サーバー `foffice mcp` を通して作業するか、シェルで `foffice` コマンドを実行します。

このページでは、MCP でエージェントを接続する方法と、エージェントスキルをインストールする方法を説明します。続いて、よく使う編集ループの 4 つの手順をたどり、ファイルの XML を手で編集するよりアドレスを使うほうが安全な理由を説明します。

## MCP 経由で接続する

`foffice mcp` は F-Office のコマンドを `stdin`/`stdout` 経由の Model Context Protocol（MCP）ツールとして公開します。すべてのファイル読み書きをワークスペース内に制限するため、必ず `--allow <DIR>` を指定してください。

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### 汎用 MCP クライアント JSON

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

### エージェントスキルをインストール

シェルから直接 `foffice` を操作するエージェント向けに、組み込みのスキル指示を出力することもできます。

```sh
foffice skill
```

## read → edit → diff → render ループ

エージェントは F-Office を使って次の 4 つの決定論的なステップで作業するのが最も効果的です。

1. **構造を検査する（`read`）：** `--format agent` または `--format json` を使ってブロックアドレス（`p1`、`p2`、`t1/r2/c3/p1`）を取得します。
2. **精密な編集を適用する（`edit`）：** アドレスを指定した JSON 編集リストを渡します。変更対象外の段落、スタイル、ヘッダー、画像、XML パーツはそのまま保持されます。
3. **レイアウトへの影響を確認する（`diff`）：** 編集後の `.docx` を元のファイルと比較し、どのページがずれたり溢れたりしたかを確認します。
4. **視覚的に検査する（`convert`）：** 変更されたページを PNG としてレンダリングし（出力パスを省略した場合は MCP の `convert` ツールから直接返されます）、マルチモーダルエージェントが最終ページを直接目で確認できるようにします。

```sh
# 1. ドキュメント構造を読み取る
foffice read proposal.docx --format json

# 2. 構造化された編集を新しいファイルに適用する
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. 変更されたページを確認する
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. 視覚的検査のために更新されたページをレンダリングする
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## 構造化アドレスが重要な理由

生の OOXML XML を手作業で書き換えると、リレーションシップ、スタイル、箇条書き番号などが破損しがちです。構造化アドレスを使えば、エージェントはブロックを直接指定（`t2/r4/c1/p1`）し、`foffice check` で出力パッケージを検証したうえで、ローカル環境で正確な視覚的再現性を確認できます。

すべての呼び出しでメモリおよび XML の上限が強制され、`--allow DIR` によりサンドボックス外のパスは終了コード `16` で拒否されます。
