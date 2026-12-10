# 0165. Métricas do runtime Tokio e do processo

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [docs/10 §10.3](../10-observabilidade.md)

## Contexto

A docs/10 prevê, na linha "Runtime" da tabela de métricas, as tarefas do Tokio, a latência do scheduler, a memória e a CPU. O `/metrics` ([ADR 0028](0028-metricas-prometheus.md)) publicava o HTTP, o banco e os jobs, mas nada do processo. Um vazamento de memória ou um runtime saturado só aparecia quando as requisições já estavam lentas.

## Decisão

1. **Runtime Tokio**, pela API estável de `RuntimeMetrics`, como gauges:
   - `rors_runtime_workers`: threads de trabalho;
   - `rors_runtime_alive_tasks`: tarefas vivas;
   - `rors_runtime_global_queue_depth`: tarefas na fila global, esperando uma thread. Uma fila que cresce é o runtime saturado.
2. **Processo**, com os nomes padrão dos clientes Prometheus, para os painéis existentes funcionarem sem ajuste:
   - `process_resident_memory_bytes` (gauge), do `VmRSS` de `/proc/self/status`;
   - `process_cpu_seconds_total` (counter), do `utime + stime` de `/proc/self/stat`, com o `USER_HZ` de 100 que o kernel expõe em todas as arquiteturas.
3. **Só no Linux** para o processo: nos demais sistemas, as duas séries são omitidas, e não publicadas com zero, que pareceria um valor medido. A leitura do `/proc` é I/O síncrono e roda no `spawn_blocking`.
4. **Calculadas na leitura do `/metrics`,** como a profundidade das filas: nada roda entre duas leituras, e as requisições não pagam nada.
5. **Fora deste incremento:**
   - a latência do scheduler e o histograma do tempo de cada tarefa, que exigem o `tokio_unstable` ou o `tokio-metrics` (dependência nova);
   - a memória por alocador;
   - as séries do processo no macOS e no Windows.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `tokio-metrics` ou a crate `prometheus` com `process` | Dependências novas, decisão humana; as séries escolhidas saem da API estável do Tokio e do `/proc` |
| `sysconf(_SC_CLK_TCK)` para os tiques | Exige `libc` e `unsafe`, proibido no workspace; o `USER_HZ` exposto pelo kernel é 100 |
| Tamanho da página com `/proc/self/statm` | A página varia (4 KiB, 16 KiB, 64 KiB); o `VmRSS` já vem em kB |
| Nomes `rors_process_*` | Os painéis prontos do Prometheus esperam `process_*`, o nome que os clientes oficiais usam |

## Consequências

- **Positivas:**
  - memória, CPU e saturação do runtime visíveis no mesmo `/metrics`, sem configuração.
- **Negativas e riscos:**
  - fora do Linux, as séries do processo faltam, e os alertas sobre elas precisam considerar isso.
- **Migração e compatibilidade:**
  - séries novas no `/metrics`; as existentes não mudam.
