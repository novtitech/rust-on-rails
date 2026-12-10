# 0309. Campos esparsos no `rors g api`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0168](0168-campos-esparsos.md), [ADR 0193](0193-ordenacao-e-paginacao-na-query-tipada.md), [ADR 0044](0044-generate-api.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

O extrator `Fields` lê `?fields=id,name`, e o `Sparse<T>` devolve só esses campos (ADR 0168). O código do `rors g api` não os usava: a lista e o `show` gerados respondiam o recurso inteiro. O ADR 0168 deixou o `Fields` no código gerado de fora. Havia um obstáculo, o mesmo que o ADR 0193 resolveu para o `sort`: a lista gerada lê `Query<ListParams>` com `deny_unknown_fields`. Por isso, um `?fields=` lido pelo extrator seria `400` na mesma requisição.

## Decisão

1. **`Fields` também é campo de uma struct de query,** como o `Sorting` (ADR 0193):
   - implementa `Deserialize`, com as mesmas regras do extrator (até 64 nomes, 4 níveis e 1 KiB, nomes com letras ASCII, dígitos e `_`);
   - implementa `TsType` (texto no contrato).

   `pub fields: Option<Fields>` numa struct com `deny_unknown_fields` aceita `?fields=` e continua recusando o resto. Dois `fields=` na query são `400` (campo duplicado). Sem o parâmetro, `unwrap_or_default()` devolve todos os campos.
2. **O `rors g api` gera:**
   - `fields: Option<Fields>` no `ListParams`;
   - na lista, `fields.select_items(..)`, que escolhe os campos de cada item e deixa o `next_cursor` como está;
   - no `show`, o extrator `Fields` (a action não tem query tipada) e `fields.select(..)`.

   Vale também para a versão com dono (`scaffold --owner`). As respostas passam a `Sparse<CursorPage<…Resource>>` e `Sparse<…Resource>`, e o OpenAPI continua com o esquema do recurso.
3. **O teste gerado confere** `?fields=id` no `show` e na lista. Na versão sem dono, confere também o `400` de um campo que o recurso não tem.
4. **Os campos aceitos são os do recurso serializado,** o `…Resource` separado do Record: um campo fora dele é `400`, e nada do Record vaza.
5. **Projetos existentes:** o gerador não reescreve arquivos. Uma API gerada antes continua sem `?fields=`, e um `?fields=` nela é `400`, como antes.
6. **Fora deste incremento:**
   - a projeção na consulta SQL (o `SELECT` continua trazendo todas as colunas);
   - o `?fields=` nas actions de escrita (`create`, `update`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O extrator `Fields` também na lista | O `ListParams` com `deny_unknown_fields` recusaria o `?fields=`; tirar o `deny_unknown_fields` deixaria passar parâmetros digitados errado |
| `fields` como `Option<String>` no `ListParams`, lido com `Fields::parse` | Duas conferências do mesmo formato, e o erro de formato chegaria depois da consulta |
| `?fields=` também nas escritas | A resposta de escrita confirma o que foi gravado; recortá-la esconderia o efeito, e o caso é raro |

## Consequências

- **Positivas:**
  - um cliente ou agente pede só os campos que usa, em toda API gerada;
  - o parâmetro entra no OpenAPI pela struct, como o `sort`.
- **Negativas:**
  - a resposta passa a ser serializada e recortada quando há `?fields=`; sem ele, sai direto.

## Verificação

- **Testes:**
  - `the_fields_are_a_field_of_a_query_struct_with_the_same_rules` (`rors-web/src/fields.rs`) confere a leitura, a ausência e sete valores recusados, também o campo duplicado e o desconhecido;
  - `api_wraps_an_existing_record_in_a_versioned_resource` (`rors-cli/src/data/tests.rs`) confere o código gerado da lista e do `show`.
- **Em projetos gerados:**
  - um `api` com `rors g model Product …` e `rors g api Product`, e com `Note` (referência a `user`);
  - um `fullstack` com `rors g auth`, `rors g scaffold Task title:string --owner` e `rors g api Task`.

  O `rors verify` passou nos dois, com os testes gerados. O OpenAPI do segundo lista `fields` em `GET /api/v1/tasks` (pelo `ListParams`) e em `GET /api/v1/tasks/{id}` (pelo extrator).
- **Provas de falha:**
  - o `Deserialize` sem a conferência quebra o teste do `rors-web`;
  - o `ListParams` sem o campo e o `show` sem o `select` quebram o teste do gerador;
  - no projeto `fullstack`, a lista que ignora o `?fields=` quebra o teste gerado: os itens voltaram com todos os campos, em vez de só `{"id": 1}`.
