# 0112. Contadores de jobs no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0028](0028-metricas-prometheus.md), [ADR 0034](0034-metricas-de-jobs-e-banco.md), [ADR 0111](0111-duracao-das-operacoes-no-banco.md), [docs/10 §10.3](../10-observabilidade.md)

## Contexto

A tabela de métricas da docs/10 prevê, no grupo Jobs, `rors_jobs_enqueued_total`, `rors_jobs_duration` e `rors_jobs_failed_total` (RED). O `/metrics` já publica a profundidade e a espera das filas, lidas do banco no scrape ([ADR 0034](0034-metricas-de-jobs-e-banco.md)). Isso mostra a saturação, mas não a taxa de enfileiramento, a taxa de falhas nem quanto cada job demora.

## Decisão

1. **Três famílias, por `queue` e `job`:**
   - `rors_jobs_enqueued_total`, os jobs enfileirados (uma cópia evitada por `unique_for` não conta);
   - `rors_jobs_failed_total`, as tentativas que falharam: erro, pânico, prazo estourado ou job desconhecido;
   - `rors_jobs_duration_seconds`, o histograma da duração das tentativas, de 10 ms a 5 min.
2. **Os rótulos são `&'static str` do código compilado:** a fila e o nome declarados no `#[derive(Job)]`. A cardinalidade é o número de jobs do binário, e nada do payload entra. Um nome lido do banco que o binário não conhece vira `__other__` nos dois rótulos.
3. **Os contadores são do processo,** em `rors_core::job_metrics`: um `Mutex` com uma série por job, que só aloca na primeira vez. O `/metrics` os publica quando o app tem `.jobs()`, depois das métricas das filas.
4. **Os valores são de quem fez o trabalho:** o enfileiramento conta no processo que enfileirou, e a tentativa conta no processo que a executou. Para ver as tentativas no `/metrics`, o worker precisa rodar no servidor (`jobs.worker_in_server`). Um `worker` em processo próprio não tem `/metrics`, e expor as métricas dele é trabalho futuro (OTLP).
5. **Um enfileiramento numa transação que depois é desfeita ainda conta.** O contador registra o `INSERT` que deu certo, e acompanhar o destino da transação custaria um gancho no `Tx` só para isso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler os totais do banco no scrape | A linha do job sai da tabela quando ele termina: não há histórico para contar |
| Contadores atômicos fixos, como no ADR 0111 | O número de jobs só é conhecido no link; um `Mutex` curto, fora de `.await`, basta para a taxa de jobs |
| Rótulo com o resultado no histograma | Duplicaria as séries; `rors_jobs_failed_total` já separa as falhas |

## Consequências

- **Positivas:**
  - taxa de enfileiramento, taxa de falhas e latência por job no Prometheus, sem APM.
- **Negativas e riscos:**
  - um worker em processo próprio não aparece no `/metrics`;
  - os contadores não zeram entre `App`s do mesmo processo; os testes comparam o antes e o depois.
- **Migração e compatibilidade:**
  - métricas novas no `/metrics`; nada muda para quem já raspa as outras. `NewJob` (interno) passou a exigir fila e nome `'static`.
