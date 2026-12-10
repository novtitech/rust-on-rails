# 0291. Tupla na ordem depois do `select`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0290](0290-ordem-por-tupla.md), [ADR 0278](0278-ordem-por-agregacao.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

O ADR 0290 deu ao `order` da consulta e do join uma tupla de critérios e deixou de fora o `order` depois do `select`. Ali a ordem aceita também agregações (ADR 0278), e um relatório comum ordena por uma agregação e desempata por uma coluna: "autores pelo número de posts e, no empate, pelo nome". Sem a tupla, a mesma consulta pedia duas chamadas, e a forma ficava diferente da do `order` antes do `select`.

## Decisão

1. **`Selected::order` aceita uma tupla de dois a quatro critérios,** cada um uma coluna (`authors::name.asc()`) ou uma agregação (`count_star().desc()`), na ordem da tupla.
2. **`JoinedSelect::order` aceita o mesmo, com as tabelas misturadas:** `.order((count_star::<Post>().asc(), authors::name.asc()))`.
3. **As regras do ADR 0278 valem para cada elemento:** uma coluna solta fora do grupo é recusada, e a agregação sem `group_by` nem agregação na projeção também (`RORS-DB-031`).
4. **A chamada com um critério não muda.** Os traits `SelectOrder` e `JoinSelectOrder`, já selados, ganham as tuplas.
5. **Fora deste incremento:** tuplas na janela (`partition_by(..).order(..)` e `order_by(..)`; chegaram no ADR 0292).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter a tupla só antes do `select` | A mesma consulta teria duas formas de ordenar conforme o lugar da chamada |

## Consequências

- **Positivas:** o `order` tem a mesma forma antes e depois do `select`, com e sem join.
- **Negativas:** nenhuma além das do ADR 0290.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `order_takes_a_tuple_of_criteria_in_its_order`, no SQLite e no PostgreSQL, confere também a tupla depois do `select` e a tupla com agregação e coluna no join agrupado, numa ordem diferente da do grupo.
- **Provas de falha:** com a tupla ignorada no `Selected` ou no `JoinedSelect`, o teste falha.
