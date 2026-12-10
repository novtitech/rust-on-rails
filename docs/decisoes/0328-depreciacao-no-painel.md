# 0328. Depreciação no painel `/_rors`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0327](0327-depreciacao-no-rors-routes.md), [ADR 0164](0164-deprecation-e-sunset.md), [ADR 0035](0035-painel-de-desenvolvimento.md), [docs/10](../10-observabilidade.md)

## Contexto

O [ADR 0327](0327-depreciacao-no-rors-routes.md) marcou no `rors routes` as rotas de um prefixo de `[[web.deprecations]]`, mas deixou de fora o painel de desenvolvimento. O painel mostra a mesma tabela de rotas, e o `/_rors/api/routes` promete o formato do `rors routes --json`. Sem a marca, as duas visões da mesma tabela discordam.

## Decisão

1. **O painel recebe as rotas já marcadas**, com a mesma regra do `rors routes` e dos cabeçalhos: vale a de prefixo mais longo, comparada por segmento. A marcação roda uma vez no boot, junto com a montagem do painel.
2. **No `/_rors/api/routes`**, cada rota coberta ganha `deprecated` com `since` e, se houver, `sunset`, igual ao `rors routes --json`.
3. **No HTML**, a célula do caminho termina com `depreciada desde 2026-12-01, sai em 2027-06-30` (ou só `desde`) num `<span class="warn">`, escapado como o resto do painel.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma coluna própria | Fica vazia na maioria dos apps; o aviso junto do caminho só aparece quando há regra |
| Calcular a cada visita | As regras não mudam sem reiniciar; marcar no boot evita trabalho por requisição |

## Consequências

- **Positivas:**
  - o painel, o `rors routes` e os cabeçalhos mostram as mesmas datas.
- **Negativas e riscos:**
  - nenhum além do texto a mais na tabela.
- **Migração e compatibilidade:**
  - campo novo e opcional no JSON do painel.
- **Fora deste incremento:**
  - `deprecated` por action no `#[action]` (continua do [ADR 0164](0164-deprecation-e-sunset.md)).
