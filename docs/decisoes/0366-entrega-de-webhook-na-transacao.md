# 0366. Id da entrega de webhook na transação do efeito

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0361](0361-webhooks-recebidos-assinados.md), [ADR 0362](0362-entregas-de-webhook-repetidas.md), [ADR 0022](0022-jobs-no-banco.md), [docs/08 §8.5](../08-sistema-web.md)

## Contexto

O `hook.first_delivery(&id)` (ADR 0362) grava o id do evento antes de a action produzir o efeito. Se o efeito falha depois disso, como um job que não foi enfileirado ou um Record que não foi gravado, a nova tentativa de quem envia é tratada como repetida. A action responde `2xx` sem refazer nada, e o evento se perde. O docs/08 prevê o processamento num job com `200` imediato. Para isso valer, o id e o job precisam entrar juntos.

## Decisão

1. **`hook.first_delivery_in(&mut tx, &id)` grava o id na transação da action.** O método vem do trait `rors::webhook::WebhookTxExt`, no prelude com o banco.
   - O id só fica lembrado se a transação fizer commit. O job enfileirado com `enqueue(&mut tx)` e o id entram juntos, ou nenhum entra.
   - Uma falha antes do commit deixa a nova tentativa de quem envia ser processada.
2. **Usa sempre a tabela `rors_webhook_deliveries`, qualquer que seja `web.webhook_deliveries`.** A memória não participa de uma transação do banco.
3. **O mesmo `INSERT … ON CONFLICT` do armazenamento em banco** é usado, agora com o executor da transação.
   - No PostgreSQL, uma entrega simultânea com o mesmo id espera pelo índice único até a primeira terminar.
   - Depois do commit, a entrega simultânea recebe `false`. Depois de um rollback, ela insere e recebe `true`.
4. **Os mesmos erros do `first_delivery`:**
   - `400` para um id inválido, pela função `rors::webhook::check_event_id`, agora pública;
   - `503` (`RORS-WEB-012`) para uma falha do banco, inclusive sem a tabela, com o detalhe só no log.
   - Depois do erro, a action não faz commit: com `?`, a transação é descartada.
5. **O trait fica no `rors-auth`**, ao lado do `DbWebhookDeliveries`. O `rors-web` não depende da camada de dados. Por isso o `Webhook` passou a expor o `remember()`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um `#[webhook(job = ..)]` que enfileira sozinho | Esconde a transação e o formato do job; a action com `first_delivery_in` e `enqueue` é explícita e tem as mesmas garantias |
| Apagar o id quando a action falha | Um processo que cai no meio não apaga nada, e a nova tentativa continua perdida |
| `first_delivery` decidindo pela config se usa a transação | A action precisaria passar a transação de qualquer jeito, e a memória não tem transação |

## Consequências

- **Positivas:** o `200` imediato com o processamento num job é seguro. Ou o evento fica registrado e enfileirado, ou a nova tentativa o refaz.
- **Negativas e riscos:**
  - a action precisa da tabela, mesmo com `web.webhook_deliveries = "memory"`;
  - um id gravado na transação ocupa o índice até o commit, e uma entrega simultânea espera por ele.
- **Migração e compatibilidade:** aditiva. `WebhookTxExt`, `check_event_id`, `deliveries_unavailable` e `Webhook::remember` são novos. O `first_delivery` não muda.

## Verificação

- **Teste de ponta a ponta em `examples/hello/tests/webhooks.rs`:** `an_event_id_recorded_in_a_transaction_is_remembered_only_if_it_commits`.
  - Sem a tabela, a resposta é `503`.
  - Com a tabela, uma falha antes do commit deixa a nova tentativa ser processada, e depois do commit a entrega seguinte é repetida.
- **Os testes do ADR 0362** continuam passando com o SQL compartilhado.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o método sempre dizendo "primeira";
  - a falha do banco virando `false` em vez de `503`.

## Fora deste incremento

- O `#[webhook(provider = ..)]` com os formatos de assinatura de provedores conhecidos.
- Os webhooks de saída (chegou no [ADR 0426](0426-webhooks-enviados.md): o envio assinado com novas tentativas; endpoints por cliente e painel continuam planejados).
