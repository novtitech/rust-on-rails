# 0413. `rors generate rename_column`: as fases "expand" e "migrate" de uma renomeação

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0350](0350-dual-write-no-expand-contract.md), [ADR 0369](0369-deprecated-column.md), [ADR 0412](0412-contract-aceito-pela-marca.md), [ADR 0104](0104-generate-data-migration.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

O docs/04 §4.11 divide a renomeação de uma coluna em fases "que o gerador produz e o lint verifica". O lint já confere as quatro fases:
- o `dual_write` ([ADR 0350](0350-dual-write-no-expand-contract.md));
- a marca `deprecated_column` ([ADR 0369](0369-deprecated-column.md));
- o `drop_column` do contract ([ADR 0412](0412-contract-aceito-pela-marca.md)).

O gerador não existia. Cada renomeação pedia três passos à mão: a migration da coluna nova, o atributo no Record e uma migration de dados escrita do zero, porque o `rors g data_migration` gera só o esqueleto.

## Decisão

1. **`rors g rename_column <Record> <campo> <coluna_nova>`** gera as duas primeiras fases, que vão no mesmo deploy:
   - **expand:** a migration `add_<nova>_to_<tabela>`, com a coluna nova anulável. As linhas de antes só a recebem na cópia. O `#[record(..)]` ganha `dual_write(<campo> = "<nova>")`, e o Record passa a gravar nas duas;
   - **migrate:** a migration de dados `backfill_<tabela>_<nova>`, já escrita. Ela copia `<campo>` para `<nova>` em lotes de 500 na ordem do `id`, com `sql!(unchecked: ..)`, porque a coluna nova só entra no `db/schema.rs` depois do `db migrate`. Roda com `rors db data` e é retomável.
2. **O tipo da coluna nova vem do campo:** `i32` vira `integer`, `i64` vira `bigint`, `bool` vira `boolean`, e assim por diante. `String` vira `text`, para caber todo valor da coluna de hoje, seja ela `string` ou `text`. `Option<T>` segue o tipo `T`. Referências, enums e newtypes são recusados com o passo a passo manual: o gerador não sabe recriar a chave estrangeira nem o tipo da coluna.
3. **Recusas antes de gravar:**
   - um Record ou campo que não existe;
   - a coluna nova igual ao campo ou já um campo do Record;
   - o `id`;
   - a coluna do tenant;
   - um `dual_write` já existente nesse campo, ou seja, a fase "expand" já gerada.
4. **O aviso final** diz o próximo passo: publicar o deploy, rodar `rors db data` e recriar na coluna nova os índices e restrições da antiga, que não são copiados.
5. **O `records.rs` passa pelo rustfmt** depois da edição, como o `lib.rs` no `generate port`, para o `rors verify` seguir verde.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `rors g migration --rename`, como os ADRs 0369 e 0370 anotaram | O `generate migration` gera um arquivo; a renomeação mexe também no Record e numa migration de dados. Um comando próprio diz o que faz. |
| A coluna nova com o tipo exato da antiga, lido das migrations | A CLI não tem o DSL das migrations, que vive no binário do app. O tipo do campo é o que o Record grava, e o `db lint` confere a família dele contra a coluna ([ADR 0368](0368-tipo-da-coluna-do-dual-write.md)). |
| Copiar tudo num `UPDATE` só | Numa tabela grande, trava as escritas pelo tempo da cópia. Em lotes, cada transação é curta e a cópia retoma de onde parou. |

## Consequências

- `data_migration` ganhou um ponto de entrada com o corpo pronto (`plan_data_migration`), usado aqui.
- O e2e de um projeto com 1202 linhas copiou todas em quatro lotes, e o `rors verify` passou.

## Fora deste incremento

- As fases "switch" (o campo trocado pela coluna nova e a marca `deprecated_column`) e "contract" (o `drop_column`). A "switch" chegou no ADR 0415, com o `dual_write` invertido no lugar da marca.
- O `kind: "rename_column"` na ferramenta `generate` do MCP e a linha no `AGENTS.md` gerado (chegou no ADR 0414).
- Renomear referências, enums e tabelas.
