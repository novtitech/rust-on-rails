# 0353. Auditoria do `upsert`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0348](0348-auditoria-de-records.md), [ADR 0349](0349-auditoria-das-operacoes-em-massa.md), [ADR 0088](0088-upsert.md), [ADR 0350](0350-dual-write-no-expand-contract.md), [docs/04](../04-camada-de-dados.md)

## Contexto

A auditoria de Records ([ADR 0348](0348-auditoria-de-records.md)) e a das operações em massa ([ADR 0349](0349-auditoria-das-operacoes-em-massa.md)) deixaram o `upsert` de fora. Ele grava num só comando (`INSERT … ON CONFLICT … DO UPDATE`), e a resposta do banco não diz se a linha foi incluída ou alterada. Num Record `audited`, um `upsert` mudava a linha sem deixar trilha.

## Decisão

1. **Com `#[record(audited)]`, o `upsert` grava uma linha `create` ou `update` na mesma transação da mudança.** Com o pool, ele abre a sua própria transação; com `&mut tx`, usa a do chamador. Se a linha da auditoria não for gravada, a mudança também não vale (`RORS-DB-042`, `RORS-DB-043`).
2. **No PostgreSQL, o próprio comando diz o que aconteceu:** o `RETURNING` ganha `("xmax" = 0)`. A versão da linha que o `INSERT` cria tem `xmax` zero; a que o `DO UPDATE` cria tem o `xmax` da trava. Não há uma segunda consulta nem janela de corrida.
3. **No SQLite, a chave é procurada antes, dentro da transação da auditoria.** O SQLite serializa as escritas: se outro escritor mudar a linha entre a busca e o `upsert`, esta transação falha (`SQLITE_BUSY`) em vez de deixar a trilha errada. Uma chave com `NULL` nunca conflita no `ON CONFLICT`, e `= NULL` nunca é verdadeiro, então as duas respostas coincidem.
4. **As colunas seguem o `create` e o `update`.** A inclusão lista os campos do changeset. A alteração lista os campos que o `SET` grava, sem a chave. As colunas novas de `dual_write` ([ADR 0350](0350-dual-write-no-expand-contract.md)) e os timestamps ficam de fora nos dois casos. Uma alteração sem campo nenhum não gera linha, como no `update`.
5. **Sem `audited`, o `upsert` não muda:** nem transação, nem consulta, nem coluna extra no `RETURNING`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma ação `upsert` na trilha | Esconde se a linha nasceu ali; quem lê a trilha quer saber quando ela foi criada |
| Buscar a chave antes também no PostgreSQL | No `READ COMMITTED`, outra transação pode incluir a linha entre a busca e o `upsert`, e a trilha diria `create` para uma alteração |
| Dividir em `INSERT … DO NOTHING` e `UPDATE` | Uma linha apagada entre os dois comandos faria o `upsert` falhar, o que muda o comportamento dele |
| Comparar `created_at` e `updated_at` | Só funciona com `timestamps` e falha quando os dois caem no mesmo instante |

## Consequências

- **Positivas:**
  - todo caminho de escrita do Record (`create`, `update`, `delete`, `hard_delete`, `restore`, as operações em massa, a escrita aninhada e o `upsert`) deixa trilha. Falta só o `sql!`, que o framework não interpreta.
- **Negativas e riscos:**
  - o `xmax` é uma coluna de sistema do PostgreSQL. O uso em `ON CONFLICT` é comum, mas não faz parte do contrato documentado do banco. O teste de ponta a ponta confere os dois casos, também na mesma transação;
  - no SQLite, o `upsert` auditado faz uma consulta a mais.
- **Migração e compatibilidade:**
  - aditiva: só muda o `upsert` de Records com `audited`, que até aqui não deixava trilha.
- **Fora deste incremento:**
  - a auditoria do `sql!`.

## Verificação

- **Teste de ponta a ponta em `crates/rors/tests/records.rs`:** `an_audited_upsert_leaves_a_create_or_an_update_line_depending_on_what_it_did`, no SQLite e no PostgreSQL, cobre:
  - a inclusão e a alteração, com as colunas e o ator de cada uma;
  - a inclusão e a alteração na mesma transação do chamador;
  - o rollback, que leva a mudança e a trilha juntas;
  - o ator inválido (`RORS-DB-042`), que desfaz a inclusão feita pelo pool.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `upsert` sem auditoria;
  - o `xmax` invertido (quebra no PostgreSQL);
  - a busca da chave invertida (quebra no SQLite);
  - a alteração listando todo o `SET`, que inclui a coluna nova do `dual_write`.
