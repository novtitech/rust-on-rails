# 0373. Trait `Policy<R>` com `scope`: o que cada um pode ler, filtrado no SQL

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0201](0201-current-user.md), [ADR 0094](0094-in-query.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac), [docs/04](../04-camada-de-dados.md)

## Contexto

O [ADR 0025](0025-policies-e-check-authz.md) entregou as policies como funções que devolvem `Decision`, aplicadas com `authorize!(..)?`. Funções servem para decidir sobre um registro já carregado. Para leituras, elas pedem carregar primeiro e decidir depois. Numa lista, isso filtra em memória e erra a paginação. Num `GET /orders/{id}`, basta esquecer a decisão para ler o pedido de outra pessoa (IDOR, A01 do OWASP Top 10). O ADR 0025 deixou para depois a trait `Policy<R>` com `scope`, porque faltava o tipo do usuário. O `Current<T>` chegou com o [ADR 0201](0201-current-user.md).

## Decisão

1. **A trait `rors::policy::Policy<R>`**, no `rors-record` e sem HTTP, tem dois itens:
   - `type Subject`, quem consulta (o usuário, o dono de um token, um tenant);
   - `fn scope(subject, query) -> QueryOf<R>`, que acrescenta os filtros do que esse sujeito pode ver.

   As decisões sobre ações continuam como funções com `authorize!` (ADR 0025). A trait não ganha um método por ação.
2. **`QueryOf::scoped::<P>(&subject)`** aplica o escopo. Ele fica num campo próprio da consulta, somado com `AND` a todo `WHERE` que ela gera:
   - leituras, contagens, agregações, paginação, projeções e joins;
   - subconsultas de `in_query`;
   - `update_all` e `delete_all`.

   `update_all_rows` e `delete_all_rows` ignoram os filtros, mas não o escopo: valem para "todas as linhas do escopo". O `scope` recebe uma consulta vazia. Da consulta que ele devolve, valem tudo o que restringe: os filtros, o escopo de outra policy aplicado dentro dele (composição, como tenant e papel) e o `only_deleted()`. Ordem, limite, trava e o `with_deleted()` são ignorados, porque não restringem.
3. **`QueryOf::find(id, exec)`** lê um registro pelo id dentro da consulta. Com o escopo, o registro de outro dono dá o mesmo `RORS-DB-012` (`404`) de um id que não existe, e a resposta não revela que ele existe. É a leitura autorizada de um registro: `Post::query().scoped::<PostPolicy>(&user).find(id, &db)`.
4. **`Policy` entra no `prelude`** e em `rors::policy`, junto de `Decision`, nos apps com banco.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um método por ação na trait (`create`, `update`…), como no exemplo do docs/03 | O ADR 0025 já escolheu funções para as decisões; a trait só cobre o que elas não cobrem, o filtro no SQL |
| Guardar o escopo como mais um `filter` | `update_all_rows` e `delete_all_rows` zeram os filtros e apagariam ou alterariam linhas fora do escopo |
| Responder `403` ao registro fora do escopo | Diria a quem não pode ver que o id existe; o `404` é a resposta de um id que não existe |
| O extrator `Load<T>` já neste incremento | Precisa ligar o id da rota, o `Current<T>` e a policy num tipo só; o `scoped` + `find` dá o mesmo resultado com código comum e serve de base para ele |

## Consequências

- **Positivas:**
  - listas e leituras por id com autorização no SQL, sem filtrar em memória;
  - o registro de outra pessoa responde como inexistente.
- **Negativas e riscos:**
  - o escopo só vale onde a action o aplica. O `rors check authz` ainda não confere as leituras (`GET`), e esquecer o `scoped` continua possível. `Post::find(id)` e `find_by` continuam sem escopo;
  - o escopo vale só para o Record da consulta. O lado ligado de um `join`, o `with` e a navegação por associação (`post.comments()`) não passam pela policy do outro Record;
  - as escritas em massa com escopo limitam quais linhas mudam, mas não conferem os valores novos: um `set` na coluna do escopo (`tenant_id`) tira a linha dele. A coluna e o valor de um `set` não devem vir da requisição;
  - um filtro de associação ou `in_query` sobre um Record sem escopo, montado a partir da requisição, pode revelar dados desse Record por dedução;
  - `delete_all` e `hard_delete_all` com escopo, mas sem filtro, continuam recusados (`RORS-DB-016`). Para apagar todo o escopo, use `delete_all_rows`.
- **Migração e compatibilidade:**
  - aditiva: trait, métodos novos e um campo privado no `QueryOf`. O método privado que montava o `WHERE` mudou de nome por dentro do crate.
- **Fora deste incremento:**
  - o extrator `Load<T>`, que lê o registro do id da rota já pelo escopo (chegou no ADR 0374);
  - a checagem de leituras no `rors check authz` (chegou no ADR 0376);
  - o `scaffold` e a `api` gerarem uma policy com `scope` (chegou no ADR 0377, para o `--owner`);
  - o escopo no lado ligado de joins e preloads;
  - recusar, sob `scoped`, um `set` nas colunas do escopo.

## Revisão de segurança

O agente `auditor-seguranca` revisou a mudança antes do commit. O achado de gravidade alta foi corrigido neste incremento: a primeira versão do `scoped` guardava só os filtros da consulta devolvida pelo `scope` e descartava o escopo de uma policy aplicada dentro dele, o que alargava o escopo em silêncio. Os demais achados (lado ligado dos joins, valores das escritas em massa, oráculo por subconsulta, `find` sem escopo) ficaram registrados nos riscos e no "Fora deste incremento".

## Verificação

- **Teste de ponta a ponta em `crates/rors/tests/records.rs`,** no SQLite e no PostgreSQL: `a_policy_scope_limits_reads_and_bulk_writes_to_what_the_subject_may_see`. Com a `PostPolicy` do teste (cada autor vê os próprios posts, e a moderação vê todos), ele confere:
  - a lista, o filtro somado, a contagem, o join e a moderação sem filtro;
  - uma policy que aplica outra dentro do `scope`, e um `scope` com `only_deleted()`;
  - o `in_query` com a subconsulta escopada;
  - o `find` do post de outro autor com o mesmo `404` e `RORS-DB-012` de um id inexistente;
  - `update_all_rows` e `delete_all_rows` só nas linhas do escopo.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `WHERE` sem o escopo;
  - a subconsulta sem o escopo;
  - o `scoped` que não guarda a condição;
  - o escopo aninhado descartado;
  - o `only_deleted()` do `scope` descartado;
  - o `delete_all_rows` que zera também o escopo;
  - o `find` sem o filtro pelo id.
