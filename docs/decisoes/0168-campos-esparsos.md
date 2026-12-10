# 0168. Campos esparsos com `?fields=`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [ADR 0044](0044-generate-api.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

A docs/08 §8.4 prevê campos esparsos: `?fields=id,name,price` devolve só os campos pedidos. Um cliente móvel, ou um agente que só precisa dos nomes, recebe hoje cada recurso inteiro, e paga em banda e em tokens pelo que descarta.

## Decisão

1. **`rors::Fields`**, um extrator que lê `?fields=` e confere a lista:
   - nomes separados por vírgula, com espaços em volta ignorados e repetições descartadas;
   - cada nome com letras ASCII, dígitos e `_`;
   - até 64 nomes e 1 KiB.

   Um `?fields=` vazio, repetido ou fora disso é `400` (`RORS-WEB-400`). Sem o parâmetro, a resposta vai inteira.
2. **`rors::Sparse<T>`**, a resposta. A action escolhe onde a seleção vale:
   - `fields.select(valor)`: num objeto ou numa lista de objetos;
   - `fields.select_items(pagina)`: nos `items` de um `Paginated` ou `CursorPage`, sem tocar em `total`, `next_cursor` e o resto da página.

   `fields.includes("nome")` deixa a action pular um trabalho caro quando o campo não vai na resposta.
3. **A lista de campos aceitos é a do tipo serializado.** Um nome que nenhum objeto da resposta tem é `400`, com os nomes disponíveis. Uma lista vazia aceita qualquer nome, porque não há o que conferir. A seleção só remove campos, e o DTO separado do Record ([ADR 0044](0044-generate-api.md)) continua sendo a fronteira do que pode sair.
4. **Seleção depois da serialização:** o tipo é serializado para `serde_json::Value`, filtrado e escrito. Isso custa uma serialização intermediária só quando o parâmetro vem; sem ele, `Sparse<T>` escreve como `Json<T>`.
5. **No OpenAPI:** o `#[action]` trata `Sparse<T>` como `Json<T>`, e o documento mostra o esquema completo de `T`. A action que recebe `Fields` ganha o parâmetro de query `fields` (`style: form`, `explode: false`: uma lista separada por vírgula, de 1 a 64 nomes).
6. **No exemplo:** o `categories.index` do `hello` aceita `?fields=`.
7. **Fora deste incremento:**
   - campos aninhados (`fields=parent.name`), que chegaram no [ADR 0199](0199-campos-esparsos-aninhados.md);
   - a projeção na consulta SQL (o `SELECT` ainda traz todas as colunas);
   - o `Fields` no código gerado pelo `rors g api` (chegou no [ADR 0309](0309-campos-esparsos-no-generate-api.md)).

## Alternativas consideradas

- **Whitelist declarada na action** (`Fields::allow(&["id", "name"])`): repete os nomes do DTO e sai de sincronia com ele.
- **Projeção no SQL:** economiza também o banco, mas exige saber, na consulta, como cada campo do DTO sai das colunas; fica para depois, sobre o `select` do query builder.
- **Filtrar sempre os `items`, quando houver:** ambíguo para um recurso que tem um campo `items`; a escolha explícita entre `select` e `select_items` evita a adivinhação.

## Consequências

- **Positivas:** respostas menores sem DTO por cliente, e um erro que diz quais campos existem.
- **Negativas:** com `?fields=`, a resposta passa por um `Value` intermediário; o banco ainda lê todas as colunas.
