# 0111. Duração das operações no banco no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0034](0034-metricas-de-jobs-e-banco.md), [ADR 0036](0036-consultas-por-requisicao-e-n-mais-1.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/10 §10.3](../10-observabilidade.md)

## Contexto

A tabela de métricas da docs/10 prevê `db.client.operation.duration` no grupo Banco. O `/metrics` já publica o pool ([ADR 0034](0034-metricas-de-jobs-e-banco.md)) e os N+1 ([ADR 0084](0084-contador-de-n-mais-1.md)), mas não quanto as consultas demoram. Para isso, o operador precisava de um APM ou do log.

As consultas já passam por um ponto único na camada de dados, que alimenta o coletor por requisição do painel ([ADR 0036](0036-consultas-por-requisicao-e-n-mais-1.md)). Esse coletor copia o SQL e só existe com o painel ou o detector de N+1 ligados, o que não serve para uma métrica sempre ligada em produção.

## Decisão

1. **`db_client_operation_duration_seconds{db_operation_name}`**, um histograma no formato do Prometheus, é o `db.client.operation.duration` do OpenTelemetry, com os baldes recomendados para banco: de 1 ms a 10 s.
2. **O rótulo é só a operação,** lida do primeiro comando do SQL: `SELECT`, `INSERT`, `UPDATE`, `DELETE` ou `OTHER` (`WITH`, DDL, transações). Tabela, colunas e valores ficam de fora, como manda a regra de cardinalidade da docs/10, e o número de séries é fixo (5).
3. **Os contadores são atômicos e estáticos,** em `rors_core::db_metrics`. Registrar uma consulta não aloca nem trava, então a medição fica sempre ligada, sem custo que justifique uma chave para desligá-la; o `/metrics` como um todo continua desligável. O teto de alocações por requisição ([ADR 0062](0062-alocacoes-por-requisicao.md)) não muda.
4. **Os valores são do processo:** todas as consultas, de requisições, jobs e comandos, de todos os `Db` dele. Para o Prometheus, cada processo é um alvo; dois `App` no mesmo processo só existem em testes.
5. **Só aparece com banco,** junto do pool, e uma operação só aparece depois da primeira execução.
6. **Sem `db.system.name` nem `error.type` neste incremento.** Um processo usa um banco só, e as falhas já aparecem nos logs e no status HTTP.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler a duração do coletor por requisição | Copia o SQL e só existe com o painel ou o N+1 ligados; não vê jobs |
| Guardar o histograma no `Db` | O `Conn` e o `Tx` não carregam o `Db`; mudar isso mexeria em tipos usados pelo `rors-jobs` e pelo código gerado |
| Rótulo com a tabela | Cardinalidade cresce com o schema, e o SQL precisaria ser analisado |

## Consequências

- **Positivas:**
  - latência do banco por operação no Prometheus, sem APM, também para jobs.
- **Negativas e riscos:**
  - os contadores são do processo e não zeram entre `App`s do mesmo processo; os testes conferem presença e mínimos, não valores exatos.
- **Migração e compatibilidade:**
  - métrica nova no `/metrics`; nada muda para quem já raspa as outras.
