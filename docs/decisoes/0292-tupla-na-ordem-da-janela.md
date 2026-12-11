# 0292. Tupla na ordem da janela

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0290](0290-ordem-por-tupla.md), [ADR 0291](0291-tupla-na-ordem-depois-do-select.md), [ADR 0108](0108-funcoes-de-janela.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

Os ADRs 0290 e 0291 deram ao `order` da consulta, do join e da projeção uma tupla de critérios. A ordem de uma função de janela (ADR 0108), em `order_by(..)` e em `partition_by(..).order(..)`, seguia com um critério por chamada. Era o último lugar do query builder em que a ordem tinha outra forma.

## Decisão

1. **`order_by(..)` e `Over::order(..)` aceitam um `Order` ou uma tupla de dois a quatro,** pelo mesmo `QueryOrder<R>` do `QueryOf::order` (ADR 0290): `row_number().over(order_by((authors::active.desc(), authors::score.asc())))`.
2. **Os critérios entram na ordem da tupla,** depois dos já pedidos, e o `id` segue desempatando onde já desempatava.
3. **O método escondido do `QueryOrder` passa a juntar `Order`s num vetor,** em vez de escrever na consulta. É o que deixa o mesmo trait servir à consulta e à janela. O trait é selado e o método é `#[doc(hidden)]`, então ninguém de fora o implementa nem o chama.
4. **A chamada com um critério não muda.**

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um trait novo para a janela | Dois traits para o mesmo conjunto de valores (`Order` ou tupla de `Order`) |

## Consequências

- **Positivas:** a ordem tem a mesma forma em todo o query builder.
- **Negativas:** nenhuma.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `order_takes_a_tuple_of_criteria_in_its_order`, no SQLite e no PostgreSQL, numera com `row_number()` em `order_by` com tupla e em `partition_by(..).order(..)` com uma tupla cujo primeiro critério empata em toda a partição.
- **Provas de falha:** com só o primeiro critério da tupla em `order_by` ou em `Over::order`, o teste falha.
