# 0361. Webhooks recebidos com assinatura HMAC conferida

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/08 §8.5](../08-sistema-web.md#85-webhooks-entrada-e-saída), [docs/09](../09-seguranca.md), [ADR 0018](0018-sessoes-e-token-csrf.md)

## Contexto

O docs/08 §8.5 prevê webhooks de entrada com a assinatura, o horário (contra repetição) e o id do evento conferidos antes de qualquer processamento. Até aqui, uma action que recebia um webhook lia o corpo cru e verificava a assinatura por conta própria. Essa é a parte em que os erros são comuns: comparar o MAC com `==` (vaza o tempo), esquecer o horário, aceitar o corpo antes de conferir ou deixar o segredo no `rors.toml` versionado. O mantenedor aprovou `hmac` e `sha2` em 2026-12-11. O `base64` não foi aprovado para o `rors-web`, então a assinatura vai em hex.

## Decisão

1. **Cada fonte é uma seção `[webhooks.<nome>]`.**
   - `secret` é obrigatório, com pelo menos 32 bytes, e sensível: aparece mascarado no `rors config`, e a mensagem de erro manda defini-lo por `RORS__WEBHOOKS__<NOME>__SECRET`.
   - `header` tem padrão `webhook-signature`.
   - `tolerance` tem padrão `5m` e aceita de `1s` a `1h`.
   - O nome usa letras minúsculas, dígitos e `_`.
   - Um campo desconhecido, um segredo curto, um cabeçalho inválido ou uma tolerância fora da faixa impedem o boot (`RORS-CFG-002`).
2. **O formato é um só:** o cabeçalho `t=<segundos unix>,v1=<hex>`, com o HMAC-SHA256 do texto `<t>.<corpo>`.
   - É o esquema que vários provedores já usam.
   - Vários `v1=` (até 8) são aceitos, para trocar o segredo sem perder entregas.
   - Outros esquemas (`v0=`) são ignorados.
   - O cabeçalho tem no máximo 1024 bytes.
3. **O extrator `Webhook<S>` confere a entrega antes da action.** `S` implementa `WebhookSource` com `const NAME`. Fica recusada com `401` (`RORS-WEB-010`) a entrega:
   - sem o cabeçalho;
   - com ele malformado;
   - com o `t` a mais de `tolerance` do relógio, para trás ou para frente;
   - ou com uma assinatura que não confere.

   A comparação usa o `verify_slice` do `hmac`, em tempo constante. O corpo passa pelo limite das actions (`413`) e é exposto por `body()`, `json::<T>()` (`400`/`422`) e `signed_at()`.
4. **O boot recusa a action de uma fonte sem configuração** (`RORS-WEB-011`).
   - O `#[action]` grava o `WebhookSource::NAME` do argumento `Webhook<S>` no `ActionDef.webhook`.
   - O boot confere cada nome contra `[webhooks.*]`.
   - Fora de uma action (uma rota de `.routes(..)`), a mesma falta é `500` na requisição: o extrator falha fechado.
5. **`rors::webhook::sign(segredo, t, corpo)` monta o cabeçalho.** Os testes da aplicação o usam, e a saída de webhooks vai usá-lo.
6. **O CSRF não precisa de isenção.** Quem envia é um servidor, sem `Origin`, `Sec-Fetch-Site` ou cookie, e o CSRF já deixa essas requisições passarem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Formato Standard Webhooks (`webhook-id`, assinatura em base64) | Precisaria do `base64` no `rors-web`, não aprovado; o formato em hex cobre o mesmo, menos o id no cabeçalho |
| Um formato por provedor (`#[webhook(provider = "stripe")]`) | Cada provedor tem detalhes próprios; o formato único resolve a fonte própria e os provedores que o usam, e os presets ficam para depois |
| Segredo no código (`const SECRET`) | Vai para o repositório; a configuração com a variável de ambiente é o caminho dos outros segredos |
| Conferir só a assinatura, sem o horário | Uma entrega capturada poderia ser repetida para sempre |

## Consequências

- **Positivas:**
  - a action só vê entregas autênticas e recentes;
  - o segredo não vai para o repositório;
  - a fonte esquecida na configuração aparece no boot.
- **Negativas e riscos:**
  - a idempotência pelo id do evento ainda é da action: dentro da tolerância, uma entrega repetida passa;
  - o relógio do servidor precisa estar sincronizado (NTP) com o de quem envia.
- **Migração e compatibilidade:**
  - aditiva: a seção `webhooks` é nova, `ActionDef.webhook` é um campo novo preenchido pela macro e os códigos `RORS-WEB-010` e `RORS-WEB-011` são novos;
  - o `hmac` já estava na árvore pelo `hkdf`, então não entra crate nova.

## Verificação

- **Testes unitários:**
  - `crates/rors-web/src/webhook.rs`, com `a_signed_header_is_read_and_matches_only_its_body_and_secret` e `a_malformed_header_is_refused`;
  - `crates/rors-core/src/config.rs`, com `webhook_sources_take_their_secret_from_the_environment_and_refuse_weak_settings`, que cobre o segredo pela variável, o mascaramento e cada recusa.
- **Testes de ponta a ponta em `examples/hello/tests/webhooks.rs`:**
  - a entrega assinada chega à action;
  - sem assinatura, com outro segredo, com o corpo alterado, antiga ou futura, a entrega é `401`, e a tolerância da fonte vale;
  - o boot recusa a fonte sem configuração.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem a tolerância;
  - com qualquer assinatura aceita;
  - sem a checagem do boot;
  - com a macro sem a fonte;
  - com o segredo curto aceito;
  - sem o `explain` das chaves de fonte.

## Fora deste incremento

- A idempotência pelo id do evento (chegou no [ADR 0362](0362-entregas-de-webhook-repetidas.md)) e o processamento num job, com o `200` imediato.
- Os presets por provedor e o atributo `#[webhook]`.
- Os webhooks de saída (endpoints, envio, retries e painel), que dependem de um cliente HTTP ainda não aprovado (chegou no [ADR 0426](0426-webhooks-enviados.md): o envio assinado com novas tentativas; endpoints por cliente e painel continuam planejados).
