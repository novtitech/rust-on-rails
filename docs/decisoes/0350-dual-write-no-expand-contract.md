# 0350. `dual_write`: a fase "expand" do expand/contract

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0102](0102-lint-de-records.md), [ADR 0043](0043-lint-de-migrations.md), [ADR 0089](0089-insert-all.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Renomear uma coluna sem parar a aplicação segue o expand/contract da docs/04 §4.11:

1. **Expand:** cria a coluna nova, e o código passa a gravar nas duas.
2. **Migrate:** uma migration de dados copia os valores antigos.
3. **Switch:** o código passa a ler a coluna nova.
4. **Contract:** a coluna antiga é apagada.

O lint de Records ([ADR 0102](0102-lint-de-records.md)) já recusa apagar uma coluna que um Record ainda lê. Faltava a fase 1: sem ajuda, cada escrita do campo (`create`, `update`, `insert_all`, `update_all`, `upsert`) precisa lembrar de gravar a coluna nova. A que esquecer deixa linhas divergentes, e elas só aparecem depois da troca.

## Decisão

1. **`#[record(dual_write(campo = "coluna_nova"))]`.** Toda escrita do campo grava o mesmo valor na coluna nova. O Record continua lendo só o campo. Vários pares cabem no mesmo atributo.
2. **O derive confere os pares na compilação:**
   - o campo existe e não é o `id`;
   - a coluna nova é um nome SQL válido;
   - a coluna nova não é um campo do Record, nem destino de outro par;
   - cada campo aparece uma vez só.
3. **Todas as escritas por changeset levam a coluna nova:** `create`, `update`, `insert_all`, `upsert` e a escrita aninhada. No `upsert` com `.update(campo)`, a coluna nova entra junto no `UPDATE`.
4. **No `update_all`, um incremento grava `nova = campo + n`.** Ele não grava `nova = nova + n`. O lado direito do `SET` lê os valores de antes do comando, e as duas colunas terminam iguais. Isso vale também nas linhas gravadas antes do expand, em que a coluna nova ainda é nula.
5. **A auditoria ([ADR 0348](0348-auditoria-de-records.md)) lista os campos do Record, não a coluna nova.** A trilha diz o que a aplicação mudou.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gatilho no banco que copia a coluna | SQL diferente por dialeto, invisível para o lint e para quem lê o Record |
| Campo extra no Record para a coluna nova | O Record passaria a ler a coluna antes da migration de dados terminar, e o `rors db lint` não saberia qual das duas é a nova |
| `nova = nova + n` no incremento | Linhas de antes do expand têm a coluna nova nula, e `NULL + n` continua nulo |

## Consequências

- **Positivas:**
  - a fase "expand" é uma linha no Record. O `rors g data_migration` cobre a fase "migrate", e o lint de Records cobre a "contract".
- **Negativas e riscos:**
  - o `sql!` e o SQL escrito à mão não passam pelo Record e não gravam a coluna nova;
  - a coluna nova precisa existir antes do deploy com `dual_write`. Sem ela, a escrita falha no banco.
- **Migração e compatibilidade:**
  - aditiva: `Record` ganha a constante oculta `DUAL_WRITES` (padrão vazio), preenchida pelo derive.
- **Fora deste incremento:**
  - `#[deprecated_column]` e a fase "switch" no `rors db lint` (chegou no ADR 0369);
  - a conferência, no `rors db lint`, de que a coluna nova existe nas migrations (chegou no ADR 0351);
  - o gerador das fases (`rors g migration --rename`).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `dual_write_keeps_the_new_column_equal_to_the_field_on_every_write`, no SQLite e no PostgreSQL. Ele lê a coluna nova por um segundo Record da mesma tabela, que faz o papel do código do deploy seguinte, e confere:
  - `create`, `update` e `insert_all`;
  - `update_all` com `set` e com `increment`, inclusive numa linha de antes do expand;
  - o `upsert` que altera, com `.update(stock)`, e o que inclui;
  - a trilha da auditoria sem a coluna nova.
- **Teste da macro:** `dual_write_copies_a_field_to_a_new_column_and_rejects_the_rest`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - as escritas por changeset sem a coluna nova;
  - a trilha com a coluna nova;
  - o incremento partindo da coluna nova;
  - o `update_all` sem a coluna nova;
  - o `upsert` com `.update(campo)` sem a coluna nova.
