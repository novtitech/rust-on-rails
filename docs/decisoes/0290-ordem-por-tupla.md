# 0290. Ordem por tupla de critérios

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0155](0155-join-tipado.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

O exemplo do "Design completo" do query builder no docs/04 ordena por dois critérios numa chamada só: `.order((products::price.desc(), products::name.asc()))`. O `QueryOf::order` e o `Joined::order` aceitavam um `Order` por chamada, e vários critérios pediam várias chamadas. O `select` já aceita tuplas, e a mesma forma na ordem deixa a consulta mais próxima do que o agente lê na documentação.

## Decisão

1. **`QueryOf::order` aceita um `Order` ou uma tupla de dois a quatro,** pelo trait selado `QueryOrder<R>`. Os critérios entram na ordem da tupla, depois dos já pedidos, e o `id` continua desempatando no fim.
2. **`Joined::order` aceita uma tupla de dois a quatro critérios, com as tabelas misturadas:** `.order((posts::title.asc(), authors::name.desc()))`. Cada elemento escolhe o lado pelo próprio tipo, como o `Order` solto.
3. **A chamada com um `Order` não muda.** O tipo do parâmetro passa de `Order<R>` para `impl QueryOrder<R>`, e o código que já existe compila igual.
4. **Uma tupla de um elemento não é aceita.** Para um critério, o `Order` solto basta.
5. **Fora deste incremento:**
   - tuplas no `order` depois do `select` (`Selected::order` e `JoinedSelect::order`; chegaram no ADR 0291);
   - tuplas na janela (`partition_by(..).order(..)`; chegaram no ADR 0292).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um método novo, `order_by((..))` | Duas formas de ordenar a mesma consulta; a regra é uma forma óbvia para cada coisa |
| Aceitar um `Vec<Order<R>>` | No join, os lados têm tipos diferentes e não cabem no mesmo vetor; a tupla mantém o tipo de cada um |

## Consequências

- **Positivas:** a ordem por vários critérios cabe numa chamada, como no exemplo do docs/04, também no join.
- **Negativas:** o parâmetro do `order` deixa de ser um tipo concreto; um erro de tipo cita o `QueryOrder` ou o `JoinOrder` em vez do `Order`.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `order_takes_a_tuple_of_criteria_in_its_order`, no SQLite e no PostgreSQL. Ele confere a tupla sem join, a ordem entre uma chamada solta e uma tupla, e a tupla com as duas tabelas no join.
- **Provas de falha:** com a tupla ignorada no `QueryOf` ou no `Joined`, o teste falha.
