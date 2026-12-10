# 0089. `Record::insert_all`: inclusão em massa validada, em lotes e tudo ou nada

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0088](0088-upsert.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

Importar uma planilha ou semear dados com `create` num laço faz uma ida ao banco por linha e, sem transação, deixa metade gravada quando a linha 300 é inválida. A docs/04 previa `Product::insert_all(forms, &tx)`, com `INSERT … VALUES (…),(…)` em lotes pelo limite de parâmetros do banco.

## Decisão

1. **`Record::insert_all(changesets, &db) -> Result<Vec<Record>, DbError>`**, gerado pelo `#[derive(Record)]`, aceita qualquer `IntoIterator` de changesets do Record e devolve os registros na ordem dada.
2. **Valida tudo antes de gravar.** `prepare` e validações rodam em todos; com algum inválido, nada é gravado e o `422` (`RORS-VAL-001`) traz os erros de todos, com a posição no nome do campo (`"1.name"`, `"2.email"`).
3. **Lotes:** um `INSERT … VALUES (…), (…) RETURNING …` por lote de até 1000 linhas, menos se o limite de parâmetros do banco (32.766 no SQLite, 65.535 no PostgreSQL) não couber. Como o `RETURNING` não garante ordem, cada lote é ordenado pelo `id`, que cresce na ordem da inclusão.
4. **Tudo ou nada:** com o pool (`&db`), o `insert_all` abre e confirma a própria transação. Com `&mut tx`, usa a de quem chama. Uma coluna única violada em qualquer lote desfaz tudo e vira `422` no campo, como no `create`, mas sem a posição (o banco não diz qual linha).
5. **Timestamps:** todas as linhas recebem o mesmo `created_at`/`updated_at`.
6. **Fora deste incremento:** inclusão em massa sem `RETURNING` (mais rápida, sem os registros de volta), `COPY` do PostgreSQL e upsert em massa.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `create` num laço dentro de uma transação | Uma ida ao banco por linha; o `insert_all` é a forma óbvia e rápida |
| Validar e gravar lote a lote | Um erro no lote 3 deixaria os lotes 1 e 2 para trás (sem transação) ou perderia os erros dos lotes seguintes |
| Exigir `&mut tx` | O chamador esqueceria a transação para mais de um lote; abrir a própria com o pool é seguro por padrão |
| Erros por posição como `itens[2].email` | O nome do envelope não é conhecido aqui; `"2.email"` é curto e o cliente prefixa se precisar |

## Consequências

- **Positivas:**
  - importações rápidas, validadas por inteiro e sem metade gravada.
- **Negativas e riscos:**
  - todos os changesets e registros ficam na memória ao mesmo tempo; para milhões de linhas, divida a entrada.
- **Migração e compatibilidade:**
  - o `#[derive(Record)]` passa a gerar `insert_all`. Um Record com um método próprio com esse nome deixa de compilar; renomeie o método.
