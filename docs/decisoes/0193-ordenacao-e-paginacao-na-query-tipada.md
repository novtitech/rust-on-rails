# 0193. Ordenação na query tipada e cursor preso à ordem

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0072](0072-paginacao-por-cursor.md), [ADR 0105](0105-cursor-por-outra-coluna.md), [ADR 0179](0179-ordenacao-pedida-pelo-cliente.md), [ADR 0044](0044-generate-api.md), [docs/08 §8.4](../08-sistema-web.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O `rors g api` gera a lista com `Query<ListParams>`, e o `ListParams` tem `#[serde(deny_unknown_fields)]`. Por isso, um `?sort=` lido pelo extrator `Sorting` ([ADR 0179](0179-ordenacao-pedida-pelo-cliente.md)) era `400` na mesma requisição: o `ListParams` não conhece o campo. Havia duas saídas:

- aceitar campos desconhecidos na query;
- declarar o `sort` na própria struct.

A primeira desligaria, para todos os parâmetros, a proteção que recusa os que não foram previstos. Um `?sotr=` com erro de digitação seria ignorado em silêncio, e o cliente receberia uma lista na ordem errada sem saber.

Havia também dois problemas na paginação:

- **O cursor não estava preso à ordem.** O cursor do `cursor_page_by` ([ADR 0105](0105-cursor-por-outra-coluna.md)) levava só o valor e o `id` (`<valor>_<id>`). Ele estava documentado como válido só para a mesma coluna e direção, mas nada conferia isso. Reaproveitado em outra ordem, o `next_cursor` de `?sort=name` pulava ou repetia linhas sem erro, e o cliente não tinha como perceber.
- **O limite do código gerado não batia com a documentação.** O `ListParams` gerado documentava "no máximo 100", mas o limite real era o `MAX_PAGE_SIZE` (1000).

## Decisão

1. **`Sorting` também é campo de uma struct de query.** Ele implementa `Deserialize`, com as mesmas regras do extrator (até 8 campos e 512 bytes, nomes com letras ASCII, dígitos e `_`, sem repetir campo), e `TsType` (texto no contrato). `pub sort: Option<Sorting>` num struct com `deny_unknown_fields` aceita `?sort=` e continua recusando o resto. Dois `sort=` na query são `400` (campo duplicado), e o OpenAPI lista o parâmetro `sort`.
2. **`Sorting::single(&allowed)`** devolve o único critério pedido, se ele estiver em `allowed`, ou `None`. Mais de um critério, ou um fora da lista, é `400` (`RORS-WEB-400`). A paginação por cursor ordena por uma coluna, mais o `id` no empate.
3. **O cursor do `cursor_page_by` leva a coluna e a direção:** `<coluna>.<a|d>.<valor>_<id>`. Um cursor de outra coluna, de outra direção ou do `cursor_page` é `422` (`RORS-DB-026`), em vez de uma página errada. O cursor continua opaco para o cliente e não é assinado. Forjá-lo não dá acesso a nada, porque os filtros da consulta continuam valendo, e o valor entra como parâmetro, nunca no SQL.
4. **O `rors g api` gera:**
   - `sort: Option<Sorting>` no `ListParams`, que mantém o `deny_unknown_fields`;
   - a lista `SORTABLE`: o `id`, texto, inteiros, `Timestamp` e `Date`, sem `Option` e sem as referências a outros Records;
   - a função `page_of`, que escolhe `cursor_page` ou `cursor_page_by` pela ordem pedida e limita `?limit=` a 100, como a documentação gerada já dizia.

   A CLI avisa que cada campo de `SORTABLE` precisa de um índice em tabelas grandes. O teste gerado confere o `?sort=` válido, os inválidos (`400`) e o cursor de outra ordem (`422`).

## Paginação: por que só cursor no código gerado

- **Escala:** a paginação por cursor não conta o total nem usa `OFFSET`, e o custo da página 1000 é o da página 1.
- **Consistência:** uma linha incluída ou apagada entre duas páginas não faz outra se repetir nem sumir.
- **Limites explícitos:** `?limit=` vai até 100, e o cursor tem no máximo 4096 bytes.
- **Índices:** com um índice na coluna ordenada, cada página é uma busca no índice. Sem o índice, o banco varre a tabela, por isso o aviso da CLI.

A paginação por número (`paginate`, com `total`) continua para telas que mostram "página N de M", como o `categories.index` do `hello`.

## Alternativas consideradas

- **Aceitar campos desconhecidos na query:** falha aberto, como no contexto.
- **Ordenar por vários campos no cursor:** o cursor teria uma tupla de valores, e a condição de "depois do cursor" cresceria com cada campo. Ficou para quando houver demanda. A ordem de vários campos continua com o `Sorting::check` na paginação por número.
- **Assinar o cursor (HMAC):** não protege nada que os filtros já não protejam e exigiria uma chave. O que importa é recusar um cursor de outra ordem, e a coluna e a direção no cursor bastam para isso.

## Consequências

- **Incompatível para clientes que guardaram um cursor:** um `next_cursor` emitido pelo `cursor_page_by` antes desta versão é `422` uma vez, e o cliente recomeça da primeira página. O cursor do `cursor_page` (pelo `id`) não muda.
- As APIs geradas antes não mudam. Para ganhar o `sort`, acrescente o campo e o `page_of`, como o `rors g api` gera hoje.
- Os filtros (`filter[..]`) na mesma struct da query ficam para uma próxima decisão.
