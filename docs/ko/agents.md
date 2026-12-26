---
slug: "agents"
title: "에이전트, 편집 및 MCP"
description: "MCP 또는 CLI를 통해 AI 코딩 에이전트에 결정론적인 Word 읽기, 정밀 편집, 시각적 검증 기능을 제공합니다."
section: "가이드"
order: 3
---

Claude Code, Codex, Cursor, Gemini CLI 같은 코딩 에이전트는 F-Office를 사용해 Microsoft Word가 없는 컴퓨터에서 Word 문서를 읽고 편집할 수 있습니다. 에이전트는 문서의 문단과 표를 주소로 읽고, 지정한 블록만 바꿉니다. 그다음 바뀐 페이지를 그려서 확인합니다. 스타일과 이미지 등 파일의 나머지 부분은 그대로 남습니다. 에이전트는 MCP 서버 `foffice mcp`를 통해 작업하거나 셸에서 `foffice` 명령어를 실행합니다.

이 페이지에서는 MCP로 에이전트를 연결하는 방법과 에이전트 스킬을 설치하는 방법을 보여 줍니다. 이어서 일반적인 편집 루프의 네 단계를 따라가고, 파일의 XML을 직접 편집하는 것보다 주소를 쓰는 것이 더 안전한 이유를 설명합니다.

## MCP로 연결하기

`foffice mcp`는 F-Office 명령어를 `stdin`/`stdout` 기반 Model Context Protocol(MCP) 도구로 노출합니다. 모든 파일 읽기·쓰기를 작업 공간으로 제한하려면 반드시 `--allow <DIR>`를 전달하세요.

### Claude Code

```sh
claude mcp add foffice -- foffice mcp --allow .
```

### 일반 MCP 클라이언트 JSON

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

### 에이전트 스킬 설치

셸에서 `foffice`를 직접 실행하는 에이전트를 위해 내장 스킬 가이드를 출력할 수도 있습니다.

```sh
foffice skill
```

## read → edit → diff → render 루프

에이전트는 F-Office와 함께 다음 4단계의 결정론적 흐름으로 작업할 때 가장 효과적입니다.

1. **구조 검사 (`read`):** `--format agent` 또는 `--format json`으로 블록 주소(`p1`, `p2`, `t1/r2/c3/p1`)를 가져옵니다.
2. **정밀 편집 적용 (`edit`):** 주소를 지정한 JSON 편집 목록을 전달합니다. 수정하지 않은 문단, 스타일, 머리글, 이미지, XML 파트는 변경 없이 그대로 보존됩니다.
3. **레이아웃 영향 확인 (`diff`):** 수정된 `.docx`를 원본과 비교해 어떤 페이지가 밀리거나 넘쳤는지 확인합니다.
4. **시각적 검사 (`convert`):** 변경된 페이지를 PNG로 렌더링하여(출력 경로를 생략하면 MCP `convert` 도구가 이미지를 직접 반환) 멀티모달 에이전트가 최종 페이지를 직접 눈으로 확인할 수 있게 합니다.

```sh
# 1. 문서 구조 읽기
foffice read proposal.docx --format json

# 2. 구조화된 편집을 새 파일에 적용
foffice edit proposal.docx --out proposal-v2.docx --edits edits.json

# 3. 변경된 페이지 확인
foffice diff proposal.docx proposal-v2.docx --outdir diff-check

# 4. 시각적 검사를 위해 수정된 페이지 렌더링
foffice convert proposal-v2.docx --to png --pages 1-2 --dpi 144 --outdir preview
```

## 구조화된 주소가 중요한 이유

원시 OOXML XML을 직접 다시 작성하면 관계(relationships), 스타일, 번호 매기기가 손상되기 쉽습니다. 구조화된 주소를 사용하면 에이전트가 블록을 직접 지정(`t2/r4/c1/p1`)하고, `foffice check`로 출력 패키지를 검증하며, 로컬에서 정확한 시각적 충실도를 확인할 수 있습니다.

모든 호출은 메모리 및 XML 제한을 강제하며, `--allow DIR`은 샌드박스 외부 경로 접근을 종료 코드 `16`으로 차단합니다.
