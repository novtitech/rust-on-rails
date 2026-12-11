# ADR 0158: changesets aninhados com `#[changeset(nested)]`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti

## Contexto

A docs/04 §4.7 previa a escrita aninhada explícita: no lugar do `accepts_nested_attributes_for` do Rails, um changeset composto (`OrderForm { items: Vec<OrderItemForm> }`) gravado com `insert_all` dentro da transação. O `insert_all` (ADR 0089) já valida uma lista com erros por posição (`2.email`). Faltava validar o formulário inteiro de uma vez: o pedido e os itens, com cada erro no item certo, antes de gravar qualquer coisa.

## Decisão

- **`#[changeset(nested)]`** num campo do changeset. O tipo é outro changeset, um `Option` ou um `Vec` deles, conferido na compilação pelo trait `Nested`, com mensagem em pt-BR.
- **Fora das colunas:** o campo não é gravado (como `skip`). Não aceita `errors_on`, porque os erros dele já têm nome.
- **Validação:** o `validate` do changeset de fora valida também os de dentro. Os erros entram com o prefixo do campo e, numa lista, a posição: `posts.1.title`, `pinned.title`. É o mesmo formato do `insert_all`. As regras do próprio campo continuam valendo, como `length(max = 3)` na lista.
- **`prepare`:** os changesets de dentro são preparados antes do `prepare` de fora, que pode usar os valores já normalizados.
- **Gravação explícita:** o framework não grava os de dentro. O padrão documentado e testado:
  1. `validate` no formulário inteiro;
  2. `create` do de fora numa transação;
  3. a chave dele nos de dentro;
  4. `insert_all` na mesma transação.

  A chave estrangeira, a ordem e o que fazer com os de dentro (criar, ligar, substituir) ficam visíveis na action.

## Alternativas consideradas

- **Gravar os de dentro no `create` do de fora:** exigiria declarar a associação e a chave no changeset e decidir, no framework, entre criar, atualizar e apagar os filhos (o `_destroy` do Rails). Fica planejado para quando houver um caso claro (a criação num passo só chegou depois, com a chave declarada no campo: [ADR 0162](0162-gravacao-aninhada.md)). Este incremento resolve a parte que dá mais erro, a validação conjunta.
- **Validar só no `insert_all` dos filhos:** os erros chegariam depois de gravado o de fora (ou exigiriam desfazer a transação) e sem o prefixo do campo.

## Consequências

- Um formulário com itens responde um `422` só, com os erros de todos os itens, e nada é gravado.
- Nova API pública: o atributo `#[changeset(nested)]` e o trait `validate::Nested`, implementado para changesets, `Option` e `Vec` deles.
- O `validate` continua sem chamar o `prepare`. Quem valida antes de gravar vê os valores como chegaram.
