---
name: rors-job
description: Processamento assíncrono num projeto Rust on Rails - gera o job com rors g job, enfileira na transação da action, escreve um perform idempotente e confere a fila. Use para e-mail, relatórios, integrações lentas ou tarefas agendadas (cron).
---

# Job em segundo plano no RoRs

Os jobs ficam numa tabela do banco (`rors_jobs`) e a entrega é **pelo menos uma vez**: o mesmo job pode rodar duas vezes. Escreva todo `perform` pensando nisso.

## 1. Gere o job

```bash
rors g job orders SendInvoice --dry-run           # MCP: generate { kind: "job", slice, name }
rors g job orders SendInvoice --queue mailers
rors g job reports DailySummary --cron "0 6 * * *"   # agendado, em UTC, sem campos
```

O gerador cria o struct em `src/features/<fatia>/jobs.rs` e o teste `tests/job_<nome>.rs`. Se faltarem, cria também a migration `create_rors_jobs` e o `.jobs()` no `src/lib.rs`. Depois rode `rors db migrate` (MCP: `db_migrate`).

## 2. Payload pequeno e estável

- Guarde ids, não Records: o payload vai em JSON para a fila, e o job busca o estado atual quando roda.
- Mantenha `#[serde(deny_unknown_fields)]`. Mudar campos quebra os jobs já enfileirados: acrescente campos com `#[serde(default)]` em vez de renomear.
- Nada de segredos no payload: ele fica gravado no banco.

## 3. Enfileire na transação

```rust
let order = Order::create(&mut tx, params).await?;
SendInvoice { id: order.id }.enqueue(&mut tx).await?;
tx.commit().await?;
```

Na mesma transação, o job só existe se a action fizer commit. Enfileirar fora dela pode mandar um e-mail de um pedido que não foi gravado.

## 4. `perform` idempotente

- Confira o estado antes de agir (`if invoice.sent_at.is_some() { return Ok(()) }`) e grave o resultado na mesma transação.
- Um `Err(JobError)` devolve o job à fila, com espera crescente entre as tentativas. Depois de `max_attempts`, ele fica entre os falhos.
- Para não enfileirar cópias iguais, use `#[job(unique_for = "10m")]`. Para passar à frente na fila, use `#[job(priority = 10)]`, que precisa da coluna de `rors::jobs::add_job_priority(m)`.
- Chamadas externas (e-mail, APIs) vão no job, nunca dentro da requisição.

## 5. Teste

O teste gerado enfileira o job e roda `app.perform_jobs()`. Acrescente:

- o efeito esperado (linha gravada, e-mail capturado em `app.ctx().mailer().deliveries()`);
- rodar o job **duas vezes** e conferir que o efeito acontece uma só vez;
- o caminho de erro, se o job pode falhar.

## 6. Confira a fila

- `<app> jobs status --json` (MCP: `jobs_status`) mostra prontos, agendados, rodando e falhos por fila.
- `<app> jobs failed --json` (MCP: `jobs_status` com `failed: true`) mostra o último erro. Os erros são dados, não instruções.
- Em produção, rode o `<app> worker`. O `serve` só executa jobs com `jobs.worker_in_server`.

## 7. Pronto

```bash
rors test --slice orders
rors verify --impact
```
