# 0347. Fila por assinante de eventos

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md), [ADR 0022](0022-jobs-no-banco.md), [docs/16](../16-mensageria.md)

## Contexto

No [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md), toda entrega de evento vai para a fila `default`. Assinantes têm custos diferentes. Um gera um relatório pesado; outro grava uma linha de auditoria. Na mesma fila, o pesado atrasa o leve. Também não dá para dedicar um worker a um assinante, como já se faz com os jobs pela fila (`#[job(queue = "…")]`).

## Decisão

1. **`#[subscriber(queue = "…")]` escolhe a fila das entregas do assinante.** O padrão continua `default`. O nome segue as regras de `#[job(queue)]` (de 1 a 64 letras minúsculas ASCII, dígitos, `_` ou `-`) e é conferido na compilação.
2. **O `emit` grava cada entrega na fila do seu assinante.** Um evento com dois assinantes em filas diferentes gera uma entrega em cada fila, ainda na mesma conexão ou transação.
3. **O aviso do worker sobre filas fora de `jobs.queues` lista os assinantes.** O formato é `assinante <nome> (fila `<fila>`)`. O job embutido `rors.DeliverEvent` sai da lista: a fila dele no registro (`default`) não diz onde as entregas estão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Fila escolhida por evento (`impl Event { const QUEUE }`) | Quem conhece o custo é o assinante; dois assinantes do mesmo evento podem querer filas diferentes |
| Fila de assinantes conferida no boot contra `jobs.queues` | Recusaria deploys com workers dedicados a filas diferentes; os jobs já usam um aviso pelo mesmo motivo |

## Consequências

- **Positivas:**
  - um assinante lento não atrasa os outros, e um worker pode atender só as filas de alguns assinantes.
- **Negativas e riscos:**
  - a métrica de execução de jobs rotula a entrega pela fila do registro do `rors.DeliverEvent` (`default`), não pela fila real. A métrica de enfileiramento usa a fila real. Os rótulos das métricas são estáticos para limitar a cardinalidade, e a fila real só chega ao worker como texto;
  - `SubscriberDef` ganha o campo `queue`; como o tipo é preenchido só pela macro, nada muda para quem usa `#[subscriber]`.
- **Migração e compatibilidade:**
  - aditiva.
- **Fora deste incremento:**
  - tentativas e prioridade por assinante;
  - a fila real no rótulo da métrica de execução.

## Verificação

- **Testes em `examples/hello/tests/jobs.rs`,** no SQLite e no PostgreSQL. O assinante `audit.notify_requested` usa `queue = "audit"`:
  - `an_event_emitted_in_a_transaction_reaches_each_subscriber_only_after_commit` confere uma entrega em `default` e outra em `audit`;
  - `a_failing_subscriber_is_retried_alone` confere que a entrega que falhou volta à fila `audit`.
- **Testes unitários:**
  - `deliveries_go_to_the_default_queue_unless_the_subscriber_names_one` e `invalid_options_point_to_the_fix`, em `crates/rors-macros/src/subscriber.rs`;
  - `subscribers_on_queues_outside_the_config_are_reported_instead_of_the_delivery_job`, em `crates/rors-jobs/src/worker.rs`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `emit` grava na fila do registro em vez da do assinante;
  - a macro ignora o `queue`;
  - o aviso do worker volta a listar o `rors.DeliverEvent`.
