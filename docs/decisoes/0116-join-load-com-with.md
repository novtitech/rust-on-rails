# 0116. `join_load` combinado com `with`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0107](0107-join-load.md), [ADR 0115](0115-join-load-has-one.md), [docs/04 §4.9](../04-camada-de-dados.md)

## Contexto

O `join_load` ([ADRs 0107](0107-join-load.md) e [0115](0115-join-load-has-one.md)) traz uma associação no mesmo `SELECT`, mas termina a consulta: não dava para carregar também um `has_many` dos mesmos Records. Quem precisava dos dois escolhia entre o `with` para tudo, perdendo o join, e duas consultas montadas à mão. A docs/04 deixou essa combinação planejada.

## Decisão

1. **`JoinQuery::with(L)`** aceita o mesmo `L` do `QueryOf::with` (uma associação, uma tupla, `limit_per`, `filter`, `then`) e devolve um `JoinWithQuery<R, A, L>`, com `all`, `first` e `paginate`.
2. **Ordem de execução:** a consulta com join roda primeiro, com os filtros, a ordem e os limites. Depois, as associações do `with` são carregadas para os Records dela, uma consulta por associação, como no `with` comum. Sem Records, nada mais roda.
3. **Formato:** `With<R, (A::Loaded, L::Output)>`. O alvo do join vem primeiro, e o `with` mantém o próprio formato (uma tupla continua tupla). `into_parts()` separa o Record do par.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar o join como mais um item da tupla do `with` | O join muda a consulta principal, e o `with` não muda; misturar os dois esconderia de onde vem cada consulta |
| Achatar o formato (`(A, B, C)` em vez de `(A, (B, C))`) | Exigiria uma implementação por tamanho de tupla, só para economizar um parêntese |

## Consequências

- **Positivas:**
  - o join e o `with` na mesma chamada, sem consultas montadas à mão.
- **Negativas e riscos:**
  - o formato aninhado precisa de um par de parênteses a mais na desestruturação.
- **Migração e compatibilidade:**
  - tipo e método novos; nada muda no `join_load` sem `with`.
