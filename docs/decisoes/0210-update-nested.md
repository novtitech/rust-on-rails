# 0210. `update_nested`: alterar o de fora e trocar os changesets de dentro

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0158](0158-changeset-aninhado.md), [ADR 0162](0162-gravacao-aninhada.md), [docs/04 §4.7](../04-camada-de-dados.md#47-relacionamentos)

## Contexto

O `create_nested` (ADR 0162) grava um formulário composto num passo só, mas só na criação. Editar o mesmo formulário (o pedido com os seus itens, o autor com os seus posts) volta aos passos manuais: alterar o de fora, apagar os de dentro que saíram, incluir os novos, tudo numa transação que é fácil esquecer. A ADR 0162 e a docs/04 deixaram "atualizar e apagar os de dentro" previsto. O `accepts_nested_attributes_for` do Rails resolve isso com o `id` de cada item e o `_destroy`, e por isso precisa conferir que cada `id` enviado pertence ao registro de fora: um `id` de outro registro, mandado pelo cliente, altera ou apaga o que não devia.

## Decisão

1. **`record.update_nested(changeset, exec)`**, gerado pelo `#[derive(Record)]` ao lado do `update`, para os changesets que já gravam com o `create_nested` (todo campo `nested` com a `foreign_key`, trait `WritesNested`).
2. **Troca, não casamento por `id`:** os de dentro do changeset passam a ser os de dentro do registro. Na mesma transação:
   1. `prepare` e `validate` do conjunto, como no `update`;
   2. o de fora é alterado (sumiu: `RORS-DB-012`, `404`, e para aí);
   3. as linhas de dentro **deste** registro são apagadas, pelo filtro `chave = id` montado aqui, nunca por `id`s vindos do formulário. Cada par (tabela, chave) é apagado uma vez, antes de qualquer inclusão: dois campos sobre a mesma tabela (`posts` e `pinned`) não apagam o que o outro incluiu;
   4. os de dentro são incluídos com a chave, campo a campo, como no `create_nested`.
3. **Campo vazio** (`Vec` vazio, `None`) apaga os de dentro dele. Num Record de dentro com `soft_delete`, as linhas antigas são marcadas em `deleted_at`, como no `delete_all`.
4. **Transação e erros** como no `create_nested`: no pool, a própria; com `&mut tx`, a do chamador. Os erros de validação e do banco chegam sob o campo (`posts.0.title`, `pinned.title`); uma linha de dentro ainda referenciada por outra tabela é `RORS-DB-014` (`409`). Em qualquer erro, nada é gravado e `self` não muda.
5. `create_nested` e `update_nested` entram na lista de nomes que uma associação não pode usar.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Casar por `id` com `_destroy`, como o Rails | Exige `id` opcional e marcador de remoção em todo changeset de dentro, e conferir que cada `id` é do registro de fora: um esquecimento vira IDOR. Pode vir depois, como opção, se a troca não bastar |
| Apagar e incluir campo a campo | Com dois campos sobre a mesma tabela e chave, o segundo apagaria o que o primeiro incluiu |
| Incluir os de dentro no `update` | Mudaria um método existente, e um `nested` sem chave seria ignorado em silêncio |

## Consequências

- **Positivas:**
  - editar um formulário composto é uma linha, sempre numa transação, e só alcança as linhas do próprio registro.
- **Negativas e riscos:**
  - os de dentro ganham `id`s novos a cada gravação: outra tabela que aponte para eles recebe `RORS-DB-014` (`409`) e a gravação é desfeita. Nesse caso, grave os de dentro um a um;
  - todas as linhas de dentro são reescritas, mesmo as que não mudaram.
- **Migração e compatibilidade:**
  - API nova (`update_nested`); `create_nested`, `update` e o `nested` sem chave não mudam. O `nested_rows`, oculto (`__private`), passou a receber a coluna da chave.
