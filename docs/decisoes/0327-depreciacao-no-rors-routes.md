# 0327. Depreciação no `rors routes`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0164](0164-deprecation-e-sunset.md), [docs/07](../07-cli.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O [ADR 0164](0164-deprecation-e-sunset.md) pôs os cabeçalhos `Deprecation` e `Sunset` nas respostas dos prefixos de `[[web.deprecations]]` e marcou as operações no OpenAPI, mas deixou de fora o aviso no `rors routes`. Quem lê a tabela de rotas, ou o agente que chama o `routes_list` do MCP (que lê o `routes --json`), não sabe quais rotas vão sair do ar nem quando, a não ser fazendo uma requisição ou abrindo o OpenAPI.

## Decisão

1. **`RouteInfo.deprecated`**: um `RouteDeprecation` com `since` e, quando a regra tem, `sunset`, as datas `AAAA-MM-DD` como estão na configuração. Vale a regra de prefixo mais longo, a mesma que monta os cabeçalhos, e a comparação é por segmento (`/api/v1` não cobre `/api/v10`).
2. **No `--json`**, o campo `deprecated` só aparece nas rotas cobertas: `{"since": "2026-12-01", "sunset": "2027-06-30"}`. As outras saem como antes.
3. **Na tabela**, a linha da rota termina com `⚠ depreciada desde 2026-12-01, sai em 2027-06-30` (ou só `desde`, sem `sunset`). O comando continua saindo com `0`: depreciar é um aviso, não um erro.
4. **`App::route_infos()`**: as rotas como o `rors routes` as mostra, já marcadas. `RouteTable::infos()` continua sem configuração e sem a marca.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma coluna `DEPRECIADA` fixa | Ocupa largura em todo app, e a maioria não tem regra; o aviso no fim da linha só aparece quando há |
| Marcar em `RouteTable::infos()` | A tabela não conhece a configuração; passá-la mudaria a assinatura usada pelo painel e pelos contratos |
| Sair com código diferente de `0` quando há rota depreciada | Quebraria scripts que listam as rotas; o `sunset` é informação, não falha |

## Consequências

- **Positivas:**
  - a tabela de rotas e o `routes_list` do MCP mostram o que vai sair do ar e quando, com as mesmas regras dos cabeçalhos.
- **Negativas e riscos:**
  - o painel `/_rors` ainda lista as rotas sem a marca (chegou no [ADR 0328](0328-depreciacao-no-painel.md)).
- **Migração e compatibilidade:**
  - campo novo e opcional no `routes --json`; `RouteInfo` já era `#[non_exhaustive]`.
- **Fora deste incremento:**
  - `deprecated` por action no `#[action]` (continua do [ADR 0164](0164-deprecation-e-sunset.md));
  - a marca no painel `/_rors` (chegou no [ADR 0328](0328-depreciacao-no-painel.md)).
