# 0075. Documento OpenAPI 3.1 das actions de API

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0044](0044-generate-api.md), [ADR 0073](0073-tokens-de-api.md), [ADR 0074](0074-json-schema-dos-contratos.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O ADR 0074 deu um JSON Schema a cada contrato. Faltava a outra metade do OpenAPI: as operações, isto é, para cada action de API, os parâmetros, o corpo, a resposta e a autenticação. O docs/08 §8.4 prevê o documento em `/api/openapi.json` e um snapshot dele como teste de contrato.

A action já declara tudo isso na assinatura: `Path<ProductId>`, `Query<ListParams>`, `Body<ProductForm>`, `Option<BearerToken>` e `Result<Json<ProductResource>>`. Pedir uma segunda declaração (atributos `#[openapi(..)]`) duplicaria a assinatura, e as duas poderiam divergir.

## Decisão

1. **O `#[action]` lê a assinatura** e grava uma `Shape` no `ActionDef` (campo `api`):
   - `Json<T>` ou `Body<T>` nos argumentos é o corpo; `Query<T>`, a query; `Path<T>`, o caminho; `BearerToken` ou `Option<BearerToken>` marca a operação com `bearerAuth`.
   - No retorno (dentro de `Result`): `Json<T>` é `200` com `T`; `(StatusCode, .., Json<T>)` é `2XX` com `T` (uma tupla com só partes da resposta antes do corpo tem o status do corpo, [ADR 0187](0187-link-e-status-das-tuplas-no-openapi.md)) e `StatusCode` é `2XX` sem corpo, porque o status é escolhido em tempo de execução; o resto é `200` sem corpo descrito.
   - A primeira linha do `///` da action vira o `summary`; o nome da rota vira o `operationId`.
   - A leitura é pelo nome do último segmento do tipo (`rors::Json`, `Json`). Um apelido (`type J<T> = Json<T>`) não é reconhecido.
2. **Um tipo sem `Contract` não quebra a compilação.** O macro chama o esquema por uma sonda (`Probe::<T>`) resolvida por auto-referência: com `T: TsType`, o esquema; sem, nada. O corpo vira `{}` e a query não gera parâmetros.
3. **O documento** (`rors_contract::openapi::openapi_json`) junta as actions cujo caminho é `/api` ou começa por `/api/`:
   - `paths` no formato do OpenAPI (`{*resto}` vira `{resto}`); os parâmetros do caminho vêm de `Path<T>` (o próprio tipo, a posição numa tupla ou o campo de um struct; texto sem `Path<T>`).
   - A query vira um parâmetro por campo do struct; é obrigatório o campo que está em `required` e não aceita `null`, porque o serde aceita a falta de um `Option` na entrada.
   - Toda operação tem a resposta `default` com o problem+json (`RorsProblem`, RFC 9457, com `code` e `errors`).
   - Com `bearerAuth`, `security` é `[{ "bearerAuth": [] }, {}]`: o token ou a sessão.
   - `components.schemas` traz só os contratos alcançados pelas operações, mais o `RorsProblem`. Um contrato com esse nome é `RORS-CONTRACT-001`.
   - `info.title` é `app.name`; `info.version` são as versões dos caminhos (`v1`, ou `v1, v2`), ou `1` sem versão no caminho.
4. **Onde o documento aparece:**
   - Servido em `GET web.openapi_path` (padrão `/api/openapi.json`; vazio desliga) quando há alguma action em `/api`, pela pilha padrão (cabeçalhos de segurança e rate limit). O caminho é reservado no boot: uma action nele é erro de boot; o `panel.path` não pode cobri-lo. O documento é montado uma vez no boot.
   - Só em `development` e `test` por padrão. Nos demais ambientes, só com `web.openapi_public = true`: o documento lista também as rotas que exigem login e publica o `///` das actions e dos contratos, que até então era só comentário de código.
   - Gravado como `openapi.json` em `frontend.generated_dir` pelo `rors contracts`, ao lado do `contracts.ts`; o `--check` (e a etapa `contracts` do `rors verify`) acusa o snapshot desatualizado.
5. **O `rors g api`** passa a gerar o `ListParams` com `Contract` (`#[contract(rename = "<Resource>ListParams")]`, nome único por recurso e versão), o `///` de cada action e o `///` do `<Record>Resource` sem as instruções ao desenvolvedor, que viraram `//`.

**Planejado:** a UI em `/api/docs` (desenvolvimento), o cliente `api-client.ts`, a comparação do snapshot que falha numa quebra de compatibilidade e `rors g sdk`.

## Alternativas consideradas

- **Atributos `#[openapi(request = .., response = ..)]` na action.** Repetem a assinatura e podem mentir; a assinatura é a fonte que o compilador confere.
- **Exigir `Contract` em todo tipo de entrada e saída.** Quebraria apps que já têm actions com `Json<serde_json::Value>` ou tipos sem `Contract`; o esquema vazio é honesto (aceita qualquer valor) e o tipo ganha esquema ao ganhar o derive.
- **Crates `utoipa` ou `aide`.** Pedem anotações próprias em cada handler e outro derive nos tipos; o `#[action]` e o `#[derive(Contract)]` já têm a informação.
- **Servir em todo ambiente por padrão.** Clientes de produção (SDKs, parceiros) usam o documento, mas ele torna público o texto livre dos `///` e lista rotas administrativas; uma nota interna num comentário viraria conteúdo público sem ninguém decidir. A publicação fora de `development` e `test` fica com quem liga `web.openapi_public` (padrão seguro, docs/17); o `openapi.json` do `rors contracts` continua disponível para gerar clientes.

## Consequências

- Mudança incompatível: `ActionDef` ganhou o campo `api` e `WebSection` os campos `openapi_path` e `openapi_public` (quem monta à mão acrescenta). Apps com actions em `/api` passam a ter `GET /api/openapi.json` em `development` e `test`; uma action própria nesse caminho conflita no boot (mude `web.openapi_path`).
- O `///` de uma action em `/api` e de um contrato que ela usa é documentação pública da API: nota interna vai em `//`. O `rors g api` já segue essa regra.
- O status `2XX` é menos preciso que `201`/`204`; o tipo não diz o status escolhido em tempo de execução.
- Um campo `Option` de um tipo usado como entrada aparece em `required` (com `null` aceito), como na saída; o serde aceita a falta dele.
