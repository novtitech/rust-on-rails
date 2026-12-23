# 0369. `#[record(deprecated_column = "…")]` na fase "switch" do expand/contract

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0350](0350-dual-write-no-expand-contract.md), [ADR 0351](0351-lint-do-dual-write.md), [ADR 0368](0368-tipo-da-coluna-do-dual-write.md), [ADR 0102](0102-lint-de-records.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Na fase "switch" do expand/contract, o código passa a ler a coluna nova (`quantity`) e tira do Record o campo da antiga (`stock`). A coluna antiga continua no banco até a fase "contract". O plano da docs/04 previa marcar a coluna antiga como `#[deprecated_column]`.

Tirar o campo tem uma armadilha. Se `stock` é `NOT NULL` e não tem padrão, toda inserção do Record falha, porque ele não grava mais a coluna. O teste só pega se criar linhas por esse Record, e em produção a falha aparece na primeira inserção depois do deploy. O lint do `dual_write` ([ADR 0351](0351-lint-do-dual-write.md), [ADR 0368](0368-tipo-da-coluna-do-dual-write.md)) confere a fase "expand", e nada confere a "switch".

## Decisão

1. **A marca fica no atributo do struct: `#[record(deprecated_column = "stock")]`, que pode se repetir.** Na fase "switch", o campo já saiu do struct, e não há onde pôr um atributo de campo. A grafia segue a do `dual_write`, que também fica no struct.
2. **A macro confere a marca na compilação.** São erros:
   - um nome de coluna inválido;
   - a coluna marcada que ainda é campo do Record ou destino de um `dual_write` (o Record ainda a lê ou grava);
   - a mesma coluna marcada duas vezes.
3. **A marca entra no registro do Record** (`RecordDef::deprecated_columns`), lido pelo `rors db lint`.
4. **Duas regras novas no `rors db lint`, ambas erros e sem `m.allow(..)`:**
   - `deprecated_column_required`: a coluna marcada é `NOT NULL` e sem padrão no fim das migrations. A correção sugerida é torná-la anulável ou dar um padrão a ela antes do deploy, ou manter o campo até a fase "contract";
   - `deprecated_column_unknown`: nenhuma migration criou a coluna marcada, o que indica erro de digitação.
5. **O que fica quieto:**
   - a coluna marcada que já foi apagada ou renomeada. É o contract feito, e a marca pode sair depois;
   - a tabela que o DSL não criou e a coluna citada em `m.sql`, porque o lint não interpreta esse SQL. Isso inclui o `ALTER TABLE … DROP NOT NULL` que a correção sugere no PostgreSQL.

   O lint de migrations passa a guardar, por coluna, se ela é obrigatória. O DSL só define isso ao criar a coluna.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Atributo no campo (`#[deprecated_column] stock: i32`) | O campo continuaria no struct e o Record o leria; a fase "contract" quebraria as consultas ([ADR 0102](0102-lint-de-records.md)) |
| Acusar toda coluna obrigatória que o Record não tem, sem marca | Records que só leem (relatórios, visões de outra tabela) dariam erro falso; a marca diz que o campo saiu de propósito |
| Aviso em vez de erro | Toda inserção falha; um aviso deixaria o deploy passar |

## Consequências

- **Positivas:**
  - as fases "expand" e "switch" são conferidas antes do deploy;
  - a marca documenta no código qual coluna espera o contract.
- **Negativas e riscos:**
  - `RecordDef` (oculto, preenchido pelo derive) ganha o campo `deprecated_columns`;
  - no SQLite não há `ALTER COLUMN`: a correção é manter o campo até apagar a coluna, ou recriar a tabela.
- **Migração e compatibilidade:**
  - aditiva. Só aparece em Records com a marca.
- **Fora deste incremento:**
  - silenciar o aviso de `drop_column` ([ADR 0043](0043-lint-de-migrations.md)) quando a coluna apagada está marcada (chegou no ADR 0412, como achado aceito);
  - avisar sobre consultas `sql!` que ainda citam a coluna marcada (chegou no ADR 0370);
  - o gerador das fases (`rors g migration --rename`) (as fases "expand" e "migrate" chegaram no ADR 0413, como `rors g rename_column`).

## Verificação

- **Teste da macro em `crates/rors-macros/src/record.rs`:** `a_deprecated_column_is_registered_and_cannot_be_a_field` cobre:
  - o registro da marca;
  - a coluna que ainda é campo;
  - a coluna que é destino de `dual_write`;
  - a marca repetida;
  - o nome inválido.
- **Teste unitário em `crates/rors-record/src/migration/lint.rs`:** `a_deprecated_column_must_accept_inserts_without_it_and_exist` cobre:
  - a coluna anulável e a com padrão;
  - a obrigatória, com a mensagem e a correção;
  - a renomeada e a apagada;
  - a que nunca existiu;
  - o SQL à mão.
- **Teste de ponta a ponta em `crates/rors/tests/records.rs`:** `db_lint_reports_a_deprecated_column_that_still_rejects_inserts_without_it` usa o Record `BinSwitched` do binário de teste:
  - com o schema dos testes, o lint acusa `deprecated_column_required`, e a inserção pelo Record de fato falha no banco;
  - com `stock` anulável, o lint fica quieto;
  - sem `stock`, ele acusa `deprecated_column_unknown`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a coluna obrigatória tratada como opcional;
  - o padrão ignorado;
  - a renomeação que perde a coluna;
  - a coluna apagada tratada como desconhecida;
  - o SQL à mão não ignorado;
  - a regra desligada no `Migrator::lint()`.
