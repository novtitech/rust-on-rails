# 0220. Dashboard de SLOs e error budget no `--slo`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0219](0219-slos-como-codigo.md), [docs/10 §10.7](../10-observabilidade.md#107-grafana)

## Contexto

O ADR 0219 gera os alertas de burn rate dos SLOs, mas quem recebe o alerta não tinha onde ver quanto do error budget resta e em que ritmo ele cai. A docs/10 §10.7 planeja "SLOs e error budget" no dashboard da visão geral. Os dashboards do ADR 0218 não conhecem os SLOs, que ficam em `config/slo.toml`.

## Decisão

1. **`rors generate monitoring --slo`** cria também `deploy/monitoring/grafana/dashboards/slo.json`, ao lado dos outros dashboards, e o provisionamento do ADR 0218 já o carrega. Quem não usa o Grafana ignora o arquivo.
2. **Painéis**, com uma série por SLO e a legenda com o nome do SLO:
   - error budget restante, como número e ao longo do tempo (`slo:error_budget:remaining`);
   - burn rate em 1h, 6h e 3d: o erro na janela dividido pelo budget do SLO, que o gerador conhece; 1 gasta o budget exatamente na janela do SLO;
   - fração de requisições ruins na janela de cada SLO.
3. **Só séries gravadas:** os painéis leem as regras de `slo-rules.yml`, com o mesmo `job` e `slo`; um teste confere que toda consulta lê uma regra gravada pelo arquivo.
4. **Sem limite de 26 séries:** os `refId` seguem `A` a `Z` e depois `R26`, `R27`…, para os 50 SLOs permitidos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Painéis de SLO no dashboard da visão geral | A visão geral nasce no `--grafana`, sem os SLOs; um arquivo à parte é gerado e apagado com as regras |
| Variável `slo` no dashboard, com o budget numa regra gravada | Mais uma série por SLO no Prometheus só para o painel; o gerador já conhece o budget |
| Gerar o `slo.json` só com `--slo --grafana` | Quem gerou o `--grafana` antes não teria como ganhar o dashboard sem apagar os outros |

## Consequências

- O time vê o error budget e o burn rate dos SLOs ao lado dos alertas.
- Mudar um SLO exige apagar e gerar de novo o `slo.json`, como as regras (o cabeçalho das regras lista os arquivos).
- O dashboard foi conferido como JSON válido e lê só séries gravadas; não foi carregado num Grafana no ambiente desta mudança.
