# 0362. Entregas de webhook repetidas pelo id do evento

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0361](0361-webhooks-recebidos-assinados.md), [ADR 0202](0202-idempotencia-compartilhada.md), [docs/08 §8.5](../08-sistema-web.md#85-webhooks-entrada-e-saída)

## Contexto

Quem envia webhooks tenta de novo quando não recebe `2xx` a tempo, e a mesma entrega pode chegar duas vezes, assinada e dentro da tolerância. O ADR 0361 deixou a idempotência pelo id do evento para a action. O docs/08 §8.5 a prevê no framework. O id fica no corpo, com o nome e o formato que cada fonte escolhe, então quem o lê é a action.

## Decisão

1. **`hook.first_delivery(&id).await?` diz se o evento chega pela primeira vez daquela fonte.** Ele guarda o id por `webhooks.<nome>.remember` (padrão `72h`, de `1m` a `30d`).
   - Uma nova tentativa dentro do prazo devolve `false`, e a action responde `2xx` sem repetir o efeito.
   - O id tem de 1 a 255 bytes, sem caracteres de controle. Fora disso, a resposta é `400`.
2. **A porta é `WebhookDeliveries`.** O método `first` é atômico: entre duas chamadas simultâneas com o mesmo id, só uma recebe `true`.
   - Ela é registrada como `dyn WebhookDeliveries`, e outro armazenamento entra com `.provide`.
3. **`web.webhook_deliveries` escolhe o armazenamento.**
   - `memory` (padrão): por processo, até 100 000 ids. Cheio, sai primeiro o que vence primeiro.
   - `database`: a tabela `rors_webhook_deliveries` (`source`, `event_id`, `expires_at`, com índice único em fonte e id), criada por uma migration da aplicação com `rors::webhook::create_webhook_deliveries_table(m)` e compartilhada entre instâncias.
     - A primeira entrega é um `INSERT … ON CONFLICT (source, event_id) DO UPDATE … WHERE expires_at <= agora`, que reaproveita só a linha vencida.
     - As linhas vencidas são apagadas a cada 100 entregas, fora da requisição.
   - `database` sem `.database()` impede o boot.
4. **A falha do armazenamento é `503` (`RORS-WEB-012`), para quem envia tentar de novo.** O detalhe do banco vai só para o log `rors.webhook`.
5. **O id é guardado antes do processamento.** Uma entrega que falhar no meio não é refeita na nova tentativa. A documentação do método orienta enfileirar o efeito num job na mesma transação, ou tratar o erro antes de responder.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o id de um cabeçalho (`webhook-id`) | O formato do ADR 0361 não tem o cabeçalho, e cada fonte põe o id num lugar do corpo |
| Desduplicar no extrator, antes da action | O extrator não sabe onde está o id; e a action às vezes quer reprocessar |
| Reusar a tabela `rors_idempotency` | Ela guarda respostas por hash de requisição; o id do evento é outra chave, com outro prazo |
| Guardar o id só depois do sucesso | Duas entregas simultâneas processariam o mesmo evento duas vezes |

## Consequências

- **Positivas:**
  - a nova tentativa de quem envia não repete o efeito;
  - com o banco, isso vale entre instâncias.
- **Negativas e riscos:**
  - em memória, cada processo tem a sua lista, e o reinício a esquece;
  - uma entrega que falhou depois de `first_delivery` não é refeita sem a ajuda da action.
- **Migração e compatibilidade:**
  - aditiva: `web.webhook_deliveries`, `webhooks.<nome>.remember`, a porta, a tabela e o código `RORS-WEB-012` são novos;
  - `rors::webhook` passa a ser um módulo da fachada, com o `sign` do ADR 0361 e os itens novos.

## Verificação

- **Testes unitários em `crates/rors-web/src/webhook.rs`:**
  - `memory_deliveries_are_first_once_per_source_until_they_expire`;
  - `memory_deliveries_stay_bounded_and_drop_what_expires_first`.
- **Teste em `crates/rors/tests/records.rs`:** `webhook_deliveries_are_first_once_per_source_until_they_expire_in_both_dialects`, no SQLite e no PostgreSQL. Ele cobre a nova tentativa, a outra fonte, o id vencido, duas chamadas simultâneas e o `purge_expired`.
- **Testes de ponta a ponta em `examples/hello/tests/webhooks.rs`:**
  - a nova tentativa é `repetida`;
  - outro processo não compartilha a memória;
  - o id inválido é `400`;
  - o banco sem a tabela é `503 RORS-WEB-012`, sem o detalhe na resposta;
  - `database` sem `.database()` impede o boot.
- **Testes de configuração:** `remember` fora da faixa e `web.webhook_deliveries` desconhecido são recusados.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a memória sempre primeira;
  - sem o limite;
  - o banco sem o `WHERE` do vencimento;
  - `database` aceito sem banco;
  - sem a validação do id;
  - a fachada sem o registro em banco.

## Fora deste incremento

- O processamento num job, com o `200` imediato (o id e o job na mesma transação chegaram no [ADR 0366](0366-entrega-de-webhook-na-transacao.md)).
- Os webhooks de saída (chegou no [ADR 0426](0426-webhooks-enviados.md): o envio assinado com novas tentativas; endpoints por cliente e painel continuam planejados).
