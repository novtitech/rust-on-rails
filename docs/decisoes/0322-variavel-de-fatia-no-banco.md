# 0322. Variável de fatia no dashboard Banco

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10](../10-observabilidade.md), [ADR 0255](0255-n-mais-1-por-fatia.md), [ADR 0256](0256-variavel-de-fatia-no-dashboard.md)

## Contexto

O `rors g monitoring --grafana` gera o dashboard Banco com dois painéis de N+1 (ADR 0255):
- "Prováveis N+1, por rota" mostrava as rotas do app inteiro;
- "Prováveis N+1, por fatia" agrupava pelo `rors_slice`.

A Visão geral ganhou a variável `slice` no ADR 0256, que deixou a do Banco de fora. Quem investigava uma fatia via, no painel por rota, as rotas de todas as outras. Era preciso adivinhar quais eram da fatia pelo caminho. O contador `rors_db_n_plus_one_total` já traz o rótulo `rors_slice`.

## Decisão

1. **O dashboard Banco ganha a mesma variável `slice` ("Fatia") da Visão geral,** depois da fonte de dados:
   - várias fatias de uma vez, e "All" (`.*`) por padrão;
   - os valores vêm do histograma HTTP (`label_values(http_server_request_duration_seconds_count{job="<app>"}, rors_slice)`), e não do contador de N+1. Assim a lista mostra toda fatia que recebe requisições, também a que nunca teve N+1, e é a mesma nos dois dashboards.
2. **Os dois painéis de N+1 filtram por `rors_slice=~"$slice"`:**
   - o "por rota" com "All" casa também as séries sem fatia e mostra o mesmo que antes;
   - o "por fatia" continua sem as séries sem fatia (`rors_slice!=""`).
3. **Os demais painéis do Banco não filtram:** as séries do pool e das operações (`db_client_*`) não têm o rótulo, e uma fatia escolhida os deixaria vazios.
4. **Os dashboards Jobs e Runtime continuam sem a variável,** pelo mesmo motivo.
5. **Projetos existentes:** o gerador não reescreve os dashboards; quem quer a variável gera de novo depois de apagar o `database.json`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Os valores de `label_values(rors_db_n_plus_one_total, rors_slice)` | A lista ficaria vazia num app sem N+1, e as fatias mudariam de um dashboard para o outro |
| Filtrar também o pool e as operações | As séries não têm o rótulo; o filtro esvaziaria os painéis |

## Consequências

- **Positivas:**
  - o painel de N+1 por rota mostra só as rotas da fatia investigada.
- **Negativas:**
  - um dashboard Banco já provisionado só ganha a variável se for gerado de novo.

## Verificação

- **Testes unitários** (`rors-cli/src/monitoring/grafana.rs`):
  - `the_database_dashboard_filters_the_n_plus_one_by_the_slice_variable` confere:
    - a variável igual à da Visão geral;
    - o filtro nos dois painéis de N+1;
    - nenhum `$slice` nas séries sem o rótulo;
  - `the_database_dashboard_counts_the_n_plus_one_by_slice` passa a conferir o filtro no painel por fatia.
- **Num projeto gerado,** o `rors g monitoring --grafana` escreveu o `deploy/monitoring/grafana/dashboards/database.json` com as variáveis `datasource` e `slice` e as consultas:
  ```text
  sum by (http_route) (increase(rors_db_n_plus_one_total{job="genkeda",rors_slice=~"$slice"}[$__rate_interval]))
  sum by (rors_slice) (increase(rors_db_n_plus_one_total{job="genkeda",rors_slice=~"$slice",rors_slice!=""}[$__rate_interval]))
  ```
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem a variável no Banco;
  - o painel por rota sem o filtro;
  - o painel por fatia sem o filtro.
