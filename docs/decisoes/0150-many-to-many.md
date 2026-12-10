# ADR 0150: `many_to_many` com tabela de junção sem Record

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0081 entregou o muitos-para-muitos por um Record de junção (`has_many(Tag, through = Tagging)`) e deixou planejado o caso simples, `many_to_many(Tag, join_table = "post_tags")`, em que a junção só tem as duas chaves. Nesse caso, exigir um Record, um changeset e um módulo de colunas para a junção é cerimônia: ligar e desligar dois registros vira `Tagging::create(NewTagging { .. })` e uma busca antes de `delete`.

## Decisão

- **Declaração:** `many_to_many(Alvo, join_table = "tabela")`, com `name` (padrão: o plural do alvo), `fk` (a chave na junção que aponta para este Record, padrão `<este Record>_id`) e `target_fk` (a que aponta para o alvo, padrão `<alvo>_id`). Os nomes são validados como identificadores SQL na compilação. Falta de `join_table`, `fk` igual a `target_fk`, `through`, `scope` ou `order` são recusados com mensagem. `join_table` em outra associação aponta para o `through`.
- **Leitura**, com o mesmo comportamento do `through`:
  - navegação `post.tags() -> QueryOf<Tag>`, com cada alvo uma vez e na ordem de `id`;
  - filtros `posts::tags.has(..)` e `exists()` por subconsulta;
  - `.with(posts::tags)` (e `.then(..)`) em duas consultas: os pares da junção, em blocos, e os alvos.
- **Escrita** no descritor, sem Record da junção:
  - `posts::tags.link(post.id, tag.id, &db)` faz `INSERT … ON CONFLICT DO NOTHING` e devolve `false` se o par já existia;
  - `posts::tags.unlink(post.id, tag.id, &db)` apaga o par e devolve `false` se ele não existia.
  - Um alvo ou origem inexistente dá `RORS-DB-014` (`409`), pela chave estrangeira da junção.
- **Soft delete do alvo** (ADR 0148): a navegação, o `with`, `has` e `exists` ignoram os alvos apagados. A junção não tem soft delete; desligar é apagar a linha.
- **Introspecção:** a associação aparece com `kind = "many_to_many"`, e `foreign_key` é a chave da junção que aponta para este Record.

## Alternativas consideradas

- **Gerar um Record oculto para a junção:** reaproveitaria o `through` por inteiro, mas criaria tipos que o usuário não declarou e que apareceriam em erros de compilação e no `explain model`.
- **`link` com `INSERT` simples:** ligar duas vezes daria `RORS-DB-013` ou duplicaria a linha, conforme o índice. `ON CONFLICT DO NOTHING` torna o `link` idempotente, que é o que a action quer.
- **Métodos no Record (`post.add_tag(..)`):** exigiriam inventar nomes no singular a partir do nome da associação, o que falha com plurais irregulares. O descritor já é o ponto de entrada dos filtros e do `with`.

## Consequências

- A migration da junção deve criar o índice único do par: `m.add_unique_index("post_tags", &["post_id", "tag_id"])`. Sem ele, o `link` repetido duplica a linha. A navegação continua sem repetir o alvo, mas o `unlink` apaga todas as cópias.
- As chaves da junção não são conferidas por tipo na compilação, como no `through`, porque não há Record da junção. Uma coluna errada aparece como erro do banco na primeira consulta.
- Colunas extras na junção (posição, data) continuam pedindo o `has_many(.., through = ..)`.
