# 0427. Métricas dos webhooks enviados: entregas e falhas por destino e motivo

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0426](0426-webhooks-enviados.md), [ADR 0356](0356-metricas-dos-eventos-de-dominio.md), [ADR 0112](0112-contadores-de-jobs.md), [ADR 0028](0028-metricas-prometheus.md), [docs/10](../10-observabilidade.md)

## Contexto

Os webhooks enviados do [ADR 0426](0426-webhooks-enviados.md) já aparecem no `/metrics`, mas só como o job `rors.DeliverWebhook` no `rors_jobs_failed_total` e no `rors_jobs_duration_seconds` do [ADR 0112](0112-contadores-de-jobs.md). Isso não responde às perguntas da operação:

- qual parceiro está fora do ar;
- se a falha é DNS, TLS, prazo ou um `500` de quem recebe;
- se a recusa por SSRF está barrando um destino que deveria passar.

## Decisão

1. **Dois contadores do processo, publicados no `/metrics` junto dos de jobs e eventos** (com `.jobs()`, como no [ADR 0356](0356-metricas-dos-eventos-de-dominio.md)):
   - `rors_webhooks_delivered_total{destination}`: as tentativas com resposta 2xx;
   - `rors_webhooks_failed_total{destination,reason}`: as tentativas que falharam.
2. **`reason` vem de uma lista fixa (`rors_core::webhook_metrics::Failure`):**
   - `private_address`, o `RORS-HOOK-002`;
   - `dns`, `connect`, `tls`, `http` e `timeout`, as etapas da conexão;
   - `status`, a resposta fora de 2xx;
   - `invalid`, a URL ou o cabeçalho inválidos.

   A entrega devolve o motivo junto do erro, e o job registra cada tentativa no worker que a fez.
3. **O rótulo `destination` é o nome em `[outgoing_webhooks.<nome>]`.** O destino que sumiu da configuração, com o job ainda na fila, não vira série: conta só no `rors_jobs_failed_total` do `rors.DeliverWebhook`, como a entrega a um assinante que sumiu do binário no [ADR 0356](0356-metricas-dos-eventos-de-dominio.md). A URL, o evento e o corpo nunca viram rótulo. Há também um teto de 1024 séries (`MAX_SERIES`).
4. **O status HTTP exato fica fora do rótulo.** Basta `status` para o alerta, e o número aparece no erro do job (`jobs failed` e painel).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só os contadores do job `rors.DeliverWebhook` | Não separam destino nem motivo, que são as perguntas da operação. |
| O status HTTP como rótulo | Multiplica as séries por dezenas de códigos sem mudar a ação. O número fica no erro do job. |
| O evento como rótulo | O nome é livre (`[a-z0-9_.-]`, até 64), e a cardinalidade dependeria do código da aplicação. Um `rors::metrics::Counter` da aplicação cobre isso quando for preciso. |
| Um histograma de duração por destino | O `rors_jobs_duration_seconds` do job já mede a tentativa inteira. Por destino, fica para quando houver pedido. |

## Consequências

- **Positivas:** um alerta por destino e motivo (`rate(rors_webhooks_failed_total{reason="status"}[5m])`) sai sem código. A recusa por SSRF aparece separada das falhas de rede.
- **Negativas e riscos:** os contadores são do processo e zeram ao reiniciar, como os demais do [ADR 0112](0112-contadores-de-jobs.md).
- **Contratos:**
  - as séries `rors_webhooks_delivered_total` e `rors_webhooks_failed_total`;
  - os valores de `reason`;
  - `rors_core::webhook_metrics`.

## Fora deste incremento

- Painel e alerta gerados pelo `rors monitoring` para os webhooks. (chegou no [ADR 0428](0428-painel-e-alerta-dos-webhooks-enviados.md))
- Histograma de duração por destino.
