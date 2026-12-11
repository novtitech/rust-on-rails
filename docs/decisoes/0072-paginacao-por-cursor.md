# 0072. Paginação por cursor (`cursor_page`) na camada de dados e na API gerada

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0044](0044-generate-api.md), [docs/04](../04-camada-de-dados.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O `paginate(página, tamanho)` faz duas consultas: o total (`COUNT(*)`) e a página (`LIMIT/OFFSET`). Serve às páginas do `scaffold`, que mostram "página 3 de 10", mas tem dois problemas numa API:

- o custo cresce com a página, porque o banco lê e descarta as linhas puladas, e o `COUNT(*)` relê a tabela a cada chamada;
- entre duas chamadas, uma linha incluída ou apagada desloca as seguintes: um cliente que percorre a coleção vê linhas repetidas ou perde linhas.

O docs/08 §8.4 prevê `?cursor=…&limit=…` para as APIs, e o ADR 0044 deixou o cursor como próximo passo do `rors g api`.

## Decisão

1. **`QueryOf::cursor_page(after, limit, &db)`** devolve `CursorPage<T>` com `items`, `limit` e `next_cursor` (`null` na última página). A consulta é `WHERE <filtros> AND id > <cursor> ORDER BY id LIMIT <limit + 1>`: a linha a mais diz se há página seguinte, sem contar o total. O `limit` fica entre 1 e `MAX_PAGE_SIZE`, como no `paginate`. `CursorPage::map` converte os itens, e o `CursorPage<T>` tem tipo TypeScript no `rors contracts`.
2. **A ordem é a do `id`.** Uma consulta com `order` é recusada com `RORS-DB-027`: um cursor só pelo `id` numa ordem por outra coluna pularia ou repetiria linhas. O `id` é crescente, então a ordem é a de criação.
3. **O cursor é opaco para o cliente**, que repassa o `next_cursor` recebido. Hoje ele é o `id` da última linha em decimal. Um cursor que não é um inteiro positivo, sem sinal nem zero à esquerda e com até 19 dígitos, é `422` com `RORS-DB-026` e o erro no campo `cursor`. A classe de erro é a de validação porque o `rors-core` não tem uma de `400`, e o cliente recebe o campo com problema. Um cursor forjado com outro número não dá acesso a nada: os filtros da consulta, como o dono, continuam valendo.
4. **O `rors g api` passa a gerar a lista por cursor:** `ListParams` com `cursor` e `limit` (padrão 20), a action devolvendo `CursorPage<<Record>Resource>`, e o teste gerado conferindo o `next_cursor` e o `422` para um cursor inventado. Isso vale para a API com e sem dono. APIs já geradas não mudam. As páginas do `scaffold` continuam com `paginate`, que dá o número da página e o total.

## Alternativas

| Alternativa | Por que não |
|-------------|-------------|
| Cursor em base64 ou assinado | Esconderia o `id`, que a API já devolve em cada item; a assinatura exigiria uma chave só para isso, sem ganho de segurança, porque o cursor não autoriza nada |
| Cursor por qualquer coluna (`created_at`, `name`) | Exige comparar a tupla `(coluna, id)` e codificar o valor da coluna no cursor, com regras de `NULL` por banco; fica para quando houver ordenação por lista permitida (`?sort=`) |
| `Link` com a URL da página seguinte | A action precisaria montar a URL absoluta (host, proxy, prefixo); o `next_cursor` no corpo cobre o cliente TypeScript gerado. O cabeçalho fica planejado |
| Manter `?page=` na API gerada | Mantém os dois problemas do contexto justamente onde clientes percorrem coleções inteiras |

## Consequências

- Listas de API com custo constante por página e sem repetição nem perda de linhas entre chamadas.
- Novos códigos `RORS-DB-026` e `RORS-DB-027`.
- O JSON da lista de uma API gerada daqui em diante é `{"items", "limit", "next_cursor"}`, sem `page`, `per_page`, `total` e `total_pages`. Quem precisa do total usa `count` numa action própria.
- Continuam planejados: ordenação por outras colunas com cursor, o cabeçalho `Link`, `with` (associações) junto com o cursor, filtros e campos esparsos.
