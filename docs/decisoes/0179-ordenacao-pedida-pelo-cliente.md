# 0179. Ordenação pedida pelo cliente (`?sort=`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0105](0105-cursor-por-outra-coluna.md), [ADR 0168](0168-campos-esparsos.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

A tabela de convenções de API da docs/08 prevê `?sort=-created_at,name` com uma lista de campos permitidos. As colunas do query builder são tipadas (`categories::name.asc()`), e a direção só se sabe na requisição. Sem apoio do framework, cada action escreveria o próprio parser, e o erro comum é aceitar qualquer coluna. Ordenar por um hash de senha ou por um saldo revela a ordem desses valores, mesmo que eles não apareçam na resposta.

## Decisão

1. **`rors::Sorting`**, um extrator que lê `?sort=`:
   - os campos vêm separados por vírgula, e um `-` na frente indica ordem decrescente;
   - cada campo tem letras ASCII, dígitos e `_`, com no máximo 8 campos e 512 bytes;
   - um `sort` vazio, repetido, com o mesmo campo duas vezes ou fora do formato é `400` (`RORS-WEB-400`).
2. **Lista de campos permitidos obrigatória:**
   - `sorting.check(&["name", "created_at"])?` devolve os pares `(campo, Sort)` na ordem pedida;
   - um campo fora da lista é `400`, com a lista na mensagem;
   - não existe "todas as colunas". Sem o parâmetro, a lista vem vazia e a action aplica a própria ordem padrão (`sorting.is_empty()`).
3. **A action liga cada nome à coluna** com o novo `coluna.by(sort)` do query builder:
   - `match field { "name" => categories::name.by(sort), _ => categories::created_at.by(sort) }`;
   - o compilador confere que a coluna existe, e o `id` continua desempatando.
4. **`Sort` muda para o `rors-core`:** o mesmo enum (`Asc`, `Desc`) do `cursor_page_by` passa a morar lá, para que o `rors-web` o entregue sem depender da camada de dados. O `rors::record::Sort` continua existindo, como reexportação.
5. **OpenAPI:** a action que recebe `Sorting` ganha o parâmetro `sort` (`array` de 1 a 8 itens, `style: form`, `explode: false`).
6. **No exemplo:** o `categories.index` do `hello` aceita `name`, `slug` e `created_at`, e o padrão é `name`.
7. **Fora deste incremento:**
   - o `sort` no código do `rors g api`, que pagina por cursor na ordem do `id` ([ADR 0072](0072-paginacao-por-cursor.md)); chegou no [ADR 0193](0193-ordenacao-e-paginacao-na-query-tipada.md);
   - a lista de campos aceitos no documento OpenAPI.

## Alternativas consideradas

- **Aceitar qualquer coluna do Record (`R::COLUMNS`):** falharia aberto, com o vazamento por ordem descrito acima.
- **Mapear nome para coluna numa macro:** ganharia pouco sobre o `match`, que já é conferido pelo compilador.

## Consequências

- **Positivas:** uma forma só de ler a ordenação do cliente, segura por construção.
- **Negativas:** a lista e o `match` repetem os nomes. O `_ =>` final cobre o último campo, porque o `check` já recusou os demais.
