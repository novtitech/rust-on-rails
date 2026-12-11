# 0194. Filtros declarados na query tipada

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0180](0180-filtros-pedidos-pelo-cliente.md), [ADR 0193](0193-ordenacao-e-paginacao-na-query-tipada.md), [ADR 0044](0044-generate-api.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

O extrator `Filter<T>` ([ADR 0180](0180-filtros-pedidos-pelo-cliente.md)) lê os `filter[..]` da query e ignora o resto. Uma action que também recebe `Query<ListParams>` com `#[serde(deny_unknown_fields)]`, como as do `rors g api`, recusava os mesmos `filter[..]` como campos desconhecidos. Era o mesmo conflito da ordenação ([ADR 0193](0193-ordenacao-e-paginacao-na-query-tipada.md)), e a resposta é a mesma: declarar o parâmetro na struct, sem afrouxar a recusa dos demais.

## Decisão

1. **Um filtro é um campo da struct de query, com o nome da query no `rename` do serde:**

   ```rust
   #[serde(rename = "filter[price][gte]")]
   pub filter_price_gte: Option<i32>,
   ```

   Não há API nova. O serde lê a chave literal, o `deny_unknown_fields` recusa qualquer `filter[..]` não declarado (`400`), e duas ocorrências da mesma chave são `400` (campo duplicado). O `Contract` usa o nome do `rename`, então o OpenAPI lista o parâmetro `filter[price][gte]`, com o tipo e o `///` do campo. O número de filtros fica limitado pela struct.
2. **O `Filter<T>` continua** para actions sem uma struct de query que recuse campos desconhecidos, como o `categories.index` do `hello`. Numa action com `Query<T>` e `deny_unknown_fields`, declare os filtros na struct.
3. **O `rors g api` gera os filtros no `ListParams`**, a partir dos mesmos campos do `SORTABLE`, menos o `id`:
   - igualdade (`filter[campo]`) nos textos;
   - `filter[campo][gte]` e `filter[campo][lte]` nos inteiros, `Timestamp` e `Date`.

   A função `filtered` aplica os filtros antes do `page_of`, e o cursor continua valendo porque os filtros só restringem as linhas. O teste gerado confere que um filtro não declarado é `400`.
4. **Sem `contains` no código gerado.** Um `LIKE '%termo%'` não usa índice e varre a tabela a cada requisição, um custo que o cliente escolheria. Quem precisa de busca acrescenta o campo à mão, com um limite de tamanho, ou usa uma busca indexada.

## Alternativas consideradas

- **`#[serde(flatten)] filter: Filter<T>`:** o serde não combina `flatten` com `deny_unknown_fields`.
- **O `Query<T>` ignorar os `filter[..]` e o `sort`:** o mesmo parâmetro teria dois leitores, e um erro de digitação num filtro passaria sem aviso pela struct.
- **Uma macro de filtros:** mais uma API para algo que o `rename` já resolve, sem ganho para quem lê o código.

## Consequências

- O código gerado tem um campo por filtro, explícito e fácil de apagar. A CLI avisa que cada campo filtrado precisa de um índice em tabelas grandes.
- As APIs geradas antes não mudam.
