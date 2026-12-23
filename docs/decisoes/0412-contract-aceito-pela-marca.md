# 0412. O `drop_column` de uma `deprecated_column` é o contract aceito

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0369](0369-deprecated-column.md), [ADR 0370](0370-sql-com-coluna-marcada.md), [ADR 0043](0043-lint-de-migrations.md), [ADR 0102](0102-lint-de-records.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

O expand/contract (docs/04 §4.11) tem quatro fases. Na "switch", o Record deixa de ler a coluna e a marca com `#[record(deprecated_column = "stock")]` ([ADR 0369](0369-deprecated-column.md)). Na "contract", um deploy seguinte apaga a coluna.

O `rors db lint` avisava sobre esse `drop_column` como sobre qualquer outro ([ADR 0043](0043-lint-de-migrations.md)): "a release anterior ainda pode lê-la". Na fase "contract", a release anterior é a da marca, que já não lê a coluna. O aviso pedia um `m.allow(Lint::DropColumn, "..")` com um motivo que a marca já dava.

## Decisão

1. **O `drop_column` de uma coluna marcada sai aceito.** Quando algum Record do binário marca `tabela.coluna` com `deprecated_column`, o achado de `drop_column` dessa coluna vem com `allowed` preenchido. Um achado aceito não conta no `db lint` nem no `rors verify`.
2. **O motivo diz de onde vem a aceitação:** "contract do expand/contract: o Record `X` (arquivo:linha) marca `tabela.coluna` como `deprecated_column`; a marca precisa ter ido num deploy anterior a este". O achado continua na lista, auditável.
3. **O `m.allow(..)` da migration vence**, com o motivo dela.
4. **Só a mesma tabela.** A marca de `orders.name` não aceita o `drop_column` de `products.name`.
5. **As outras conferências continuam.** Um Record que ainda lê a coluna é erro (`record_reads_removed_column`, [ADR 0102](0102-lint-de-records.md)), e o `sql!` que a cita também (`sql_reads_removed_column`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tirar o achado da lista | Some o rastro de que a migration apaga dados. Aceito, o achado mostra o motivo. |
| Exigir o `m.allow(..)` como antes | Repete na migration o que a marca já diz, e o motivo escrito à mão não aponta o Record. |
| Conferir que a marca foi num deploy anterior | O lint lê o código de uma release só e não conhece o histórico de deploys. O motivo deixa a condição escrita. |

## Consequências

- Quem marca a coluna e a apaga no mesmo deploy, pulando a fase "switch", não recebe o aviso. A release anterior ainda leria a coluna. O motivo do achado diz que a marca precisa ter ido antes.
- O `lint` das migrations recebe os Records do binário, como as outras regras que cruzam os dois.

## Fora deste incremento

- O gerador das fases (`rors g migration --rename`) (as fases "expand" e "migrate" chegaram no ADR 0413, como `rors g rename_column`).
