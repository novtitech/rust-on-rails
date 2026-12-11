# 0105. Paginação por cursor em outra coluna (`cursor_page_by`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0072](0072-paginacao-por-cursor.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O `cursor_page` ([ADR 0072](0072-paginacao-por-cursor.md)) pagina só na ordem do `id`. Listas comuns de API ordenam por outra coluna: "os mais recentes primeiro" (`created_at` decrescente) ou "por nome". Com `paginate`, voltam o custo que cresce com a página e as linhas repetidas ou perdidas entre chamadas. O ADR 0072 adiou o cursor por outra coluna porque ele exige comparar a tupla `(coluna, id)`, guardar o valor da coluna no cursor e decidir o que fazer com `NULL`. A docs/04 previa `.cursor_after(products::created_at, cursor, 24)`.

## Decisão

1. **`QueryOf::cursor_page_by(coluna, Sort::Asc | Sort::Desc, after, limit, &db)`** devolve o mesmo `CursorPage<T>` do `cursor_page`. A consulta é `ORDER BY coluna <dir>, id <dir>` com `WHERE coluna > v OR (coluna = v AND id > i)` (com `<` em `Desc`), mais a linha a mais que diz se há página seguinte. O `id` desempata na mesma direção, então colunas repetidas não fazem linhas se repetirem nem sumirem. O nome segue o `cursor_page`, em vez do `cursor_after` previsto, para as duas aparecerem juntas e devolverem o mesmo tipo.
2. **Só colunas sem `NULL` e com valor exato:** texto, `i16`, `i32`, `i64`, `Timestamp`, `Date` e `Id`, pela trait selada `CursorKey`. Uma coluna `Option` ou `f64` não compila, com mensagem que diz quais servem. `NULL` exigiria regras diferentes por banco (`NULLS FIRST`), e um `f64` no cursor exigiria um texto exato.
3. **O cursor é `<valor>_<id>`**, opaco para o cliente e só com `[0-9a-f_-]`, sem escape na URL: inteiros e `Id` em decimal, `Timestamp` em microssegundos desde 1970, `Date` como `AAAA-MM-DD` e texto em hexadecimal do UTF-8. A leitura é estrita (forma canônica, hexadecimal minúsculo, UTF-8 válido, `id` positivo) e recusa cursores de mais de 4096 caracteres antes de decodificar. Um cursor que não serve é `422` com `RORS-DB-026`, como no `cursor_page`. Forjar um cursor não dá acesso a nada: os filtros da consulta continuam valendo.
4. **A direção vem no argumento, e `order` na consulta é recusado** com o código novo `RORS-DB-036`. O `RORS-DB-027` cita o `cursor_page` e a ordem do `id`, e reaproveitá-lo daria uma mensagem errada.
5. **`Sort` e `CursorKey` ficam em `rors::record`**, fora do prelude: `Sort` é um nome comum, que colidiria com tipos da aplicação.
6. **O `rors g api` não muda:** a lista gerada continua por `id`. Ordenação escolhida pelo cliente (`?sort=`) continua planejada, e vai precisar de uma lista permitida de colunas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `order(coluna.desc())` e `cursor_page` aceitando a ordem | `Order<R>` não guarda o tipo da coluna, necessário para ler e escrever o valor no cursor; mudar `Order` quebraria a API |
| Comparação de tupla `(coluna, id) > (v, i)` | Também funciona nos dois bancos, mas o `OR` explícito usa os mesmos operadores do resto do query builder e o mesmo índice `(coluna, id)` |
| Cursor em JSON ou base64 | JSON precisaria de escape na URL; base64 traria uma dependência só para isso. O hexadecimal dobra o tamanho só das colunas de texto |
| Aceitar colunas `Option` com `NULLS LAST` | Regra diferente por banco e pela direção; fica para quando houver necessidade concreta |

## Consequências

- **Positivas:**
  - listas por data ou por nome com custo constante por página e sem linhas repetidas nem perdidas.
- **Negativas e riscos:**
  - uma linha cuja coluna muda entre duas páginas pode mudar de lugar na ordem, como em qualquer paginação por uma coluna que muda. A documentação recomenda colunas que não mudam;
  - o desempenho depende de um índice em `(coluna, id)`, que a aplicação cria na migration.
- **Migração e compatibilidade:**
  - método novo, tipos `Sort` e `CursorKey`, a variante `DbError::CursorByWithOrder` e o código `RORS-DB-036`. Nada muda para quem usa `cursor_page`.
