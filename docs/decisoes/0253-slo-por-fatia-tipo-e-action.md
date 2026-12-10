# 0253. SLO por fatia, tipo e action

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0219](0219-slos-como-codigo.md), [ADR 0252](0252-action-e-fatia-nas-metricas-http.md), [docs/10 §10.8](../10-observabilidade.md#108-slos-como-código)

## Contexto

O ADR 0219 recusava `match.slice`, `match.kind` e `match.action` em `config/slo.toml`, porque o `/metrics` não publicava a fatia nem a action. O ADR 0252 acrescentou os rótulos `rors_slice` e `rors_action`. Um SLO de uma fatia inteira ainda exigia listar as rotas dela à mão, e a lista ficava velha a cada rota nova.

## Decisão

1. **`match` aceita três campos novos,** que somam condições às de `routes` e `method`:
   - `slice = "orders"`: o rótulo `rors_slice`, a fatia em `src/features/`. Aceita minúsculas, dígitos e `_`, sem começar por dígito;
   - `action = "products.show"`: o rótulo `rors_action`, o nome da coluna NOME de `rors routes`. Aceita letras, dígitos, `_`, `.` e `-`;
   - `kind = "query"` ou `"command"`: os métodos do tipo, os mesmos do `HttpMethod::kind` do framework (`GET|HEAD|OPTIONS` e `POST|PUT|PATCH|DELETE`).
2. **`kind` e `method` não andam juntos:** os dois escolhem os métodos, e o SLO que traz os dois é recusado com a mensagem "use um dos dois".
3. **Os valores entram na consulta PromQL entre aspas.** Por isso só os caracteres acima são aceitos, como já valia para as rotas, e um valor com aspas ou chaves é recusado.
4. **Todas as saídas mudam juntas:** as regras do Prometheus, o `PrometheusRule`, o dashboard `slo.json` e a análise do canary (ADR 0237) usam o mesmo seletor.
5. **Fora deste incremento:**
   - listas em `slice` e `action`; `routes` continua sendo a forma de juntar rotas;
   - conferir, na geração, que a fatia e a action existem: isso pediria compilar o app, e um nome errado produz um SLO sem requisições, que o dashboard mostra vazio;
   - o bloqueio de deploy por error budget (`deploy.guard = "slo"`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `action` pelo caminho do handler (`catalog::list_products`), como o exemplo antigo do docs/10 | O `/metrics` publica o nome da rota, o mesmo de `rors routes` e dos helpers de URL |
| Resolver `slice` e `action` para rotas na geração | A regra ficaria velha quando uma rota mudasse, e a geração precisaria compilar o app |
| `kind` junto com `method`, valendo a interseção | Um dos dois sempre sobra ou contradiz o outro; recusar é mais claro |

## Consequências

- **Positivas:**
  - um SLO cobre a fatia inteira, e as rotas novas entram sem mudar o `slo.toml`;
  - o exemplo do docs/10 §10.8 passa a valer, com o nome da action e um limite de latência que o histograma publica.
- **Negativas:**
  - uma fatia ou action com o nome errado gera um SLO sem dados, sem erro na geração.

## Verificação

- O teste `a_slo_selects_by_slice_kind_and_action_labels` (`rors-cli/src/monitoring/slo.rs`) confere os seletores das regras.
- O teste `bad_slos_are_refused_with_a_message_that_says_how_to_fix` confere a fatia e a action inválidas, inclusive com aspas e chaves, o tipo desconhecido e `kind` com `method`.
- O `rors g monitoring --slo` num projeto gerado, com `match = { slice = "orders", kind = "command" }`, gravou:
  ```text
  sum(rate(http_server_request_duration_seconds_count{job="genver2",http_request_method=~"POST|PUT|PATCH|DELETE",rors_slice="orders",http_response_status_code=~"5.."}[5m]))
  ```
