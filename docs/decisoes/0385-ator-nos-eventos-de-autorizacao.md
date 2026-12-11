# 0385. O ator nos eventos de autorização

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0383](0383-acoes-sensiveis.md), [ADR 0352](0352-ator-da-auditoria-pela-sessao.md), [ADR 0025](0025-policies-e-check-authz.md)

## Contexto

Os eventos do `authorize!` (alvo `rors.policy`) diziam qual policy decidiu, em qual action e por quê, mas não quem pediu. O [ADR 0383](0383-acoes-sensiveis.md) deixou essa lacuna registrada: a correlação dependia do `request_id` e de outro log que tivesse o usuário. O [ADR 0352](0352-ator-da-auditoria-pela-sessao.md) já guarda quem faz a requisição: a camada de sessões abre `rors_core::actor` com o `subject` da sessão, e o `login` e o `logout` o trocam.

## Decisão

1. **Os eventos do `rors.policy` ganham o campo `actor`:**
   - a negação do `authorize!` comum;
   - a negação e o permitido das actions `sensitive`.

   O valor é o `rors_core::actor::current()`, o mesmo ator da auditoria de Records. Sem login, ou fora de uma requisição, o campo fica vazio.
2. **O ator só é lido quando há evento** (negação, ou action sensível). Uma decisão que permite numa action comum continua sem custo.
3. **Os testes que capturam esses eventos ficam numa binária com um teste só** (`crates/rors-web/tests/policy_events.rs` e `examples/hello/tests/policy_audit.rs`). O `tracing` guarda, por ponto de log, se algum subscriber se interessa por ele. Um teste paralelo da mesma binária, sem subscriber, que passasse pelo mesmo `authorize` antes, fazia o evento se perder: aconteceu nas 4 rodadas de 4 e, com o `rebuild_interest_cache`, ainda em 3 de 5.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o usuário do `Current<T>` | Só existe nas actions que pedem o extrator; o ator da requisição já está no escopo, sem tocar no banco |
| Pôr o ator no span `request` | Ele muda no meio da requisição (`login`, `logout`), e o span é criado antes da sessão ser lida; só o evento de auditoria precisa dele |
| Deixar o ator só nas actions sensíveis | A negação também é auditoria ("toda negação gera evento", docs/09), e um campo a mais é compatível |

## Consequências

- **Positivas:** cada decisão auditada diz quem pediu, sem código na action.
- **Negativas e riscos:**
  - o `subject` vai para o log. O `rors g auth` grava o id da conta, mas um app que use o e-mail como `subject` passa a registrar um dado pessoal. O recomendado continua sendo um id, como no ADR 0352;
  - quem se autentica por token de API, sem sessão, aparece com o ator vazio.
- **Migração e compatibilidade:** aditiva: um campo a mais nos eventos. Filtros que comparavam o conjunto exato de campos precisam aceitar `actor`.
- **Fora deste incremento:**
  - o ator vindo de tokens de API;
  - a gravação das decisões em banco.

## Verificação

- **`a_sensitive_action_logs_the_allow_too_and_every_event_carries_the_actor`** (`crates/rors-web/tests/policy_events.rs`) confere:
  - os campos exatos da negação comum e dos eventos da action sensível, com o ator vazio;
  - o `user:42` dentro de `rors_core::actor::in_request`.
- **`the_audit_events_carry_the_session_subject_as_the_actor`** (`examples/hello/tests/policy_audit.rs`): faz login como `ana` e como `admin` e tenta apagar um produto (`products.delete` é `sensitive`). Confere a negação com `actor=ana` e o permitido com `actor=admin`.
- Os dois testes falham com o ator fixo em vazio.
