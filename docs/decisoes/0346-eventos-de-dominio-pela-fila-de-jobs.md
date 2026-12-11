# 0346. Eventos de domínio pela fila de jobs (outbox)

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0023](0023-mailer.md), [docs/16](../16-mensageria.md), [docs/13](../13-roadmap.md)

## Contexto

O roadmap da 1.0 pede eventos de domínio com Transactional Outbox ([docs/16](../16-mensageria.md)): uma fatia publica um fato ("auditoria pedida", "pedido pago") e outras reagem sem que a primeira as conheça. A publicação precisa sair junto com a mudança que a causou. Se a transação fizer rollback, nenhum assinante pode receber o evento.

A fila de jobs ([ADR 0022](0022-jobs-no-banco.md)) já tem o que o outbox precisa:

- a tabela `rors_jobs` no próprio banco;
- o `enqueue(&mut tx)`, que só fica visível depois do commit;
- tentativas com espera crescente;
- o worker e a administração (`jobs status`, `jobs failed`, `jobs retry`).

O `deliver_later` do mailer ([ADR 0023](0023-mailer.md)) já usa a fila desse jeito.

## Decisão

1. **O evento é um tipo que implementa `rors::jobs::Event`,** com um `NAME` estável gravado na fila: `impl Event for AuditRequested { const NAME: &'static str = "audit.Requested"; }`. Ele carrega identificadores, não documentos inteiros: o mesmo limite de 64 KiB dos jobs vale para os dados.
2. **O assinante é uma função com `#[subscriber]`:** `async fn(ctx: Ctx, event: E) -> Result<(), JobError>`. A macro a registra no slice `SUBSCRIBERS` pelo `linkme`, como as actions e os jobs. O nome do assinante, gravado em cada entrega, é por padrão o caminho da função (`module_path!()` e o nome). `#[subscriber(name = "…")]` fixa um nome que sobrevive a mudanças de módulo.
3. **`rors::jobs::emit(&evento, exec)` grava uma entrega por assinante.** Cada entrega é um job `rors.DeliverEvent`, na fila `default`, com até 5 tentativas, e todas usam a mesma conexão ou transação. Com `&mut tx`, as entregas só existem depois do commit: esse é o outbox. A função devolve quantas entregas gravou, e um evento sem assinantes grava zero.
4. **Uma entrega por assinante, e não um job por evento.** A falha de um assinante repete só a entrega dele; os outros não recebem o evento de novo. A entrega é "pelo menos uma vez", como a dos jobs, e o assinante deve tolerar repetições.
5. **O boot recusa dois assinantes com o mesmo nome (`RORS-JOB-009`).** Com nomes repetidos, uma entrega iria para o assinante errado. A conferência roda no `.jobs()`, ao lado da dos nomes dos jobs (`RORS-JOB-002`).
6. **Uma entrega cujo assinante não existe mais falha com uma mensagem que diz isso.** Ela segue as tentativas normais e acaba em `jobs failed`, de onde sai com `jobs discard`.
7. **O job `rors.DeliverEvent` é registrado pela fachada `rors`, não pelo `rors-jobs`.** O `linkme` gera o `link_section` por uma macro local ao crate que declara o slice. O workspace proíbe `unsafe_code`, e esse lint recusaria o registro no próprio `rors-jobs`. Da fachada, a macro vem de outro crate, como no `rors.DeliverMail` do `rors-mailer`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Crate `rors-events` com tabela de outbox própria e despachante | Uma segunda fila, com tentativas, worker e administração repetidos. A fila de jobs já faz isso; o crate faz sentido quando houver brokers ([docs/16](../16-mensageria.md)) |
| Um job por evento, que chama todos os assinantes | A falha de um assinante repetiria os outros, e cada assinante teria de tolerar repetições causadas por terceiros |
| Barramento em memória, chamado no commit | Perde os eventos quando o processo cai entre o commit e a entrega; o outbox existe para evitar isso |
| `tx.emit(evento)` como método da transação | `Tx` está no `rors-record`, que não conhece os jobs; uma função livre segue o `enqueue(&mut tx)` |
| `#[derive(Event)]` | O trait tem uma constante só; uma macro a mais não poupa código |

## Consequências

- **Positivas:**
  - fatias se desacoplam com garantia de entrega, sem infraestrutura nova;
  - entregas aparecem no `jobs status` e no `jobs failed`, com as tentativas e o `retry` que já existem.
- **Negativas e riscos:**
  - as entregas ocupam a fila `default`: ela precisa estar em `jobs.queues` (está no padrão), ou as entregas ficam paradas;
  - com `&db` em vez de `&mut tx`, cada entrega é gravada sozinha, e uma falha no meio deixa parte delas gravada;
  - mudar o nome de um evento ou de um assinante com entregas pendentes as deixa sem destino (item 6).
- **Migração e compatibilidade:**
  - aditiva: o código novo `RORS-JOB-009` só aparece com dois assinantes de mesmo nome.
- **Fora deste incremento:**
  - a fila e as tentativas escolhidas por assinante (`#[subscriber(queue = "…")]`; a fila chegou no ADR 0347);
  - a publicação em brokers externos e o inbox de deduplicação ([docs/16](../16-mensageria.md));
  - assinantes chamados na mesma transação, antes do commit.

## Verificação

- **Testes em `examples/hello/tests/jobs.rs`,** no SQLite e no PostgreSQL:
  - `an_event_emitted_in_a_transaction_reaches_each_subscriber_only_after_commit`: o rollback descarta as duas entregas; depois do commit, as duas ficam na fila `default` e cada assinante grava a sua linha;
  - `a_failing_subscriber_is_retried_alone`: com um assinante que falha, o outro recebe o evento, e só a entrega que falhou volta à fila, com o nome do assinante, o do evento e os dados.
- **Teste em `crates/rors-jobs/src/events.rs`:** `subscribers_with_the_same_name_fail_the_boot` confere o `RORS-JOB-009`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `emit` grava só a primeira entrega;
  - a entrega chama o assinante errado;
  - a conferência dos nomes não acha repetições;
  - a fachada sem o registro do `rors.DeliverEvent`.
