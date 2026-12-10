# 0255. N+1 por fatia no dashboard Banco

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0084](0084-contador-de-n-mais-1.md), [ADR 0252](0252-action-e-fatia-nas-metricas-http.md), [ADR 0254](0254-paineis-por-fatia.md)

## Contexto

O ADR 0252 pôs `rors_slice` também no contador `rors_db_n_plus_one_total`, e o ADR 0254 levou a fatia aos painéis HTTP da Visão geral. O dashboard Banco mostrava os N+1 só por rota. Num app com muitas rotas, a pergunta "qual parte do domínio tem N+1" pedia somar as rotas de cabeça.

## Decisão

1. **O dashboard Banco ganha o painel "Prováveis N+1, por fatia":** `sum by (rors_slice) (increase(rors_db_n_plus_one_total{…,rors_slice!=""}[…]))`, ao lado do painel por rota, que continua igual.
2. **Só as séries com fatia entram,** como no ADR 0254; o N+1 de uma rota fora de `features::<fatia>::` segue no painel por rota.
3. **Fora deste incremento:** a variável `slice` para filtrar os painéis por rota, que mudaria todas as consultas dos dashboards (na Visão geral, chegou no ADR 0256).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Trocar o painel por rota pelo por fatia | A rota é o que leva ao código com N+1; a fatia mostra onde ele se concentra. Os dois respondem perguntas diferentes |

## Consequências

- **Positivas:** o dashboard Banco mostra em que fatia os N+1 se concentram.
- **Negativas:** um `database.json` já gerado não ganha o painel: o gerador não sobrescreve. Apague o arquivo e rode `rors g monitoring --grafana`.

## Verificação

- O teste `the_database_dashboard_counts_the_n_plus_one_by_slice` (`rors-cli/src/monitoring/grafana.rs`) confere a consulta e a legenda.
- O `rors g monitoring --grafana` num projeto gerado gravou, na `database.json`:
  ```text
  sum by (rors_slice) (increase(rors_db_n_plus_one_total{job="genver2",rors_slice!=""}[$__rate_interval]))
  ```
