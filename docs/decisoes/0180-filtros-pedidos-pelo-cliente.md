# 0180. Filtros pedidos pelo cliente (`?filter[campo][op]=`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0179](0179-ordenacao-pedida-pelo-cliente.md), [ADR 0075](0075-documento-openapi.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

A tabela de convenções de API da docs/08 prevê `?filter[price][gte]=10&filter[category]=shoes`, com a lista de campos permitidos declarada num tipo (`ProductFilter`). O `Query<T>` do Axum não lê chaves com colchetes aninhados. Sem apoio do framework, cada action escreveria o próprio parser e converteria os valores à mão. O erro comum é aceitar qualquer coluna, o que permite descobrir valores escondidos filtrando por eles.

## Decisão

1. **`rors::Filter<T>`**, um extrator que lê os pares `filter[..]` da query e desserializa `T`:
   - `filter[campo][op]` vira o campo `campo_op` de `T` (`filter[price][gte]` é `price_gte`);
   - `filter[campo]` vira `campo`, com igualdade;
   - os operadores são `eq`, `ne`, `gt`, `gte`, `lt`, `lte` e `contains`;
   - os demais parâmetros da query ficam para outros extratores (`Query`, `Sorting`, `Fields`).
2. **O tipo é a lista de campos permitidos:**
   - `T` deriva `Deserialize` com `#[serde(deny_unknown_fields)]` e tem campos `Option`;
   - um campo que o tipo não tem é `400`, com os campos aceitos na mensagem;
   - um valor que não converte para o tipo do campo também é `400`;
   - a action aplica cada campo presente com os comparadores do query builder (`products::price.ge(min)`), e o compilador confere coluna e tipo.
3. **Limites:**
   - até 32 filtros;
   - nomes de campo com até 64 letras ASCII, dígitos e `_`;
   - um operador desconhecido, uma chave malformada (`filter[a`) ou o mesmo filtro duas vezes é `400` (`RORS-WEB-400`).
4. **OpenAPI:** com `T: Contract`, cada campo vira um parâmetro de query opcional `filter[campo][op]` (ou `filter[campo]`), com o esquema e a descrição do campo. O sufixo de operador no nome do campo (`_gte`, `_contains`…) é reservado para isso.
5. **No exemplo:**
   - o `categories.index` do `hello` aceita `filter[slug]` e `filter[name][contains]`, este com o mesmo limite de tamanho do `?q=`;
   - o teste de OpenAPI confere os parâmetros de um `Filter<NoteFilter>`.
6. **Fora deste incremento:**
   - listas (`filter[id][in]=1,2`) e intervalos num parâmetro só;
   - o filtro no código do `rors g api` (chegou no [ADR 0194](0194-filtros-na-query-tipada.md), como campos do `ListParams`).

## Alternativas consideradas

- **Um mapa livre `campo → valor`:** a action conferiria os nomes e converteria os tipos à mão, e o OpenAPI não teria o que documentar.
- **Desserializar o aninhado (`price: { gte: 10 }`):** exigiria um desserializador de query com colchetes, uma dependência nova. A forma plana usa o desserializador que o `Query` já tem.

## Consequências

- **Positivas:** a lista de filtros permitidos é um tipo comum, conferido na compilação e documentado no OpenAPI.
- **Negativas:** os nomes do tipo seguem a convenção `campo_op`. Um campo que termina num sufixo de operador é lido como esse operador no OpenAPI.
