# ADR 0132: `rors ai report`, o resumo de proveniência pelos trailers

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 §14.7 prevê que commits feitos por agentes carregam trailers (`Co-Authored-By`, `AI-Session`) e que o `rors ai report` resume o que foi gerado por IA, revisado e aprovado por humanos, para compliance. As zonas protegidas ([ADR 0129](0129-zonas-protegidas.md)) já usam o trailer `Approved-By:`. Faltava o resumo.

## Decisão

`rors ai report [--since <ref>] [--json]` lê o `git log` (sem merges, só commits que mudam a pasta do projeto) de `<ref>..HEAD`, ou de todo o histórico sem `--since`, e conta:

- **Com IA:** commit com `AI-Session:` ou com `Co-Authored-By:` de um agente conhecido. A lista é fixa e casa trechos do coautor sem diferenciar maiúsculas: `claude`, `anthropic.com`, `copilot`, `cursor`, `codex`, `openai.com`, `gemini`, `aider`, `devin`. Outro agente se identifica com `AI-Session:`.
- **Revisados:** commits com IA que têm `Reviewed-By:` ou `Approved-By:`.
- **Aprovados:** commits com IA que têm `Approved-By:`.
- **Por agente:** o nome antes do e-mail no `Co-Authored-By:`; só `AI-Session:` conta como "não identificado".
- **Sem revisão:** os commits com IA sem nenhum dos dois trailers, do mais novo ao mais antigo, até 50 (a contagem segue completa).

A referência do `--since` não pode começar com `-` nem conter `..`, para não virar opção ou intervalo do `git`. O comando só informa e sai com 0; quem quiser barrar usa as zonas protegidas.

## Alternativas consideradas

- **Lista de agentes configurável em `[ai]`:** adiada. O `AI-Session:` já cobre agentes fora da lista sem mais uma chave.
- **Falhar quando houver commit com IA sem revisão:** a garantia de revisão é a do PR e a das zonas protegidas; um relatório que falha viraria uma etapa de verify paralela.
- **Ferramenta MCP:** adiada. O relatório serve a humanos e ao CI, e o agente não precisa dele para trabalhar.

## Consequências

- Os trailers são texto: o relatório mostra o que os commits declaram, e não prova quem escreveu o código. A garantia continua sendo a revisão do PR.
- Um commit de IA sem trailer conta como humano. As skills e o `AGENTS.md` pedem o `Co-Authored-By:`.
- O formato JSON (`tool: "ai.report"` com `report.range`, `commits`, `ai`, `ai_reviewed`, `ai_approved`, `agents`, `unreviewed`) é contrato.
