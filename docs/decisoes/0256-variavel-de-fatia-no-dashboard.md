# 0256. Variável de fatia na Visão geral

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0252](0252-action-e-fatia-nas-metricas-http.md), [ADR 0254](0254-paineis-por-fatia.md), [ADR 0255](0255-n-mais-1-por-fatia.md)

## Contexto

O ADR 0254 pôs na Visão geral painéis que comparam as fatias. Os painéis por rota, porém, mostravam todas as rotas do app de uma vez. Quem investigava uma fatia não tinha como ver só as rotas dela, e os ADRs 0254 e 0255 deixaram a variável `slice` para depois.

## Decisão

1. **A Visão geral ganha a variável `slice` ("Fatia"),** depois da fonte de dados:
   - os valores vêm de `label_values(http_server_request_duration_seconds_count{job="<app>"}, rors_slice)`;
   - aceita várias fatias de uma vez;
   - o padrão é "All".
2. **Toda consulta do histograma HTTP da Visão geral filtra por `rors_slice=~"$slice"`.** Isso vale para os painéis por rota, por status, por fatia e de latência do app.
3. **"All" vale `.*`,** que casa também as séries sem `rors_slice`: as requisições sem rota (`404`) e as actions fora de `features::<fatia>::`. Assim o dashboard aberto sem escolher fatia mostra o mesmo que antes.
4. **O painel de requisições em andamento não filtra:** `http_server_active_requests` não tem o rótulo, e uma fatia escolhida o deixaria vazio.
5. **Os demais dashboards não ganham a variável:** o Banco, os Jobs e o Runtime não têm o rótulo, fora o N+1 por fatia, que já agrupa por ele (o Banco a ganhou no [ADR 0322](0322-variavel-de-fatia-no-banco.md), para os painéis de N+1).
6. **Fora deste incremento:** a variável no dashboard Banco, para o painel de N+1 por rota (chegou no [ADR 0322](0322-variavel-de-fatia-no-banco.md), com os valores do histograma HTTP).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| "All" como a lista das fatias (sem `allValue`) | Deixaria de fora as séries sem fatia, e o dashboard sem escolha mostraria menos do que antes |
| Uma variável `route` | As rotas são muitas e a fatia já as agrupa pelo domínio |

## Consequências

- **Positivas:**
  - escolher uma fatia mostra a taxa, os erros e a latência só das rotas dela;
  - os links entre os dashboards já levam as variáveis (`includeVars`).
- **Negativas:**
  - uma `overview.json` já gerada não ganha a variável: o gerador não sobrescreve. Apague o arquivo e rode `rors g monitoring --grafana`.

## Verificação

- O teste `the_overview_filters_every_http_query_by_the_slice_variable` (`rors-cli/src/monitoring/grafana.rs`) confere:
  - a variável e o `allValue`;
  - o filtro em toda consulta do histograma HTTP;
  - a falta dele no painel sem o rótulo;
  - que os outros dashboards não têm a variável.
- O `rors g monitoring --grafana` num projeto gerado gravou:
  ```text
  label_values(http_server_request_duration_seconds_count{job="genver2"}, rors_slice)
  sum by (http_route) (rate(http_server_request_duration_seconds_count{job="genver2",rors_slice=~"$slice"}[$__rate_interval]))
  ```
