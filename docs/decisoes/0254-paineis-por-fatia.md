# 0254. Painéis por fatia no dashboard Visão geral

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0252](0252-action-e-fatia-nas-metricas-http.md), [docs/10 §10.7](../10-observabilidade.md#107-grafana)

## Contexto

O docs/10 §10.7 planeja painéis por fatia, e o ADR 0218 os deixou para depois porque o `/metrics` não publicava a fatia. O ADR 0252 acrescentou o rótulo `rors_slice` ao histograma HTTP. A Visão geral agrupava só por rota, e um app com dezenas de rotas não mostrava qual parte do domínio estava lenta ou falhando.

## Decisão

1. **A Visão geral ganha três painéis por fatia,** depois dos painéis por rota:
   - "Requisições por segundo, por fatia": `sum by (rors_slice) (rate(…_count))`;
   - "Fração de 5xx, por fatia": os `5xx` sobre o total, por fatia;
   - "Latência p95, por fatia": `histogram_quantile(0.95, sum by (rors_slice, le) (…))`.
2. **Só as séries com fatia entram** (`rors_slice!=""`). As requisições sem rota e as das actions fora de `features::<fatia>::` ficariam numa série sem nome; elas continuam nos painéis do app inteiro e por rota.
3. **O p95, não o p99:** com o tráfego dividido por fatia, o p99 de uma fatia pequena varia demais.
4. **Os demais dashboards não mudam.** O Banco, os Jobs e o Runtime não têm rótulo de fatia.
5. **Fora deste incremento:**
   - uma variável `slice` no dashboard, para filtrar os painéis por rota (chegou no ADR 0256);
   - o N+1 por fatia no dashboard Banco (chegou no ADR 0255);
   - os links para traces e os dashboards de tempo real, segurança e IA, que dependem de métricas que ainda não existem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um dashboard por fatia | O gerador não conhece as fatias sem compilar o app, e uma fatia nova ficaria de fora até gerar de novo |
| Uma variável `slice` em vez de painéis | Esconde a comparação entre fatias, que é o que o painel por fatia mostra |

## Consequências

- **Positivas:**
  - a Visão geral mostra qual fatia concentra tráfego, erros ou latência;
  - uma fatia nova aparece sem gerar o dashboard de novo.
- **Negativas:**
  - um dashboard já gerado não ganha os painéis: o gerador não sobrescreve. Apague `overview.json` e rode `rors g monitoring --grafana`.

## Verificação

- O teste `the_overview_groups_the_actions_by_slice` (`rors-cli/src/monitoring/grafana.rs`) confere as três consultas e as legendas.
- O `rors g monitoring --grafana` num projeto gerado gravou os três painéis na `overview.json`, que passou a ter 9 painéis.
