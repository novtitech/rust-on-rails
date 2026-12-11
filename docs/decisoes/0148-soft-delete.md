# ADR 0148: soft delete com `#[record(soft_delete)]`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/04 prevê `p.delete(&mut tx)` como "soft delete se `#[record(soft_delete)]`", e o ADR 0004 deixou o atributo com erro de compilação até o recurso existir. Apagar de verdade perde o histórico e quebra referências. Marcar a linha à mão (`deleted_at`) obriga cada consulta a lembrar o filtro, e a consulta que esquece devolve registros "apagados". O filtro precisa ficar no framework, inclusive nas associações e nas operações em lote.

## Decisão

- **Atributo:** `#[record(soft_delete)]` exige o campo `deleted_at: Option<Timestamp>`, conferido na compilação. Sem o campo, a macro recusa e diz como corrigir. Na migration, a coluna é `t.timestamp("deleted_at").nullable()`.
- **Consultas escondem as linhas apagadas por padrão:** `find`, `find_by`, `all`, `page`, `count`, o query builder (`all`, `first`, `count`, `exists`, `paginate`, `cursor_page`, `batches`, as agregações e `update_all`) e as associações acrescentam `deleted_at IS NULL`: a navegação, o `with`, o `join_load`, `has` e `exists` de `belongs_to`, `has_one` e `has_many`, e no `has_many(.., through = J)` tanto as linhas de junção de `J` quanto os alvos. Uma junção com soft delete apagada deixa de ligar os dois lados.
- **Escapes explícitos no builder:** `.with_deleted()` inclui as linhas apagadas e `.only_deleted()` devolve só elas.
- **Apagar marca:** `record.delete(exec)` e `query.delete_all(exec)` fazem `UPDATE … SET deleted_at = <agora> WHERE deleted_at IS NULL AND …`. Uma linha já apagada não é marcada de novo, e `delete` de um registro já apagado devolve `RORS-DB-012`.
- **Restaurar e apagar de verdade:** `record.restore(exec)` limpa `deleted_at` e devolve o registro (só de linha apagada; senão, `RORS-DB-012`). `record.hard_delete(exec)` e `query.hard_delete_all(exec)` executam o `DELETE`; o `hard_delete_all` sem filtro é recusado como o `delete_all` (`RORS-DB-016`). Para esvaziar a lixeira, filtre por `deleted_at` (por exemplo, as apagadas há mais de 30 dias).
- Records sem o atributo não mudam: `delete` continua sendo o `DELETE`.

## Alternativas consideradas

- **Escopo padrão genérico (`default_scope`):** resolveria o soft delete e outros filtros, mas esconder condições arbitrárias torna as consultas difíceis de ler, e o Rails é conhecido pelos problemas que isso causa. Um único filtro com nome fixo e escapes explícitos é previsível.
- **Coluna booleana `deleted`:** perde o momento da exclusão, que é útil para expurgo e auditoria, sem ganho de desempenho relevante.
- **Mover as linhas para uma tabela de arquivo:** mantém as tabelas enxutas, mas duplica o schema e torna a restauração uma cópia entre tabelas.

## Consequências

- Índices únicos continuam valendo para as linhas apagadas: recriar um registro com o mesmo e-mail de um apagado viola a unicidade. Quem precisa reaproveitar o valor cria um índice parcial (`WHERE deleted_at IS NULL`) com `m.sql(up, down)` na migration.
- Navegar para um `belongs_to` cujo alvo foi apagado se comporta como alvo ausente (`RORS-DB-012`); use `with_deleted()` no builder do alvo para alcançá-lo.
- A chave estrangeira não protege contra o soft delete: os filhos de um pai apagado continuam no banco e aparecem nas consultas diretas a eles. Apagar em cascata, se desejado, é feito pela action, na mesma transação.
- `sql!` não recebe o filtro: SQL escrito à mão é responsabilidade de quem o escreve.
