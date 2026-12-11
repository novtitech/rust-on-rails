# 0289. Join por `has_many(.., through = ..)`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0155](0155-join-tipado.md), [ADR 0288](0288-join-por-many-to-many.md), [ADR 0282](0282-join-por-has-many.md), [docs/04 §4.4](../04-camada-de-dados.md)

## Contexto

Depois do ADR 0288, o join tipado aceitava todas as associações de tabela única menos o `has_many(.., through = ..)`. A diferença para o `many_to_many` é que a junção é um Record (`Loan`, entre `Reader` e `Book`), com colunas próprias e, às vezes, soft delete. A navegação (`reader.books()`), o `with` e os filtros `has`/`exists` já ignoram as linhas de junção apagadas.

## Decisão

1. **`Reader::query().join(readers::books)`** junta cada Record a cada alvo ligado por uma linha do Record de junção, um par `(R, T)` por alvo. A condição é `"j"."id" IN (SELECT <alvo> FROM <junção> WHERE <fk> = "p"."id" AND (<condição da junção>))`.
2. **A condição da junção é o soft delete do Record de junção.** Um empréstimo devolvido (apagado) não liga mais, como na navegação, no `with` e no `has`.
3. **Cada alvo entra uma vez por Record,** mesmo com várias linhas de junção para ele (o mesmo livro emprestado duas vezes).
4. **O resto é como no `many_to_many`:** Records sem alvo e alvos apagados ficam de fora, e o `id` do alvo desempata. A condição dos dois mora num tipo interno só (`Links`), com a tabela de junção sem Record (ADR 0288) ou com ele.
5. **A API não muda:** o `HasManyThrough` passa a implementar o `JoinVia`, que é selado.
6. **Fora deste incremento:**
   - colunas do Record de junção no `select` ou no `filter` (por exemplo, a data do empréstimo);
   - mais de um join por consulta (o segundo join, a partir da tabela da consulta, chegou no [ADR 0343](0343-segundo-join.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Juntar o Record de junção como terceira tabela | Repetiria o par a cada linha de junção e pediria um terceiro lado no `filter`, no `order` e no `select`, que hoje têm dois |
| Ignorar o soft delete da junção | O join diria que o leitor tem o livro que a navegação e o `with` já não mostram |

## Consequências

- **Positivas:** todas as associações de uma tabela (`belongs_to`, `has_one`, `has_many`, `through` e `many_to_many`) entram no join tipado.
- **Negativas:** a subconsulta roda por linha da consulta; um índice em `(fk, alvo)` no Record de junção a mantém rápida.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `join_by_has_many_through_pairs_each_record_with_each_target_once`, no SQLite e no PostgreSQL. Ele confere:
  - um par por alvo, também com duas linhas de junção para o mesmo livro;
  - o filtro, a ordem e a projeção pelo alvo;
  - a linha de junção apagada, que deixa de ligar, e o alvo apagado, que sai.
- O `join_by_many_to_many_pairs_each_record_with_each_linked_target` continua passando com o tipo `Links` em comum.
- **Provas de falha:**
  - sem o soft delete da junção, o teste falha (o empréstimo devolvido continua ligando);
  - com as chaves da junção trocadas, falha.
