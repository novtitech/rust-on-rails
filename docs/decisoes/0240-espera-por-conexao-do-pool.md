# 0240. Espera por conexão do pool no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0034](0034-metricas-de-jobs-e-banco.md), [ADR 0111](0111-duracao-das-operacoes-no-banco.md), [docs/10 §10.3](../10-observabilidade.md#103-métricas)

## Contexto

O `/metrics` mostra quantas conexões do pool estão em uso (`db_client_connection_count`) e a duração das consultas (`db_client_operation_duration_seconds`), mas não quanto tempo uma consulta espera por uma conexão livre. A tabela de métricas da docs/10 lista `db.client.connection.wait_time` como planejada.

Sem essa métrica, um pool pequeno demais aparece só como consultas lentas: a duração de uma consulta no pool inclui a espera, e não dá para separar banco lento de pool saturado. O gauge de conexões em uso mostra o pool cheio no instante do scrape, não quanto as requisições esperaram entre dois scrapes.

As consultas no pool (`&db`) chamavam `fetch_*(pool)` e `execute(pool)` do sqlx, que pedem a conexão por dentro, sem expor o tempo do pedido.

## Decisão

1. **`db_client_connection_wait_time_seconds`** é um histograma do processo, sem rótulos, com os mesmos baldes de `db_client_operation_duration_seconds` (1 ms a 10 s). Aparece no `/metrics`, junto das métricas do pool, depois do primeiro pedido de conexão.
2. **A consulta no pool pede a conexão explicitamente.** A execução de `&db` (`rors-record`, `record/exec.rs`) chama `pool.acquire()`, mede o tempo até a conexão chegar e roda a consulta nela. O comportamento é o mesmo do sqlx, que fazia o mesmo pedido por dentro.
3. **Um pedido que falha também conta.** O tempo esgotado (`database.pool.acquire_timeout`) ou o pool fechado entram no histograma: são justamente a saturação que a métrica precisa mostrar.
4. **O registro é atômico e estático**, como o do ADR 0111 (`rors_core::db_metrics::record_wait`): não aloca nem trava e fica ligado sempre.
5. **Fora deste incremento:**
   - a espera ao abrir uma transação (`db.begin()`, os `save` com associações aninhadas). O sqlx só abre uma transação que é dona da conexão a partir do pool (`Pool::begin`) ou por uma função marcada como interna (`Transaction::begin`, `#[doc(hidden)]`), e o framework não depende de API interna de dependência;
   - os comandos administrativos (`migrate`, `db plan`, as consultas somente leitura do MCP), que não disputam o pool com requisições.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Medir o `Pool::begin` inteiro como espera | Somaria a ida e volta do `BEGIN` ao banco à espera e misturaria as duas coisas que a métrica quer separar |
| Usar `Transaction::begin` do sqlx para cobrir as transações | É `#[doc(hidden)]`: pode mudar numa versão compatível do sqlx sem aviso |
| Estimar a espera pelo gauge de conexões em uso | O gauge é um instante; esperas curtas entre dois scrapes não aparecem |
| Rótulo por pool ou por banco | O processo tem um pool por banco configurado, e a docs/10 trata o pool do processo como um só, como os demais gauges |

## Consequências

- **Positivas:**
  - pool saturado e banco lento se separam: espera alta com duração baixa é pool pequeno;
  - a métrica segue o nome e os baldes do OpenTelemetry para banco.
- **Negativas:**
  - consultas dentro de transação não entram, e um app que usa transações em toda requisição vê só parte da espera;
  - a duração da operação (ADR 0111) continua incluindo a espera, como antes.
- **Verificação:**
  - teste unitário do histograma em `rors-core` (baldes cumulativos, contagem e soma);
  - teste de ponta a ponta em `examples/hello/tests/metrics.rs`: depois de enfileirar dois jobs, o `/metrics` publica o histograma com ao menos duas esperas;
  - os dois testes falham sem o registro da espera, e o de ponta a ponta falha sem a renderização.
