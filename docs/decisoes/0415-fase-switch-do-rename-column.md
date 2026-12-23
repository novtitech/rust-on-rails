# 0415. A fase "switch" do `rename_column`: o campo novo e o `dual_write` invertido

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0413](0413-generate-rename-column.md), [ADR 0414](0414-rename-column-no-mcp.md), [ADR 0350](0350-dual-write-no-expand-contract.md), [ADR 0369](0369-deprecated-column.md), [docs/04 §4.11](../04-camada-de-dados.md)

## Contexto

O [ADR 0413](0413-generate-rename-column.md) gera as fases "expand" e "migrate". Na tabela do docs/04 §4.11, a fase 3 ("switch") trocava o campo `stock` por `quantity` e, no mesmo deploy, punha a marca `deprecated_column = "stock"`: o Record deixava de gravar `stock`.

Isso tem dois problemas:
- **A troca blue/green.** Enquanto a versão N+1 sobe, a N ainda atende e lê `stock`. Se a N+1 só grava `quantity`, a N lê valores velhos. Pior: numa linha criada pela N+1, a N recebe `NULL` num campo `i32` e falha ao decodificar.
- **A coluna obrigatória.** A coluna antiga costuma ser `NOT NULL` sem padrão. Sem o campo, toda inserção do Record falha, e o `db lint` acusa `deprecated_column_required`. Tirar o `NOT NULL` no SQLite pede recriar a tabela, e a CLI não sabe o dialeto do projeto.

## Decisão

1. **`rors g rename_column Product stock quantity --phase switch`** (no MCP, `phase: "switch"`) gera a fase 3, num deploy depois do `rors db data`. O `records.rs` muda em três pontos, sem migration:
   - o campo `stock` do Record passa a se chamar `quantity`;
   - `dual_write(stock = "quantity")` vira `dual_write(quantity = "stock")`: o Record lê a coluna nova e continua gravando a antiga;
   - o mesmo campo muda nos Changesets do Record no arquivo (`#[changeset(for = Product)]`), que só aceitam campos do Record.

   O arquivo passa pelo rustfmt, como na fase "expand". Em `db/seeds/factories.rs`, os literais desses Changesets (`ProductForm { stock: 1, .. }`), que o `rors g model` gera ([ADR 0067](0067-factories-geradas.md)), passam a usar `quantity:`.
2. **A fase 3 continua gravando a coluna antiga.** A versão N lê `stock` em dia durante a troca, e a coluna `NOT NULL` continua recebendo valor nos dois dialetos. A marca `deprecated_column` sai da fase 3 e vai para a "contract".
3. **`--phase` é um enum (`expand`, o padrão, ou `switch`)**, não uma flag, para receber a "contract" depois. Um nome desconhecido é recusado: na CLI com a lista das fases, no MCP com `RORS-AI-008`.
4. **Recusas antes de gravar:**
   - sem `dual_write(<campo> = "<nova>")`, ou seja, sem a fase "expand" desta coluna nova;
   - um campo `<nova>` que já existe (a fase "switch" já gerada);
   - um campo `<campo>` que não existe.
5. **O aviso final e o próximo passo.** O próximo passo é `cargo check`, que aponta cada `.stock` restante: actions, testes e outros arquivos. O aviso diz isso e diz também:
   - a chave JSON dos Changesets muda nos corpos e nas respostas; `#[serde(rename = "stock")]` no campo mantém a chave antiga na API;
   - as consultas `sql!` que citam `stock` também precisam mudar.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Seguir a tabela do docs/04: `deprecated_column` já na fase 3 | Quebra a versão anterior na troca blue/green e exige tirar o `NOT NULL` da coluna antiga, o que o SQLite só faz recriando a tabela. |
| Gerar a migration `ALTER COLUMN .. DROP NOT NULL` só para o PostgreSQL (`sql_for`) | No SQLite a coluna continuaria obrigatória, e as inserções falhariam. A CLI não sabe o dialeto. |
| Renomear também os usos do campo em actions e testes | Um gerador que edita código arbitrário erra em casos que o compilador aponta sem erro. O Record, os Changesets do mesmo arquivo e as factories seguem um formato conhecido, que os geradores escrevem. |
| Uma flag `--switch` | Não acomoda a próxima fase sem outra flag. |

## Consequências

- A fase 3 de uma renomeação passa a ser segura nos dois dialetos e durante a troca blue/green.
- A tabela do docs/04 §4.11 mudou: a marca `deprecated_column` vai para a fase 4.
- O e2e de um projeto com 1202 linhas gerou as três fases (expand, cópia e switch). Um teste no projeto gravou pelo Record trocado e leu o mesmo valor em `stock` e em `quantity`, e o `rors verify` passou.

## Fora deste incremento

- A fase "contract" (`--phase contract`): tirar o `dual_write` e apagar a coluna antiga. Para isso, a marca `deprecated_column` e o `drop_column` precisam de deploys distintos, ou a coluna precisa ser anulável.
- Renomear os usos do campo fora de `records.rs`.
