# 0349. Auditoria das operações em massa e da escrita aninhada

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0348](0348-auditoria-de-records.md), [ADR 0089](0089-insert-all.md), [ADR 0162](0162-gravacao-aninhada.md), [ADR 0210](0210-update-nested.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O [ADR 0348](0348-auditoria-de-records.md) audita as operações por linha. As operações em massa (`insert_all`, `update_all`, `delete_all`, `hard_delete_all`) e a escrita aninhada (`create_nested`, `update_nested`) ficaram de fora. Com isso, uma mudança num Record com `#[record(audited)]` podia sumir da trilha só por ter sido feita em lote. Quem lê a trilha não sabe disso, e uma trilha com buracos invisíveis não serve de evidência.

## Decisão

1. **Num Record com `audited`, as operações em massa gravam uma linha da auditoria por linha tocada.** As ações são:
   - `insert_all`: `create` com as colunas do changeset;
   - `update_all` e `update_all_rows`: `update` com as colunas atribuídas;
   - `delete_all` e `delete_all_rows`: `delete`, que só marca as linhas quando há soft delete;
   - `hard_delete_all`: `hard_delete`.
2. **As chaves das linhas tocadas vêm do próprio comando, com `RETURNING "id"`.** Os dois bancos suportados aceitam `RETURNING` em `UPDATE` e `DELETE`. Não há uma consulta antes, que poderia ver outras linhas que a do comando.
3. **A trilha é gravada em comandos de até 100 linhas** (6 parâmetros cada), abaixo do limite de parâmetros dos dois bancos.
4. **Mesma transação, falha fechada, como no ADR 0348.** Com o pool, a operação abre a sua transação. Se a trilha não for gravada, o comando é desfeito.
5. **Na escrita aninhada, o Record de fora também deixa a sua linha:** `create` no `create_nested` e `update` no `update_nested`. Os de dentro já passam por `insert_all` e `delete_all`, e por isso ficam na trilha quando são auditados.
6. **O `delete` por chave não grava a linha duas vezes.** Com soft delete, ele usa por dentro o mesmo comando do `delete_all`, agora sem a trilha em massa, e grava só a sua própria linha.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Recusar as operações em massa num Record auditado | Empurra a aplicação para laços de operações por linha, mais lentos e sem a garantia de um comando só |
| Ler as chaves com um `SELECT` antes do comando | Duas consultas; sem lock, o `SELECT` pode ver linhas diferentes das que o comando toca |
| Uma linha da auditoria por comando, com a lista de chaves | A trilha de uma linha (`audit::trail`) deixaria de ser uma consulta pela chave |

## Consequências

- **Positivas:**
  - a trilha de um Record auditado cobre todas as operações do Record. Só o `upsert` e o `sql!` ficam de fora.
- **Negativas e riscos:**
  - uma operação em massa num Record auditado grava tantas linhas na trilha quanto as que tocou, em comandos de 100;
  - o número devolvido pelas operações em massa auditadas vem do `RETURNING`, e não da contagem do banco. Os dois são iguais.
- **Migração e compatibilidade:**
  - aditiva para quem não usa `audited`. Quem já usava ganha linhas novas na trilha.
- **Fora deste incremento:**
  - o `upsert` (a ação seria `create` ou `update` conforme a linha existisse, o que o comando não informa nos dois bancos do mesmo jeito; chegou no ADR 0353);
  - o `sql!`, que não passa pelo Record.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `bulk_writes_on_an_audited_record_leave_one_trail_line_per_row`, no SQLite e no PostgreSQL, confere:
  - `insert_all` com o ator, `update_all` com as colunas atribuídas, `delete_all` e `hard_delete_all`, na trilha de cada linha;
  - 150 linhas, mais que um comando da trilha comporta, todas registradas;
  - `create_nested` e `update_nested`, com a linha do de fora e as de dentro;
  - o ator longo, que desfaz o `update_all`.
- **Teste do ADR 0348:** `an_audited_record_leaves_a_trail_of_who_changed_which_columns_and_when` continua conferindo uma linha só por `delete`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - as operações em massa sem a trilha;
  - o pool usado sem transação própria;
  - o `delete` por chave gravando a linha duas vezes;
  - só o primeiro comando de 100 linhas gravado;
  - o `insert_all` sem a trilha;
  - o `create_nested` sem a linha do de fora;
  - o `update_nested` sem a linha do de fora.
