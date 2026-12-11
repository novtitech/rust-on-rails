# 0348. Auditoria de Records

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0148](0148-soft-delete.md), [ADR 0004](0004-records-e-changesets.md), [docs/04](../04-camada-de-dados.md), [docs/09](../09-seguranca.md)

## Contexto

A docs/09 e a docs/03 planejam `#[record(audited)]`: saber quem alterou o quê e quando, numa tabela que a aplicação não reescreve. Até aqui, o atributo dava erro de compilação ("planejado"). Sem ele, cada aplicação escreve a sua trilha à mão. É fácil esquecer uma operação ou gravar a trilha fora da transação da mudança: aí ela registra o que não aconteceu, ou deixa de registrar o que aconteceu.

## Decisão

1. **`#[record(audited)]` grava uma linha em `rors_audits` a cada `create`, `update`, `delete`, `hard_delete` e `restore` do Record.** A linha tem a tabela, a chave, a ação (`create`, `update`, `delete`, `hard_delete`, `restore`), os nomes das colunas gravadas, o ator e a hora. Um `update` sem colunas não muda nada e não gera linha.
2. **Só os nomes das colunas, nunca os valores.** Valores levariam senhas, tokens e dados pessoais para uma tabela feita para não ser apagada. O "o quê" de uma auditoria de segurança é a coluna alterada; o valor antigo e o novo ficam para um incremento opcional, com a lista de colunas permitidas.
3. **Mesma transação, falha fechada.** Com `&mut tx`, a linha entra na transação do chamador. Com o pool, a operação abre a sua própria transação. Se a linha não for gravada, a mudança também não vale (`RORS-DB-043`, com a migration que falta). Uma trilha que pula mudanças quando falha não serve de evidência.
4. **O ator vem de `rors::record::audit::with_actor("user:42", futuro)`,** um valor de tarefa (`tokio::task_local!`) que vale para tudo o que o futuro fizer. Sem ele, o ator é nulo (o [ADR 0352](0352-ator-da-auditoria-pela-sessao.md) passou a usar quem está logado na sessão). Até 256 bytes (era 255 até o [ADR 0352](0352-ator-da-auditoria-pela-sessao.md)): um ator maior recusa a mudança (`RORS-DB-042`) em vez de ser cortado, porque um ator cortado pode parecer outro.
5. **`rors::record::create_audits_table(m)` cria a tabela numa migration da aplicação,** com índice em `(table_name, record_id)`, como os jobs fazem com `create_jobs_table`.
6. **`audit::trail::<R>(id, &db)` lê a trilha de uma linha,** da mais antiga à mais recente.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gravar o valor antigo e o novo de cada coluna | Leva dados sensíveis e pessoais para uma tabela que não se apaga; pede uma lista de colunas permitidas, que fica para depois |
| Gatilhos (`TRIGGER`) no banco | SQL diferente por dialeto, sem o ator da aplicação e fora do que `rors db lint` e o schema gerado enxergam |
| Gravar a auditoria depois do commit, por um job | A trilha poderia perder mudanças que aconteceram; a garantia é a mesma transação |
| Ator como parâmetro de cada operação | Muda a assinatura de `create`, `update` e `delete` de todo Record, auditado ou não |
| Cortar o ator longo | Dois atores diferentes poderiam virar o mesmo texto |

## Consequências

- **Positivas:**
  - a trilha não diverge das mudanças: as duas saem ou ficam juntas;
  - a trilha não guarda dados sensíveis, e um pedido de exclusão de dados pessoais não precisa tocá-la (desde que o ator não seja um dado pessoal).
- **Negativas e riscos:**
  - cada mudança auditada custa um `INSERT` a mais e, com o pool, uma transação;
  - `insert_all`, `update_all`, `delete_all`, `hard_delete_all`, `upsert`, a escrita aninhada (`create_nested`, `update_nested`) e o `sql!` **não** são auditados neste incremento. Uma aplicação que precisa da trilha completa usa as operações por linha;
  - `Record` ganha a constante oculta `AUDITED` (padrão `false`), preenchida pelo derive.
- **Migração e compatibilidade:**
  - aditiva: o atributo era recusado na compilação, e os Records sem ele não mudam.
- **Fora deste incremento:**
  - as operações em massa e a escrita aninhada (chegaram no ADR 0349; o `upsert`, no ADR 0353);
  - valores antigos e novos de colunas escolhidas;
  - o ator preenchido pelo usuário logado sem `with_actor` (chegou no ADR 0352, pelo `subject` da sessão);
  - hash encadeado e exportação para SIEM ([docs/09](../09-seguranca.md)).

## Verificação

- **Testes em `crates/rors/tests/records.rs`:**
  - `an_audited_record_leaves_a_trail_of_who_changed_which_columns_and_when`, no SQLite e no PostgreSQL, confere:
    - as cinco ações, com as colunas e os atores;
    - a hora de cada linha;
    - o rollback da transação do chamador, que leva a linha junto;
    - o ator longo (`RORS-DB-042`), que desfaz a inclusão feita pelo pool;
    - um Record sem `audited`, que não grava nada.
  - `a_missing_audits_table_fails_the_change_instead_of_skipping_the_trail`: sem `rors_audits`, o `create` falha com `RORS-DB-043` e a linha não fica gravada.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `create` sem a linha da auditoria;
  - o `hard_delete` gravado como `delete`;
  - o pool usado sem transação própria;
  - o derive ignorando o `audited`.
