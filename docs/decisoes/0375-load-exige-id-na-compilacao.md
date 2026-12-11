# 0375. O `#[action]` recusa um `Load` numa rota sem `{id}`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0374](0374-extrator-load.md), [ADR 0025](0025-policies-e-check-authz.md)

## Contexto

O extrator `Load<R, P>` do [ADR 0374](0374-extrator-load.md) lê o parâmetro `{id}` da rota. Numa rota sem esse parâmetro, como `/posts/{post_id}`, ele responde `500` (`RORS-WEB-500`). O erro só aparece na primeira requisição com login: sem login, o `401` vem antes e esconde o problema. A revisão de segurança do ADR 0374 sugeriu conferir isso na compilação. O `#[action]` já tem o caminho da rota e a assinatura da função.

## Decisão

1. **O `#[action]` confere a assinatura.** Um parâmetro cujo tipo termina em `Load<_, _>`, com dois argumentos genéricos, exige um segmento exatamente `{id}` no caminho. Valem `Load<..>`, `policy::Load<..>` e `rors::policy::Load<..>`.
2. **A mensagem aponta o tipo do parâmetro.** Ela traz o caminho e as duas saídas:
   - acrescentar o `{id}`;
   - ler o registro na action com `R::query().scoped::<P>(&quem).find(id, &db)`.
3. **A checagem em tempo de execução continua.** Uma rota montada à mão, fora do `#[action]`, ainda responde `500` sem detalhes no corpo em produção.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Conferir no boot, pela lista de actions | A falha viria só ao subir o app; a macro já tem os dois dados e erra no lugar certo |
| Conferir o tipo pelo caminho completo (`rors::policy::Load`) | O `prelude` traz `Load` sem caminho; o nome com dois genéricos distingue do `rors::record::Load<R>`, que tem um só |
| Um nome de parâmetro configurável (`Load<R, P, "post_id">`) | Fica para quando houver rotas aninhadas no planejamento; hoje o `{id}` é a convenção dos geradores |

## Consequências

- **Positivas:** o erro de rota aparece no `cargo build`, apontando o parâmetro, e não em produção.
- **Negativas e riscos:**
  - um tipo do próprio app chamado `Load`, com dois genéricos, recebe a mesma exigência. O contorno é renomear o tipo ou importá-lo com outro nome (`use x::Load as Carga`);
  - um alias (`type PostLoad = Load<Post, PostPolicy>`) escapa da checagem da macro e cai na de execução.
- **Migração e compatibilidade:**
  - uma action que já usava `Load` numa rota sem `{id}` deixa de compilar. Ela falharia em toda requisição com login, então não havia uso correto a preservar.
- **Fora deste incremento:**
  - o nome do parâmetro configurável, para rotas aninhadas;
  - a checagem de leituras no `rors check authz` (chegou no ADR 0376).

## Verificação

- **Teste unitário `load_requires_an_id_segment_in_the_path`** em `rors-macros`. Ele confere:
  - o `{id}` no meio e no fim do caminho, com e sem caminho no tipo;
  - a recusa em `/posts/{post_id}`, em `/posts` e em `/posts/x{id}`, com a mensagem;
  - que um `Load<Post>` de um argumento não é afetado.
- **Prova de falha:** o teste quebra sem a chamada da checagem no `expand_action`.
- **Build real:** uma action temporária em `examples/hello/tests/load.rs` com `GET "/load/sem-id/{slug}"` deixou de compilar, com a mensagem apontando o tipo do parâmetro. O caso do `500` saiu do teste de ponta a ponta do ADR 0374, porque não compila mais.
