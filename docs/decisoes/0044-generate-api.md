# 0044. `rors generate api`: API JSON versionada com Resource próprio (M5.7)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/07](../07-cli.md#rors-generate-api-product), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest), [ADR 0007](0007-geradores-de-dados.md), [ADR 0042](0042-generate-scaffold.md)

## Contexto

O MVP (docs/13) lista o `generate api` entre os comandos da CLI. O fluxo típico do docs/07 é `rors g scaffold Product …` seguido de `rors g api Product`.

O docs/08 §8.4 descreve a API completa:
- versão no caminho e `Resource<T>` separado do Record;
- paginação por cursor, filtros e ordenação com lista permitida;
- `ETag`, `Idempotency-Key`, OpenAPI 3.1, cliente TypeScript e token de API.

Cada um desses itens é um incremento próprio. O primeiro passo útil é a base sobre a qual eles entram:
- uma API versionada sobre um Record que já existe;
- uma representação que não muda quando o Record ganha colunas;
- a mesma autorização das páginas.

## Decisão

1. **`rors generate api <Record> [--version v1] [--dry-run] [--json]`.** O Record já precisa existir em `src/features/*/records.rs`, com o changeset `<Record>Form`. A API vai para a fatia do Record. A versão é `v` e um número de 1 a 999, sem zero à esquerda.
2. **O que gera:**
   - **`src/features/<fatia>/api/<versão>/<tabela>.rs`:**
     - `<Record>Resource` (`<Record>ResourceV2` a partir da `v2`), com `Serialize` e `Contract` e os campos do Record, mais `From<Record>`. Só o que está no Resource sai nas respostas: uma coluna nova no Record não aparece na API até alguém a pôr no Resource;
     - as cinco actions, com rotas `api.<versão>.<tabela>.*` e funções `list_<tabela>_<versão>`, `show_<record>_<versão>` e assim por diante:

       | Action | Rota | Resposta |
       |--------|------|----------|
       | `index` | `GET /api/<versão>/<tabela>` | `Paginated<Resource>` por `?page=` e `?per_page=` (por cursor desde o [ADR 0072](0072-paginacao-por-cursor.md)) |
       | `show` | `GET /api/<versão>/<tabela>/{id}` | Resource |
       | `create` | `POST /api/<versão>/<tabela>` | `201` com o Resource |
       | `update` | `PATCH /api/<versão>/<tabela>/{id}` | Resource |
       | `delete` | `DELETE /api/<versão>/<tabela>/{id}` | `204` |

       As escritas começam com `authorize!(manage_<record>(&ctx))?;`.
   - **`api/mod.rs`** e **`api/<versão>/mod.rs`**, criados ou acrescidos de `mod <versão>;` e `mod <tabela>;`, e `mod api;` na fatia. Versões diferentes convivem.
   - **Policy:**
     - se a fatia já tem `manage_<record>` (do `scaffold`), a API a reaproveita, e as páginas e a API seguem a mesma regra;
     - senão, cria a mesma policy do scaffold, que só libera escrita num build de depuração em `development` e `test` (ADR 0042).
   - **Teste** `tests/api_<versão>_<tabela>.rs`:
     - a lista vazia e o `404`;
     - o ciclo de criar, ler, alterar e apagar, em que a resposta de `show` e o item da lista são o próprio Resource criado;
     - o `422` do campo com `not_blank`.

     Com uma referência obrigatória, o teste confere a recusa.
3. **Campos lidos do código:**
   - o gerador lê os campos `pub nome: Tipo` do Record e do changeset em `records.rs`, sem pedir os campos de novo;
   - os tipos do Resource são copiados como estão. `Date` e os `<Outro>Id` de outras fatias ganham o `use`, pelo `pub use` da fatia dona;
   - para o corpo de exemplo do teste, os tipos do changeset voltam ao formato dos geradores (`String`, `i32`, `i64`, `f64`, `bool`, `Date`, `Timestamp`, `<Record>Id`). Outro tipo é recusado com a lista dos aceitos.
4. **Cliente tipado:** o `rors contracts` já grava o Resource em `contracts.ts` e as rotas em `routes.ts` (`routes.api.v1.products.show({ id })`), sem nada específico da API.
5. **Aviso:** a CLI e a ferramenta MCP (`kind: "api"`, com `version`) avisam que as leituras são públicas, que as escritas dependem da policy e que token, OpenAPI e cursor são planejados.
6. **Fora deste incremento** (o resto do docs/08 §8.4):
   - autenticação por token de API ou JWT;
   - OpenAPI 3.1 em `/api/openapi.json` e o snapshot como teste de contrato;
   - paginação por cursor com `Link`, filtros, ordenação e campos esparsos;
   - `ETag`/`If-Match`, `Idempotency-Key`, `Deprecation`/`Sunset` (o `ETag` com `If-None-Match` chegou depois, em toda resposta: [ADR 0163](0163-etag.md); e o `Deprecation` com o `Sunset`, por prefixo em `[[web.deprecations]]`: [ADR 0164](0164-deprecation-e-sunset.md));
   - rate limit por token;
   - a skill `rors-api`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Responder o próprio Record | É o que o `resource` faz. Uma coluna nova (ou interna) apareceria na API sem ninguém decidir, e a API não poderia mudar sem mudar o banco |
| Pedir os campos de novo (`rors g api Product name:string`) | Duas fontes para os mesmos campos, que divergem na primeira edição do Record |
| Uma policy própria da API | As páginas e a API alterariam os mesmos dados com regras diferentes. Reaproveitar a da fatia mantém uma regra só |
| Esperar o OpenAPI e o cursor para gerar a API | Adiaria a base que eles precisam: versão no caminho, Resource e a autorização das escritas |

## Consequências

- **Positivas:**
  - uma API versionada com representação própria a partir de um Record existente, com teste HTTP e cliente TypeScript pelos contratos;
  - o Resource é o ponto onde a API se separa do banco;
  - páginas e API compartilham a policy.
- **Negativas e riscos:**
  - as leituras são públicas, como no `resource` e no `scaffold`;
  - o Resource nasce com todos os campos do Record: quem gera precisa tirar os internos (o comentário no código pede isso);
  - a leitura de `records.rs` é linha a linha: um Record escrito à mão com campos em várias linhas pode ser recusado.
- **Migração e compatibilidade:**
  - comando novo;
  - a ferramenta MCP `generate` ganha `kind: "api"` e o argumento `version`;
  - nenhum código de erro e nenhuma chave de configuração nova.
