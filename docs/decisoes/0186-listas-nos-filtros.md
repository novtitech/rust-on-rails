# 0186. Listas nos filtros (`filter[campo][in]`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0180](0180-filtros-pedidos-pelo-cliente.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0180](0180-filtros-pedidos-pelo-cliente.md) criou o extrator `Filter<T>` e deixou as listas (`filter[id][in]=1,2`) fora. Sem elas, o cliente que quer vários valores do mesmo campo faz uma requisição por valor. O query builder já tem `coluna.eq_any(valores)` (`IN (...)`, um parâmetro por valor). A leitura da query pelo `serde_urlencoded` não aceita sequências, então a lista precisa de um tipo que a leia de um texto.

## Decisão

1. **O operador `in`** entra na lista do `Filter`: `filter[campo][in]=a,b,c` vira o campo `campo_in` do tipo `T`, como os outros operadores.
2. **O tipo `rors::FilterList<T>`** lê os valores separados por vírgula e converte cada um com o `FromStr` de `T`:
   - a action o declara como `Option<FilterList<i64>>` e o aplica com `coluna.eq_any(lista)`;
   - `as_slice()`, `into_vec()` e `IntoIterator` dão os valores na ordem em que chegaram.
3. **Limites, com `400` (`RORS-WEB-400`) e o motivo na mensagem:**
   - lista vazia;
   - item vazio (`1,,2`);
   - item que não converte;
   - mais de `MAX_FILTER_LIST` (100) valores.

   Cada valor é um parâmetro do `IN`, então o teto impede uma consulta enorme montada pelo cliente.
4. **No OpenAPI**, `campo_in` vira o parâmetro `filter[campo][in]`, do tipo `string`, com a descrição do formato.
5. **No exemplo:** o `categories.index` do `hello` aceita `filter[slug][in]=a,b`.
6. **Fora deste incremento:**
   - valores com vírgula na lista;
   - intervalos num parâmetro só;
   - o filtro no código do `rors g api` (chegou no [ADR 0194](0194-filtros-na-query-tipada.md), como campos do `ListParams`).

## Alternativas consideradas

- **Repetir o parâmetro (`filter[id][in]=1&filter[id][in]=2`):** o `Filter` recusa o mesmo filtro duas vezes, o que pega erros de digitação, e a vírgula já separa os valores do `?sort=` e do `?fields=`.
- **`Vec<T>` direto no tipo do filtro:** o `serde_urlencoded` não lê sequências, e trocar o leitor exige uma dependência nova.

## Consequências

- **Positivas:** um parâmetro filtra por vários valores, com o teto do `IN` dado pelo framework.
- **Negativas:** um valor com vírgula não cabe na lista.
