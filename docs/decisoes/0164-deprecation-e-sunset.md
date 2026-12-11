# 0164. `Deprecation` e `Sunset` nos prefixos depreciados

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0044](0044-generate-api.md), [ADR 0012](0012-protecoes-http-padrao.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

A docs/08 §8.4 prevê que versões depreciadas da API emitam os cabeçalhos `Deprecation` e `Sunset`, e o [ADR 0044](0044-generate-api.md) deixou isso para depois. Sem eles, quem consome a API só descobre que a versão vai sair do ar quando ela sai. Os dois cabeçalhos são padrão: `Deprecation` na RFC 9745 e `Sunset` na RFC 8594. Clientes e gateways sabem lê-los e avisar.

## Decisão

1. **`[[web.deprecations]]`**, uma lista de regras na configuração, e não um atributo por action. Uma versão inteira (`/api/v1`) é depreciada de uma vez, e a data muda sem recompilar. Cada regra tem:
   - `path`: o prefixo literal, sem parâmetros (`{id}`), comparado por segmento (`/api/v1` cobre `/api/v1/products`, não `/api/v10`);
   - `since`: a data `AAAA-MM-DD` (UTC) da depreciação, obrigatória;
   - `sunset`: a data de saída, opcional, a partir de `since`;
   - `link`: a página de migração, opcional, `https://` ou `http://`.
2. **Cabeçalhos** em toda resposta do prefixo, inclusive as de erro e as do limite de requisições:
   - `Deprecation: @<segundos desde 1970>`, a data estruturada da RFC 9745;
   - `Sunset` com a data HTTP da meia-noite UTC (`Wed, 30 Jun 2027 00:00:00 GMT`);
   - `Link: <url>; rel="deprecation"`, somado a outros `Link` que a action tenha posto.

   Com prefixos aninhados, vale o mais longo.
3. **No OpenAPI,** as operações cujo caminho está num prefixo depreciado saem com `deprecated: true`, no documento servido e no `openapi.json` do `rors contracts`. O gerador de cliente e a documentação mostram o aviso antes da primeira chamada.
4. **Na camada `Security`,** que já decora toda resposta. Os cabeçalhos são montados no boot. Sem regras, a camada não copia nem o path, e o teto de alocações do `rors-bench` ([ADR 0062](0062-alocacoes-por-requisicao.md)) não muda.
5. **Validação no carregamento** (`RORS-CFG-002`): path que começa com `/` (sem `?`, `#`, espaços nem parâmetros `{..}`, que nunca casariam com o path real), datas que existem no calendário, `sunset` a partir de `since` e link sem espaços nem `<>"`. Uma regra inválida impede o boot, e nenhum valor da configuração gera um cabeçalho malformado.
6. **A rota continua respondendo** depois do `sunset`. O cabeçalho avisa, e tirar a versão do ar é remover as actions. Recusar sozinho (`410 Gone`) numa data seria uma indisponibilidade agendada sem deploy.
7. **Fora deste incremento:**
   - `deprecated` por action no `#[action]` (chegou no [ADR 0334](0334-depreciacao-por-action.md));
   - o aviso no `rors routes` (chegou no [ADR 0328](0328-depreciacao-no-rors-routes.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Atributo por action (`#[action(.., sunset = "..")]`) | Depreciar uma versão exigiria tocar cada action e recompilar para mudar a data; fica para quando houver o caso de uma action só |
| `410 Gone` automático depois do `sunset` | O relógio do servidor tiraria uma rota do ar sem deploy nem revisão |
| `Deprecation: true` (rascunho antigo) | A RFC 9745 publicou o formato com a data (`@<segundos>`); `true` não diz desde quando |
| Uma camada própria | Uma alocação a mais por requisição em toda rota, com ou sem regras |

## Consequências

- **Positivas:**
  - uma versão da API anuncia a depreciação e a data de saída em toda resposta e no OpenAPI, sem mudar as actions;
  - o padrão (lista vazia) não muda nada nem custa nada.
- **Negativas e riscos:**
  - os cabeçalhos são por prefixo de path, não por action; uma action fora do prefixo, numa versão depreciada, não é coberta.
- **Migração e compatibilidade:**
  - chave nova (`web.deprecations`), vazia por padrão.
