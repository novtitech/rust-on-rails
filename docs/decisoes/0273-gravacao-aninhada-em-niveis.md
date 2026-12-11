# 0273. Gravação aninhada em mais de um nível

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0158](0158-validacao-aninhada.md), [ADR 0162](0162-gravacao-aninhada.md), [ADR 0210](0210-update-nested.md)

## Contexto

O `create_nested` (ADR 0162) grava um changeset e os de dentro dele numa transação, com a chave do de fora em cada um. Um changeset de dentro podia ter os próprios campos `#[changeset(nested(foreign_key = ..))]`, como um post com as etiquetas dele dentro do autor. Os campos dele eram preparados e validados, mas não eram gravados: os de dentro iam para o banco num `INSERT` só, pelas colunas, e os netos ficavam para trás sem aviso. O ADR 0162 deixou "mais de um nível" para depois, e a doc 04 dizia que isso ainda não existia.

## Decisão

1. **A gravação desce por todos os níveis.** Um changeset de dentro que também grava os dele (o `#[derive(Changeset)]` implementa `WritesNested` quando todo campo `nested` dele declara a `foreign_key`) é gravado um a um. Primeiro a linha dele, depois os de dentro dele, com a chave dele. Os demais continuam num `INSERT` só, como antes.
2. **Como o de fora sabe:** o trait `Changeset` ganha o método oculto `__into_nested_parts`, que devolve as colunas e os campos de dentro. O padrão devolve o próprio changeset, e o derive o troca só num changeset com `WritesNested`. Um changeset escrito à mão continua compilando, sem mudança.
3. **Tudo na mesma transação** do `create_nested` ou do `update_nested`. Uma recusa do banco em qualquer nível desfaz tudo. O erro fica sob o caminho dos campos (`posts.taggings.tag_id`). Os erros de validação já vinham com o caminho inteiro (`posts.1.title`), porque a validação já descia por todos os níveis.
4. **O `update_nested` troca só o primeiro nível,** como no ADR 0210: apaga os de dentro do Record e grava os novos, já com todos os níveis abaixo. Para os netos dos de dentro antigos, vale o `on_delete` da chave estrangeira:
   - com `Restrict`, o padrão seguro, o banco recusa apagar o de dentro que tem netos: `RORS-DB-014` (`409`), e nada muda;
   - com `on_delete(OnDelete::Cascade)`, os netos vão junto.

   O framework não apaga os netos por conta própria: quem decide se eles podem sumir é o schema.
5. **Profundidade:** não há limite no código, porque a recursão passa por futuros alocados (`Box<dyn ..>`). A profundidade vem do tipo e do corpo da requisição, já limitado pelo tamanho do corpo e pela recursão máxima do `serde_json`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Recusar na compilação um changeset de dentro com campos `nested` | Fecharia o buraco, mas sem dar o recurso; o formulário de autor com posts e etiquetas é comum |
| Apagar os netos no `update_nested` antes de trocar os de dentro | Apagaria dados que o schema protege com `Restrict`; a regra de exclusão pertence ao banco |
| Gravar todos os de dentro num `INSERT` com `RETURNING id` e depois os netos | Exige casar as linhas devolvidas com os changesets na ordem, e o SQLite não garante a ordem do `RETURNING` num insert múltiplo |

## Consequências

- **Positivas:**
  - Formulários de três níveis (autor, posts, etiquetas) são gravados num passo só, numa transação.
  - Os netos não somem mais sem aviso.
- **Negativas:**
  - Os de dentro com netos são gravados um a um: um `INSERT` por linha no nível do meio.
  - O `update_nested` com netos exige `Cascade` na chave para trocar os de dentro que já têm netos; com o padrão, a troca é recusada.
- **Fora deste incremento:**
  - devolver os Records de dentro;
  - atualizar os de dentro no lugar, em vez de trocá-los (o `_destroy` do Rails).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `create_nested_writes_every_level_with_the_key_of_the_level_above` roda no SQLite e no PostgreSQL e cobre:
  - o autor com dois posts e três etiquetas, cada etiqueta com a chave do próprio post e o `prepare` do nível do meio aplicado;
  - um título em branco no segundo post: `422` com `posts.1.title`, e nada gravado;
  - uma etiqueta com uma tag inexistente, recusada pela chave estrangeira: nada gravado (o autor, os posts e as etiquetas continuam com 1, 2 e 3 linhas);
  - o `update_nested` com `Restrict`: recusado com `RORS-DB-014`, e os posts e as etiquetas ficam como estavam.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - gravar todos os de dentro num `INSERT` só (o comportamento antigo);
  - o derive sem o `__into_nested_parts`;
  - os de dentro sem a chave do de fora.
