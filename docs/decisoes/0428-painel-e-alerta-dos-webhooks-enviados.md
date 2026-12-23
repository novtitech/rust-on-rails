# 0428. Painel e alerta dos webhooks enviados no `rors generate monitoring`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0427](0427-metricas-dos-webhooks-enviados.md), [ADR 0426](0426-webhooks-enviados.md), [docs/07](../07-cli.md), [docs/10](../10-observabilidade.md)

## Contexto

O [ADR 0427](0427-metricas-dos-webhooks-enviados.md) publicou `rors_webhooks_delivered_total{destination}` e `rors_webhooks_failed_total{destination,reason}`. O `rors generate monitoring` gera os painéis do Grafana e as regras do Prometheus a partir das séries que o `/metrics` publica, mas ainda não as usava. A operação teria de montar à mão o painel e o alerta do parceiro fora do ar.

## Decisão

1. **Painel "Webhooks enviados por segundo, por destino" no `jobs.json`, ao lado dos eventos de domínio.** Ele tem duas consultas, somadas nas instâncias:
   - `sum by (destination) (rate(rors_webhooks_delivered_total{..}[$__rate_interval]))`, as entregas;
   - `sum by (destination, reason) (rate(rors_webhooks_failed_total{..}[$__rate_interval]))`, as falhas, com a legenda `destino (motivo)`.
2. **Alerta `RorsWebhooksFailing` (`warning`):**
   - dispara com `sum by (job, destination, reason) (increase(rors_webhooks_failed_total[30m])) > 5`, por 5 minutos;
   - o resumo diz o destino e o motivo;
   - a descrição explica `status` e `private_address` (`RORS-HOOK-002`) e aponta `<app> jobs failed`.

   O limite de partida é o mesmo do `RorsJobsFailing`. O alerta sai nas duas cópias das regras: o `rules.yml` e o `PrometheusRule`.
3. **As séries entram na lista do que o `/metrics` publica.** O teste do gerador exige que painéis e regras citem só essas séries.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Alerta só por destino, sem o motivo | O plantão precisa saber se é o parceiro (`status`), a rede (`timeout`, `tls`) ou a configuração (`private_address`). O motivo muda a ação. |
| Alerta pela fração de falhas | Um destino com pouco tráfego e uma única tentativa ficaria em 100%. Um número absoluto em 30 minutos segue o `RorsJobsFailing`. |
| Painel próprio `webhooks.json` | É um painel só. Ao lado dos jobs, ele fica junto da fila que executa a entrega. |

## Consequências

- **Positivas:** o app que envia webhooks ganha painel e alerta pelo `rors g monitoring`, sem editar nada.
- **Negativas e riscos:**
  - um app sem webhooks enviados tem um painel vazio no `jobs.json`;
  - o alerta nunca dispara sem as séries.
- **Contratos:**
  - o título do painel;
  - o nome e os rótulos do alerta `RorsWebhooksFailing` nos arquivos gerados.

## Fora deste incremento

- Ajuste do limite por destino.
- SLO de entrega de webhooks no `rors g monitoring --slo`.
