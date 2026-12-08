# 0108. Funções de janela na projeção (`row_number().over(..)`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0090](0090-projecoes-tipadas.md), [ADR 0091](0091-group-by.md), [ADR 0100](0100-limit-per.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

As projeções tipadas ([ADR 0090](0090-projecoes-tipadas.md)) e o `group_by` ([ADR 0091](0091-group-by.md)) cobrem colunas e agregações por grupo. Perguntas como "a posição de cada produto na categoria", "quantos posts o autor de cada post tem" ou "o total acumulado até cada linha" pedem funções de janela, que calculam sobre outras linhas sem agrupar. Sem elas, a resposta é SQL à mão com `sql!`. A docs/04 previa `.select((products::name, row_number().over(partition_by(products::category_id).order(products::price.desc()))))`. O `limit_per` ([ADR 0100](0100-limit-per.md)) já usa `ROW_NUMBER()` internamente.

## Decisão

1. **Um item de projeção novo, `Window<R, O>`,** que entra no `select` como as colunas e as agregações, sozinho ou numa tupla de até 4. Ele é criado de duas formas:
   - `row_number()`, `rank()` e `dense_rank()` seguidos de `.over(..)`, que dão `i64`;
   - qualquer agregação seguida de `.over(..)` (`count_star().over(..)`, `sum(c).over(..)`), que dá o tipo da agregação.
2. **A janela vem de `partition_by(colunas)` ou `order_by(ordem)`**, e `.order(..)` acrescenta critérios. Sem partição, a janela é a consulta inteira. A ordem usa as mesmas regras de `NULL` do `order` da consulta.
3. **O `row_number` desempata pelo `id`,** como o `limit_per`: o número de cada linha não muda entre execuções. O `rank` e o `dense_rank` não desempatam, porque o empate é justamente o que eles medem.
4. **A agregação com janela mantém o `CAST`** que fixa o tipo nos dois bancos (`sum`, `avg`), agora por fora do `OVER`. Para isso, o `Aggregate` guarda a função e o `CAST` separados. O SQL das agregações sem janela não muda.
5. **Janela não se mistura com agrupamento:** uma projeção com janela e agregação comum, `group_by` ou `having` é recusada antes de ir ao banco com `RORS-DB-031`, e a mensagem sugere separar em duas consultas. Uma janela sobre grupos é válida em SQL, mas as regras de quais colunas podem aparecer ficariam difíceis de conferir e de explicar.
6. **Não há filtro nem ordem pelo resultado da janela.** O `filter` e o `order` da consulta continuam aceitando só colunas, e "os 3 primeiros de cada grupo" continua sendo o `limit_per`. Filtrar por uma janela exigiria uma subconsulta, que fica para quando houver CTE.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar janela junto do `group_by` | Válido no SQL, mas a conferência de colunas do [ADR 0091](0091-group-by.md) teria de considerar os dois níveis; nenhum caso concreto pediu |
| Desempatar `rank` e `dense_rank` pelo `id` | Mudaria o resultado: dois valores iguais deixariam de ter a mesma posição |
| `over` recebendo texto SQL | Sairia da tipagem das colunas e abriria espaço para injeção |

## Consequências

- **Positivas:**
  - posição, contagem por partição e acumulados numa consulta tipada, sem `sql!`.
- **Negativas e riscos:**
  - sem filtro pelo resultado da janela; quem precisa disso usa `limit_per` ou `sql!`.
- **Migração e compatibilidade:**
  - tipos novos `Window`, `Over` e `Ranking` e as funções `row_number`, `rank`, `dense_rank`, `partition_by` e `order_by` em `rors::record`, além do método `over` em `Aggregate`. Os traits ocultos `Item` e `Projection` ganharam um método.
