# 8. Sistema Web

O sistema web (`rors-web`) fica sobre **Hyper** (HTTP/1.1 e HTTP/2), **Axum** (roteamento e extractors) e **Tower** (middleware). O RoRs adiciona as convenções, a tipagem ponta a ponta e as integrações (Bridge, Cable, GraphQL, OpenAPI). HTTP/3 (QUIC via `quinn` + `h3`) está planejado como feature opcional (ver [Roadmap](13-roadmap.md)).

## 8.1 Rotas

### Onde as rotas moram

| Elemento | Local | Responsabilidade |
|----------|-------|------------------|
| Método + path + nome | `#[action(...)]` na própria action | A rota fica **junto do código que ela executa**, e quem lê a action sabe como chegar a ela |
| Prefixo, escopo, middleware, versão | `app/src/routes.rs` | Montagem das fatias e políticas transversais |
| Tabela consolidada | `rors routes` / painel `/_rors/routes` / MCP `rors.routes` | Visão global para humanos e agentes |

```rust
#[action(GET "/products/{id}", name = "products.show")]
pub async fn show_product(ctx: Ctx, Path(id): Path<ProductId>) -> Result<Page<ProductShow>> { … }
```

- **Parâmetros tipados:** `{id}` é desserializado como `ProductId` (UUID). Um valor inválido retorna 404, e não 500.
- **Restrições:** `{slug:[a-z0-9-]+}`, `{year:u16}` e o curinga `{*path}`.
- **Rotas nomeadas** geram helpers em Rust (`url_for!(products.show, id = p.id)`) e em TypeScript (`routes.products.show({ id })`). Uma rota inexistente não compila em nenhum dos dois lados.
- **Convenção REST:** `rors g scaffold` gera as 7 ações clássicas:

| Action | Método e path | Nome | Tipo |
|--------|---------------|------|------|
| `list_products` | `GET /products` | `products.index` | Query |
| `new_product` | `GET /products/new` | `products.new` | Query |
| `create_product` | `POST /products` | `products.create` | Command |
| `show_product` | `GET /products/{id}` | `products.show` | Query |
| `edit_product` | `GET /products/{id}/edit` | `products.edit` | Query |
| `update_product` | `PATCH /products/{id}` | `products.update` | Command |
| `delete_product` | `DELETE /products/{id}` | `products.delete` | Command |

### Montagem (`routes.rs`)

```rust
pub fn draw(r: &mut Routes) {
    r.mount::<Accounts>("/");
    r.mount::<Catalog>("/");

    r.scope("/orders", |r| {
        r.layer(require_login());
        r.mount::<Orders>("/");
    });

    r.scope("/admin", |r| {
        r.layer(require_role(Role::Admin)).layer(audit_trail());
        r.mount::<admin::Admin>("/");
    });

    r.host("{tenant}.ecommerce.com", |r| r.layer(resolve_tenant()));   // roteamento por subdomínio

    r.api("/api/v1", |r| {
        r.layer(api_auth(TokenKind::Bearer)).layer(rate_limit::per_token(1_000, Minute));
        r.mount::<catalog::api::CatalogApi>("/");
    });

    r.graphql("/graphql", schema::build());                    // §8.6
    r.cable("/cable");                                         // §8.7
    r.mcp("/mcp", ai::app_tools());                            // ver 14-ia-nativa.md
    r.health("/up", "/ready");
}
```

**Implementação:** as rotas são coletadas em tempo de link (`linkme`) e montadas uma vez no boot em uma radix tree (`matchit`, via Axum). O match é por segmentos e não depende da quantidade de rotas. Rotas conflitantes falham no `rors check routes` e no boot do `TestApp`.

## 8.2 Middleware

O middleware é composto por **camadas Tower**. Isso dá compatibilidade com todo o ecossistema `tower-http` e o mesmo modelo para HTTP, GraphQL e WebSocket.

### Pilha padrão (em ordem de execução)

| # | Camada | Função | Configurável em |
|---|--------|--------|-----------------|
| 1 | `RequestId` | Gera ou propaga `x-request-id` | — |
| 2 | `Trace` | Span OpenTelemetry da requisição, propaga `traceparent` (W3C) | `telemetry.toml` |
| 3 | `Panic` | Converte panic em 500 sem derrubar o processo e registra o erro | — |
| 4 | `Timeout` | Timeout global e por rota (`#[action(timeout = "2s")]`) | `web.toml` |
| 5 | `LoadShed` + `ConcurrencyLimit` | Rejeita com 503 sob sobrecarga em vez de degradar tudo | `web.toml` |
| 6 | `BodyLimit` | Limite de payload por rota | `#[action(body_limit = "10MB")]` |
| 7 | `Compression` | br / zstd / gzip por negociação (existe o gzip); gzip na entrada | `web.compression`; `#[action(compress = false)]`; `web.request_decompression`; `#[action(decompress = true)]` |
| 8 | `SecureHeaders` | CSP com nonce, HSTS, `X-Content-Type-Options`, `Referrer-Policy`, `Permissions-Policy`, COOP/COEP | `security.toml` |
| 9 | `Cors` | Políticas por escopo | `security.toml` |
| 10 | `Session` | Cookie criptografado (AEAD) ou store em DB/Redis | `security.toml` |
| 11 | `Csrf` | Token sincronizado para formulários e Bridge (ver [Segurança](09-seguranca.md)) | — |
| 12 | `Authenticate` | Resolve `Current<User>` (sessão, token, JWT, mTLS) | `auth.toml` |
| 13 | `Tenant` | Resolve o tenant por subdomínio, header ou usuário (existe: o `ResolveTenant` do app) | `.tenant::<T>()` |
| 14 | `RateLimit` | Token bucket por IP, usuário, token ou rota; a chave `user` é conferida na camada 10 ([ADR 0422](decisoes/0422-rate-limit-por-usuario.md)) e a `tenant`, na 13 ([ADR 0419](decisoes/0419-rate-limit-por-tenant.md)) | `security.toml` |
| 15 | `Locale` | Resolve o idioma (`?locale`, usuário, `Accept-Language`) | `i18n.toml` |

> **Estado (M4.2):** a pilha atual, de fora para dentro, é `RequestId`, `Trace`, `Security`, `RateLimit` ([ADR 0013](decisoes/0013-limite-de-requisicoes.md)), `Timeout` e `Panic`. A camada `Trace` lê o `traceparent` (W3C Trace Context, versão `00`): um cabeçalho válido põe o `trace_id` no span `request`, e o extrator `TraceContext` dá à action o `traceparent` de uma chamada de saída, filho do que chegou ou de um trace novo (`web.traceparent`, padrão `true`, [ADR 0183](decisoes/0183-traceparent.md)), e o `tracestate` recebido para repassar junto, com `trace.tracestate()` ([ADR 0203](decisoes/0203-tracestate.md)), e o `baggage` (W3C) recebido, com `trace.baggage()` ([ADR 0205](decisoes/0205-baggage.md)). O span OpenTelemetry é planejado. A camada `Timeout` também recusa a sobrecarga (linha 5, [ADR 0142](decisoes/0142-limite-de-requisicoes-simultaneas.md)): acima de `web.max_concurrent_requests` requisições em atendimento (padrão 1024, por processo; `0` desliga), a resposta é `503` com `Retry-After: 1` na hora, sem fila. O health check não conta. O CORS (linha 9) fica dentro da camada `Security`, em `[security.cors]` ([ADR 0143](decisoes/0143-cors.md)): desligado sem `origins`; com origens, responde o preflight e acrescenta `Access-Control-Allow-Origin` nos `paths` cobertos. A camada `Security` reúne a verificação de CSRF por origem (`Csrf` sem estado, ver [ADR 0012](decisoes/0012-protecoes-http-padrao.md)) e os `SecureHeaders`, configurados em `[security]`. O limite de corpo (linha 6) existe por action ([ADR 0139](decisoes/0139-body-limit-por-action.md)): `#[action(.., body_limit = "10MB")]` (`KB`, `MB`, `GB` ou `KiB`, `MiB`, `GiB`, até 1 GiB, conferido na compilação) troca o padrão de 2 MiB dos extratores só naquela action; acima do limite, `413` com `RORS-WEB-413`. O prazo (linha 4) também existe por action ([ADR 0140](decisoes/0140-timeout-por-action.md)): `#[action(.., timeout = "60s")]` (`ms`, `s` ou `m`, de 1 ms a 10 min) troca o `web.timeout` só na rota da action, para mais ou para menos, e o `rors explain action` mostra o prazo efetivo. A camada `Timeout` também põe o `ETag` e responde `304` com `If-None-Match` (`web.etag`, [ADR 0163](decisoes/0163-etag.md), §8.4) ou com `If-Modified-Since` diante do `Last-Modified` da action ([ADR 0330](decisoes/0330-last-modified.md)), e guarda e repete as respostas com `Idempotency-Key` (`web.idempotency`, [ADR 0167](decisoes/0167-idempotency-key.md), §8.4). O limite de requisições (linha 14) também aceita `#[action(.., rate_limit = "5/min")]`, por IP e só na rota da action ([ADR 0141](decisoes/0141-rate-limit-por-action.md)). A compressão (linha 7) também vive na camada `Timeout`, logo depois do `ETag` ([ADR 0388](decisoes/0388-compressao-gzip-das-respostas.md)): com `web.compression` (padrão `true`), as respostas `200` de texto de 1 KiB a 8 MiB saem em gzip quando o `Accept-Encoding` aceita, com `Vary: Accept-Encoding`. O `ETag` continua o do corpo sem compressão. Uma action com `#[action(.., compress = false)]` nunca é comprimida, nem nas respostas de erro, e aparece com `"compress": false` no `rors routes --json` ([ADR 0406](decisoes/0406-compressao-por-action.md)). Stream, SSE, `HEAD` e respostas com `Cache-Control: no-transform` passam intactas. Brotli e zstd são planejados. Na entrada, `web.request_decompression` (padrão `false`) descomprime o corpo com `Content-Encoding: gzip` na mesma camada, antes da idempotência e da sessão ([ADR 0408](decisoes/0408-descompressao-do-corpo-da-requisicao.md)). O limite de corpo da action (ou os 2 MiB) vale também para o tamanho descomprimido: acima dele, `413` (`RORS-WEB-413`), sem descomprimir o resto. Outra codificação é `415` (`RORS-WEB-415`) e um gzip corrompido é `400` (`RORS-WEB-400`). Uma action troca a chave só para si com `#[action(.., decompress = true)]` (por exemplo, só a importação em lote) ou `decompress = false` (por exemplo, um webhook que assina o corpo comprimido), e aparece com `"decompress"` no `rors routes --json` ([ADR 0409](decisoes/0409-descompressao-por-action.md)). O tenant (linha 13) é resolvido dentro da camada de sessão, sem camada própria, pelo `ResolveTenant` que o app liga com `.tenant::<T>()`: a action roda em `rors::record::tenant::with_tenant` com o id devolvido ([ADR 0389](decisoes/0389-tenant-da-requisicao.md)). As demais camadas da tabela são planejadas. O idioma (linha 15) já existe como o extrator `Locale`, por action e não como middleware: `?locale=` (`i18n.query_param`), depois a preferência gravada na sessão com `locale.remember(&session)` (`i18n.session_key`), depois o `Accept-Language` ([ADR 0026](decisoes/0026-i18n-fluent.md), [ADR 0077](decisoes/0077-idioma-por-query-e-sessao.md)).

### Middleware personalizado

Para 90% dos casos, uma função assíncrona basta, sem implementar `tower::Service` manualmente:

```rust
#[middleware]
pub async fn require_verified_email(user: Current<User>, req: Request, next: Next) -> Result<Response> {
    if !user.email_verified() {
        return Ok(redirect_to!(accounts.verify_email).into_response());
    }
    next.run(req).await
}
```

- **Aplicação:** global (`app.layer(...)`), por escopo (`r.layer(...)`), por fatia (`SliceBuilder::layer`) ou por action (`#[action(..., layer = require_verified_email)]`).
- **Ordem explícita:** a ordem é exatamente a da declaração, e `rors explain action products.create` mostra a pilha efetiva (M3.4). Não há `before_action` herdado de forma invisível.
- **Dados entre camadas:** são passados por *extensions* tipadas (`req.extensions().get::<Tenant>()`) e expostos às actions como extractors (`Current<Tenant>`).

## 8.3 Controllers → Actions

O RoRs **não tem controllers**. A justificativa está em [Análise Arquitetural](02-analise-arquitetural.md#23-decisão-progressive-slices-architecture-psa). Na prática:

| Conceito do Rails | Equivalente no RoRs |
|-------------------|---------------------|
| `ProductsController#create` | `actions/create_product.rs` → `async fn create_product` |
| `before_action :authenticate_user!` | Extractor `Current<User>` (a action não compila sem ele no tipo) ou middleware de escopo |
| `before_action :set_product` | Extractor `Load<Product, ProductPolicy>` (busca pelo `{id}` pelo escopo da policy e responde 404 ao que não existe e ao que está fora do escopo; [ADR 0374](decisoes/0374-extrator-load.md)) |
| `params.require(:product).permit(...)` | `Form<ProductForm>`: o struct é a lista de campos permitidos |
| `respond_to { html; json }` | Tipo de retorno `Negotiate<Page<T>, Json<T>>` |
| `rescue_from` | Erro de domínio com um `rors::ErrorClass` como `source()`: `?` responde `404`, `422` ou `409` com o código dele ([ADR 0004](decisoes/0004-records-e-changesets.md)). Os erros de Record já vêm classificados |
| `flash[:notice]` | `flash.notice(t!(…))?` pelo extrator `Flash`, lido na página seguinte por `FlashMessages` ([ADR 0261](decisoes/0261-flash.md)) |

### Extractors disponíveis

| Extractor | Função |
|-----------|--------|
| `Ctx` | Acesso a db, cache, config, serviços (ports) |
| `Path<T>`, `Query<T>`, `Form<T>`, `Json<T>`, `Multipart<T>` | Entrada desserializada **e validada** |
| `Body<T>` | Corpo JSON lido, mas só interpretado em `body.parse()?`, depois do `authorize!`: quem não tem permissão recebe `403`, e não `422` com os campos ([ADR 0070](decisoes/0070-body-depois-da-autorizacao.md)) |
| `Current<User>`, `Current<Tenant>`, `MaybeCurrent<User>` | Identidade resolvida pelo `Authenticated` do tipo, uma vez por requisição ([ADR 0201](decisoes/0201-current-user.md)); sem login, `Current<T>` responde o `sign_in_required` do tipo, por padrão `401` com "Faça login para continuar." ([ADR 0340](decisoes/0340-login-obrigatorio-no-idioma-da-requisicao.md)) |
| `Load<Product, ProductPolicy>` | Record do `{id}` da rota, lido pelo escopo da `Policy<Product>` para o `Current` do `Subject` da policy (`401` sem login, `404` fora do escopo; [ADR 0374](decisoes/0374-extrator-load.md)) |
| `Locale`, `Headers`, `Cookies`, `ClientIp`, `IdempotencyKey` | Contexto da requisição |

> **Upload ([ADR 0438](decisoes/0438-upload-multipart.md)):** o `Multipart<T>` validado da tabela é planejado. Hoje existe o `Multipart` sem tipo, que lê as partes de um `multipart/form-data` em ordem com `form.next_part().await?`, sem juntar o corpo na memória. Cada `Part` tem:
> - `name()`;
> - `file_name()`, já limpo como o do `Download`;
> - `content_type()`, o declarado pelo cliente, não conferido;
> - `text()`, com até 64 KiB e só UTF-8;
> - o conteúdo como `Stream`, para `ctx.storage().put_upload("prefixo", part).await?`. Ele guarda o arquivo numa chave nova e devolve um `Upload` com `key`, `size`, `file_name`, `content_type` e `kind`, o tipo reconhecido pelos primeiros bytes. Para aceitar só alguns tipos, use `put_upload_as("prefixo", part, &[FileKind::Pdf])`, que recusa o resto com `415` antes de gravar ([ADR 0456](decisoes/0456-tipo-do-arquivo-pelo-conteudo.md)); no envio direto ao bucket, `start_direct_upload_as` e `finish_direct_upload_as` fazem o mesmo ([ADR 0457](decisoes/0457-tipo-do-arquivo-no-envio-direto.md)).
>
> Os limites:
> - o corpo inteiro segue o `body_limit` da action, que é de 2 MiB sem ele;
> - o arquivo segue `storage.max_object_bytes`;
> - o formulário tem até 64 partes.
>
> Acima de um limite, a resposta é `413` (`RORS-WEB-413`). Um corpo malformado ou interrompido dá `400` (`RORS-WEB-400`), e um corpo que não é multipart dá `415` (`RORS-WEB-415`).

> **Estado:** dos extratores de contexto, existem o `Locale` ([ADR 0026](decisoes/0026-i18n-fluent.md)) e o `ClientIp` ([ADR 0169](decisoes/0169-client-ip.md)): o IP da conexão ou, só quando ela vem de um proxy de `security.rate_limit.trusted_proxies`, o primeiro endereço não confiável do `X-Forwarded-For` (ou do `Forwarded`, com `security.rate_limit.forwarded_header = "forwarded"`, [ADR 0176](decisoes/0176-cabecalho-forwarded.md)), lido da direita para a esquerda (a mesma regra do limite de requisições); sem o IP da conexão, `500`, e `Option<ClientIp>` dá `None`. Também existe o `Cookies` ([ADR 0173](decisoes/0173-cookies.md)): `get(nome)` lê só o cookie da aplicação `__Host-<nome>`, já decodificado, e `get_unprefixed` lê um cookie de terceiros; para gravar, `Cookie::new(nome, valor)?` sai com `__Host-`, `Path=/`, `Secure`, `HttpOnly` e `SameSite=Lax`, entra na resposta como parte (`(Cookie, NoContent)`) e tem `.max_age`, `.same_site_strict`, `.readable_by_scripts` e `Cookie::removal`. E o `IdempotencyKey` ([ADR 0174](decisoes/0174-extrator-idempotency-key.md)): a chave do cabeçalho `Idempotency-Key`, com `as_str()`; obrigatório, responde `428` (`RORS-WEB-008`) sem o cabeçalho, e `Option<IdempotencyKey>` dá `None`; fora do formato, `400`. E o flash ([ADR 0261](decisoes/0261-flash.md)): o extrator `Flash` grava `flash.notice(..)?` e `flash.alert(..)?` na sessão (cada um troca a mensagem anterior do mesmo tipo ainda não lida; com os outros valores da sessão, até 4 KiB, senão `RORS-AUTH-007`), e o extrator `FlashMessages` tira as mensagens da sessão ao ser extraído: cada uma aparece uma vez só. Ele serializa como `{ "notice": "…", "alert": "…" }`, sem as ausentes (`{ notice?: string; alert?: string }` no `contracts.ts`), e ler um flash vazio não cria sessão. O lugar natural do `FlashMessages` são as props compartilhadas do Bridge ([ADR 0260](decisoes/0260-props-compartilhadas.md)). E o `Headers` ([ADR 0184](decisoes/0184-extrator-headers.md)): `get(nome)` dá o primeiro valor como texto, `get_all(nome)` dá todos na ordem de chegada e `contains(nome)` diz se o cabeçalho veio; um valor fora do ASCII visível conta como ausente, e o `Debug` mostra `[oculto]` no lugar do valor de `Authorization`, `Proxy-Authorization`, `Cookie` e `X-Api-Key`.

### Respostas disponíveis

| Tipo | Uso |
|------|-----|
| `Page<T>` | Página React (Bridge). Hoje é `Page`, sem o parâmetro de tipo ([ADR 0015](decisoes/0015-bridge-servidor.md)) |
| `Html<Template>` | Template Askama (+ islands) |
| `Json<T>` / `Resource<T>` | API |
| `Redirect` | 303 após comando, com flash |
| `Sse<S>` | Server-Sent Events (§8.8) |
| `StreamBody<S>` / `Download` | Arquivos e respostas grandes sem carregar tudo em memória |
| `NoContent`, `Created<T>`, `Accepted<T>` | Semântica REST |
| `Negotiate<A, B>` | Negociação de conteúdo |

> **Estado:** existem `Page` ([ADR 0015](decisoes/0015-bridge-servidor.md)), `Json<T>`, `Sparse<T>` (§8.4, [ADR 0168](decisoes/0168-campos-esparsos.md)) e as respostas REST ([ADR 0170](decisoes/0170-respostas-rest.md)): `NoContent` (`204`), `Created<T>` (`201`, com `Created::new(valor).at("/categories/7")` para o `Location`; um endereço que não cabe num cabeçalho vira `500`) e `Accepted<T>` (`202`). O `#[action]` documenta no OpenAPI o status de cada uma, em vez do `2XX` de `(StatusCode, Json<T>)` (uma tupla com só `PageLinks`, `ETag` ou `Cookie` antes do corpo tem o status do corpo, [ADR 0187](decisoes/0187-link-e-status-das-tuplas-no-openapi.md)), e o código gerado pelo `rors g resource`, pelo `rors g scaffold` e pelo `rors g api` já usa `Created` (com o `Location`) e `NoContent`. Também existe o `Download` ([ADR 0177](decisoes/0177-resposta-download.md)): `Download::new(nome, conteúdo)` responde `200` com `Content-Disposition: attachment`, o nome limpo (sem diretórios nem controles; ASCII em `filename` e, com acentos, também `filename*=UTF-8''…`), `application/octet-stream` (`.content_type(..)` troca) e `Cache-Control: no-store`; o conteúdo vai inteiro na memória. O download em streaming também existe ([ADR 0206](decisoes/0206-download-de-arquivo.md)): `Download::stream(nome, tamanho, stream)` envia em blocos um conteúdo que não está num caminho, com `Content-Length` ([ADR 0434](decisoes/0434-leitura-em-streaming-e-download-do-storage.md)); `.last_modified(LastModified)` põe a data em qualquer `Download` ([ADR 0435](decisoes/0435-last-modified-no-download-do-storage.md)); o extrator `Option<ByteRange>` lê o `Range` e o `If-Range`, `ByteRange::resolve(tamanho, data)` diz se a resposta é inteira, `206` ou `416`, e `Download::partial` e `Download::range_not_satisfiable` montam essas respostas com `Content-Range` e `Accept-Ranges: bytes` ([ADR 0436](decisoes/0436-pedidos-parciais-no-download-do-storage.md)); `Download::file(nome, caminho).await?` lê o arquivo do disco em blocos enquanto a resposta é enviada, com `Content-Length`, o `Last-Modified` da data do arquivo ([ADR 0342](decisoes/0342-last-modified-no-download.md)) e os mesmos cabeçalhos; `.revalidate()` troca o `no-store` por `private, no-cache`, e o navegador recebe `304` sem corpo enquanto o arquivo não muda; um arquivo que não existe, ou um diretório, é `404`, e um caminho com `..` é `500`. O caminho é da aplicação: um nome vindo do cliente é conferido contra um registro antes de virar caminho. A negociação de conteúdo também existe ([ADR 0182](decisoes/0182-negociacao-de-conteudo.md)): o extrator `Accept` lê o `Accept` (a faixa mais específica com o seu `q`; no empate e sem o cabeçalho, HTML), e `accept.negotiate(|| html, || json)` devolve `Negotiate<A, B>`, chamando só a função escolhida, com `Vary: Accept` e `406` (`RORS-WEB-406`) quando o cliente não aceita nenhum dos dois. O prelude reexporta `Html` e `Redirect` do Axum (`Html<String>`, sem template Askama). O corpo gerado aos poucos, que não é um arquivo, também existe ([ADR 0363](decisoes/0363-corpo-em-fluxo.md)). `StreamBody::new(stream)` envia cada `Ok(pedaço)` de um `rors::sse::Stream`, e um `Err(StreamAborted)` corta a conexão sem o fim do corpo, para o cliente perceber a resposta incompleta. `StreamBody::channel(capacidade)` devolve um `ChunkSender` e a resposta, e o corpo só termina bem com `sender.finish()`; o emissor descartado sem ele, ou `abort(motivo)`, corta a resposta. `StreamBody::ndjson(stream)` grava um valor JSON por linha (`application/x-ndjson`). A resposta sai com `application/octet-stream` (`.content_type(..)` troca) e `Cache-Control: no-store`, sem `Content-Length` nem `ETag`. `.attachment(nome)` faz o navegador baixar o corpo como arquivo, com o `Content-Disposition` e a limpeza do nome do `Download` ([ADR 0364](decisoes/0364-anexo-no-corpo-em-fluxo.md)). O `web.timeout` vale até a resposta começar. As demais linhas da tabela são planejadas.

## 8.4 APIs REST

> **Estado (M5.7, [ADR 0044](decisoes/0044-generate-api.md)):** o `rors g api Product` já gera o prefixo `/api/v1`, o `ProductResource` separado do Record, os erros em problem+json, a paginação por cursor (`?cursor=`/`?limit=`, com `next_cursor` no corpo, [ADR 0072](decisoes/0072-paginacao-por-cursor.md), e o endereço da página seguinte em `Link: <…&cursor=…>; rel="next"` pelo extrator `PageLinks`, relativo e com a query preservada, [ADR 0178](decisoes/0178-link-da-paginacao.md), e, fora da primeira página, `rel="first"` com a mesma query sem o `cursor`, [ADR 0305](decisoes/0305-link-first-na-paginacao-por-cursor.md); na paginação por número, `links.pages(page.page, page.total_pages)` põe `rel="first"`, `"prev"`, `"next"` e `"last"`, cada um só quando existe, [ADR 0185](decisoes/0185-link-da-paginacao-por-pagina.md); o OpenAPI documenta o `Link` na resposta `200`, [ADR 0187](decisoes/0187-link-e-status-das-tuplas-no-openapi.md)) e o cliente tipado pelo `rors contracts`. Com `rors g api-tokens`, as actions com login aceitam `Authorization: Bearer` ([ADR 0073](decisoes/0073-tokens-de-api.md)). O documento OpenAPI 3.1 sai da assinatura das actions em `/api` e dos tipos com `Contract` ([ADR 0074](decisoes/0074-json-schema-dos-contratos.md), [ADR 0075](decisoes/0075-documento-openapi.md)): servido em `GET /api/openapi.json` (`web.openapi_path`; vazio desliga) em `development` e `test`, e nos demais ambientes só com `web.openapi_public = true`, e gravado como `openapi.json` pelo `rors contracts`, cujo `--check` acusa o snapshot desatualizado. O `ETag` com `If-None-Match` também existe, em toda resposta e não só na API ([ADR 0163](decisoes/0163-etag.md)): `web.etag` (padrão `true`) põe um `ETag` forte (SHA-256 do corpo) nas respostas `200` de `GET` com corpo de até 1 MiB e responde `304` sem corpo quando o `If-None-Match` traz a mesma etiqueta; respostas com `Cache-Control: no-store` (as páginas do Bridge), com `ETag` próprio ou em stream passam sem ele. A data também ([ADR 0330](decisoes/0330-last-modified.md)): a action devolve `(LastModified::from_unix_micros(r.updated_at.unix_micros()).ok_or_else(..)?, Json(r))`, e o `GET` com `If-Modified-Since` igual ou mais novo recebe `304` sem corpo, mesmo com `web.etag = false`; resposta com `no-store` segue inteira. Com `If-None-Match` na requisição, vale só a etiqueta (RFC 9110 §13.1.3). Versões depreciadas também já emitem os cabeçalhos ([ADR 0164](decisoes/0164-deprecation-e-sunset.md)): cada regra `[[web.deprecations]]` (`path`, `since`, `sunset` e `link`) põe `Deprecation: @<segundos>` (RFC 9745), `Sunset` (RFC 8594) e `Link: <url>; rel="deprecation"` em toda resposta do prefixo, inclusive as de erro, marca as operações do prefixo com `deprecated: true` no OpenAPI, e a rota continua respondendo. O `rors routes` avisa cada rota coberta com as datas da regra (`⚠ depreciada desde …, sai em …`, e `deprecated` no `--json`, [ADR 0328](decisoes/0328-depreciacao-no-rors-routes.md)), e o painel `/_rors` também ([ADR 0329](decisoes/0329-depreciacao-no-painel.md)). Uma action isolada se deprecia no próprio atributo ([ADR 0334](decisoes/0334-depreciacao-por-action.md)): `#[action(GET "/oi/{name}", deprecated = "2026-11-01", sunset = "2027-03-31", deprecation_link = "https://…")]` põe os mesmos cabeçalhos em toda resposta da rota, inclusive as de erro, com as datas e o link conferidos na compilação; a action vence a regra de prefixo, e o `home.greeting_legacy` do `hello` é o exemplo. No `api-client.ts`, a função de uma rota depreciada leva `@deprecated` no JSDoc, com as mesmas datas e o link ([ADR 0335](decisoes/0335-deprecated-no-api-client.md)). A concorrência otimista também ([ADR 0166](decisoes/0166-if-match.md)): o extrator `IfMatch` e o tipo `ETag` (`ETag::of_json(&valor)`, o mesmo hash do `ETag` automático) deixam a action conferir a versão antes de alterar, com `if_match.check(&atual)?` (`412` com `RORS-WEB-412` se o cliente editou outra versão; sem o cabeçalho, passa) ou `if_match.require(&atual)?` (sem o cabeçalho, `428` com `RORS-WEB-428`); a comparação é a forte, e `W/` nunca casa. A resposta `(ETag::of_json(&valor)?, Json(valor))` leva o `ETag` da nova versão; o `categories.update` do `hello` é o exemplo. Quem guarda a data em vez da etiqueta manda `If-Unmodified-Since`: o extrator `IfUnmodifiedSince` e `if_unmodified_since.check(&last_modified)?` dão `412` com `RORS-WEB-412` se o recurso mudou depois; com `If-Match` na requisição, ou com uma data inválida, o cabeçalho é ignorado ([ADR 0331](decisoes/0331-if-unmodified-since.md)). A idempotência também ([ADR 0167](decisoes/0167-idempotency-key.md)): com `web.idempotency` (padrão ligado), um `POST` ou `PATCH` com `Idempotency-Key` (de 16 a 255 caracteres ASCII visíveis) guarda a resposta por `ttl` (padrão 24 h), em memória e por processo, e a repetição do mesmo cliente (o mesmo `Authorization` e o mesmo cookie de sessão) com o mesmo corpo recebe a resposta guardada com `Idempotent-Replayed: true`, sem executar a action; outro corpo é `422` (`RORS-WEB-007`), e a repetição enquanto a primeira roda é `409` (`RORS-WEB-006`). Respostas `5xx` não são guardadas. A action que exige a chave a declara com o extrator `IdempotencyKey` (`428` com `RORS-WEB-008` sem ela, [ADR 0174](decisoes/0174-extrator-idempotency-key.md)), e o OpenAPI documenta o cabeçalho na operação, obrigatório ou não conforme o extrator ([ADR 0175](decisoes/0175-idempotency-key-no-openapi.md)). O armazenamento compartilhado entre instâncias também existe ([ADR 0202](decisoes/0202-idempotencia-compartilhada.md)): com `.database()` e `web.idempotency.store = "database"` (o padrão é `memory`), as chaves ficam na tabela `rors_idempotency`, criada por uma migration da aplicação com `rors::idempotency::create_idempotency_table(m)`, e a repetição que cai em outra instância recebe a resposta guardada pela primeira. A tabela guarda só o SHA-256 do escopo (método, caminho, chave e credenciais) e do corpo; a reserva é um `INSERT … ON CONFLICT DO NOTHING`, e só uma instância executa a mesma chave. Uma execução reserva a chave pelo maior prazo das rotas (`web.timeout` ou o `timeout` de uma action) mais 30 s: uma instância que caiu no meio não trava a chave para sempre. Se o banco não responde, a resposta é `503` com `RORS-WEB-009` e a action não executa (falha fechada); sem `.database()`, o boot recusa a configuração. Outro armazenamento (Redis, por exemplo) entra com `.provide::<dyn rors::idempotency::IdempotencyStore>(..)`. Os campos esparsos também existem ([ADR 0168](decisoes/0168-campos-esparsos.md)): o extrator `Fields` lê `?fields=id,name` (até 64 nomes com letras ASCII, dígitos e `_`; `400` fora disso), e a action responde `Sparse<T>` com `fields.select(valor)` (um objeto ou uma lista) ou `fields.select_items(pagina)` (os `items` de uma página, sem tocar no resto); um nome que a resposta não tem é `400` com os campos disponíveis, e sem o parâmetro a resposta vai inteira. `Fields` também é campo de uma struct de query com `deny_unknown_fields` (`pub fields: Option<Fields>`), e o `rors g api` o gera na lista e no `show` ([ADR 0309](decisoes/0309-campos-esparsos-no-generate-api.md)). No OpenAPI, `Sparse<T>` documenta o esquema de `T`, e a operação ganha o parâmetro `fields`. O `categories.index` do `hello` é o exemplo. Os campos aninhados também existem ([ADR 0199](decisoes/0199-campos-esparsos-aninhados.md)): `?fields=id,author.name,tags.slug` escolhe os campos de um objeto aninhado e de cada objeto de uma lista aninhada (até 4 níveis), `author` sozinho mantém o objeto inteiro, um aninhado `null` fica `null`, e um nome que o aninhado não tem é `400` com o caminho e os nomes daquele nível; `fields.includes("author")` vale também para `author.name`. A projeção no SQL é planejada. A ordenação pedida pelo cliente também existe ([ADR 0179](decisoes/0179-ordenacao-pedida-pelo-cliente.md)): o extrator `Sorting` lê `?sort=-created_at,name` (`-` é decrescente; até 8 campos; `400` fora do formato), e `sorting.check(&["name", "created_at"])?` devolve os pares `(campo, Sort)` só se todos estiverem na lista da action (`400` com a lista, se não); a action liga cada nome à coluna com `coluna.by(sort)`, e sem o parâmetro aplica a própria ordem. O OpenAPI ganha o parâmetro `sort`. O `Sorting` também é campo de uma struct de query com `deny_unknown_fields` (`pub sort: Option<Sorting>`, [ADR 0193](decisoes/0193-ordenacao-e-paginacao-na-query-tipada.md)), e `sorting.single(&campos)?` devolve o único critério para o `cursor_page_by`, cujo cursor só vale na mesma coluna e direção (`422` em outra). O `rors g api` gera assim a lista, e o `categories.feed` do `hello` é o exemplo. Os filtros também existem ([ADR 0180](decisoes/0180-filtros-pedidos-pelo-cliente.md)): o extrator `Filter<T>` lê `?filter[price][gte]=10&filter[category]=shoes` para o tipo `T` (`Deserialize` com `deny_unknown_fields` e campos `Option`), em que `filter[campo][op]` é o campo `campo_op` e `filter[campo]` é a igualdade (operadores `eq`, `ne`, `gt`, `gte`, `lt`, `lte`, `contains` e `in`; até 32 filtros; `filter[campo][in]=a,b` é o campo `campo_in` do tipo `FilterList<T>`, com até 100 valores, aplicado com `coluna.eq_any(lista)`, [ADR 0186](decisoes/0186-listas-nos-filtros.md)); um campo fora do tipo ou um valor que não converte é `400`, e a action aplica cada campo com os comparadores do query builder. Com `T: Contract`, o OpenAPI lista cada `filter[..]` como parâmetro. Numa action com `Query<T>` e `deny_unknown_fields`, que recusaria os `filter[..]`, cada filtro é um campo da struct com o nome da query (`#[serde(rename = "filter[price][gte]")] pub filter_price_gte: Option<i32>`), que o OpenAPI lista com esse nome ([ADR 0194](decisoes/0194-filtros-na-query-tipada.md)); o `rors g api` gera assim, e o `categories.feed` do `hello` é o exemplo. A falha por quebra de compatibilidade também existe ([ADR 0181](decisoes/0181-quebra-de-compatibilidade-do-openapi.md)): o `rors contracts` compara o `openapi.json` novo com o versionado e recusa com `RORS-CONTRACT-006` (listando cada quebra) uma operação, parâmetro ou campo removido, um campo que mudou de tipo, um parâmetro, corpo ou campo de requisição que passou a ser exigido e um status de sucesso que mudou (trocar `2XX` por um status dele não é quebra, [ADR 0187](decisoes/0187-link-e-status-das-tuplas-no-openapi.md)); num enum com dados, uma variante removida, uma variante nova num esquema de resposta e as mesmas quebras dentro de cada variante ([ADR 0295](decisoes/0295-quebras-nas-variantes-dos-enums.md)); operações, parâmetros opcionais e campos de resposta novos passam. A saída é uma versão nova da API ou `rors contracts --allow-breaking`, e o `--check` lista as quebras junto do `RORS-CONTRACT-003`. A página do documento também existe ([ADR 0195](decisoes/0195-pagina-do-openapi.md)): `web.openapi_docs_path` (padrão `/api/docs`; vazio desliga) mostra as operações, os parâmetros, as respostas e os esquemas em HTML montado no servidor, sem JavaScript e com o `<style>` no nonce da CSP, nas mesmas condições do `openapi.json`; um parâmetro ou campo depreciado leva a marca "depreciado", e um campo da query ou do filtro com `#[contract(deprecated)]` sai como parâmetro com `deprecated: true` ([ADR 0337](decisoes/0337-parametros-depreciados-no-openapi.md)). O cliente tipado também existe ([ADR 0196](decisoes/0196-api-client-ts.md)): o `rors contracts` grava o `api-client.ts`, com uma função por action em `/api` (`api.v1.products.show({ id })`), os tipos do `contracts.ts`, o token de API, o `Idempotency-Key`, o token contra CSRF e o `ApiError` com o `code` do problem+json. O `rors g sdk` é planejado.

`rors g api Product` gera uma API com as seguintes convenções, todas configuráveis:

| Aspecto | Convenção RoRs |
|---------|----------------|
| Versionamento | Prefixo `/api/v1`. Versões depreciadas emitem os headers `Deprecation` e `Sunset` |
| Representação | `Resource<T>` separado do Record (o modelo de persistência nunca vaza) |
| Erros | `application/problem+json` (RFC 9457) com `code` estável (`RORS-VAL-001`) e erros por campo |
| Paginação | Por cursor (`?cursor=…&limit=…`) com `Link` header. Offset opcional |
| Filtros | `?filter[price][gte]=10&filter[category]=shoes`, com whitelist declarada no tipo `ProductFilter` |
| Ordenação | `?sort=-created_at,name` com whitelist |
| Campos esparsos | `?fields=id,name,price` |
| Concorrência otimista | `ETag` + `If-Match` (412 em conflito), `Last-Modified` + `If-Unmodified-Since` (412), `If-None-Match` e `If-Modified-Since` (304) |
| Idempotência | `Idempotency-Key` em `POST` e `PATCH`: a resposta fica armazenada por 24 h e a repetição devolve o mesmo resultado |
| Rate limit | Headers `RateLimit-Policy` / `RateLimit` (draft IETF) e 429 com `Retry-After` |
| Documentação | **OpenAPI 3.1** gerado dos tipos (`/api/openapi.json`) + UI em `/api/docs` (dev) |
| Clientes | `web/src/generated/api-client.ts`. Outros SDKs via `rors g sdk --lang python|kotlin|swift` (geradores OpenAPI) |
| Testes de contrato | Snapshot do OpenAPI. Uma quebra de compatibilidade falha o CI e exige uma nova versão |

```rust
#[action(GET "/products", name = "api.v1.products.index", api)]
pub async fn index(ctx: Ctx, Query(q): Query<ApiQuery<ProductFilter>>) -> Result<Json<Paginated<ProductResource>>> {
    let page = Product::query().api_filter(&q).cursor_page(&q, &ctx.db()).await?;
    Ok(Json(page.map(ProductResource::from)))
}
```

## 8.5 Webhooks (entrada e saída)

- **Entrada:** `#[webhook(provider = "stripe")]` verifica assinatura, timestamp (proteção contra replay) e idempotência pelo ID do evento, e enfileira o processamento como job. A resposta 200 é imediata.
- **Saída:** `rors-webhooks` com endpoints registrados por cliente, assinatura HMAC-SHA256 (com opção pós-quântica, ver [Segurança](09-seguranca.md#99-criptografia-pós-quântica-nist)), retries exponenciais pelo outbox e painel de entregas.

> **Estado ([ADR 0361](decisoes/0361-webhooks-recebidos-assinados.md)):** a entrada existe com o extrator `rors::Webhook<S>`, em que `S` implementa `WebhookSource` (`const NAME: &str = "payments"`). Cada fonte é uma seção `[webhooks.<nome>]`:
> - `secret`, obrigatório, com pelo menos 32 bytes e definido por `RORS__WEBHOOKS__<NOME>__SECRET`;
> - `header`, com padrão `webhook-signature`;
> - `tolerance`, com padrão `5m` e faixa de `1s` a `1h`.
>
> Quem envia manda `t=<segundos unix>,v1=<hex>`, o HMAC-SHA256 de `<t>.<corpo>`; vários `v1=` valem durante a troca do segredo. Antes da action, a entrega sem assinatura, malformada, com o `t` fora da tolerância ou com o MAC errado é `401` (`RORS-WEB-010`). A comparação é em tempo constante. A action lê `hook.json::<T>()?`, `hook.body()` e `hook.signed_at()`. O boot recusa a action de uma fonte sem a seção (`RORS-WEB-011`). `rors::webhook::sign(segredo, t, corpo)` monta o cabeçalho para os testes. O CSRF não pede isenção, porque quem envia não manda `Origin` nem cookie. A nova tentativa de quem envia é reconhecida pelo id do evento ([ADR 0362](decisoes/0362-entregas-de-webhook-repetidas.md)): `hook.first_delivery(&event.id).await?` devolve `false` para um id já recebido da fonte dentro de `webhooks.<nome>.remember` (padrão `72h`). Os ids ficam em memória por processo (`web.webhook_deliveries = "memory"`, padrão, até 100 000) ou na tabela `rors_webhook_deliveries`, compartilhada entre instâncias (`"database"`, com `.database()` e uma migration com `rors::webhook::create_webhook_deliveries_table(m)`). A falha do armazenamento é `503` (`RORS-WEB-012`). Para o id e o efeito entrarem juntos, `hook.first_delivery_in(&mut tx, &event.id).await?` (trait `WebhookTxExt`, no prelude) grava o id na transação da action, sempre na tabela: o job enfileirado com `enqueue(&mut tx)` e o id fazem commit juntos, e uma falha antes do commit deixa a nova tentativa de quem envia ser processada ([ADR 0366](decisoes/0366-entrega-de-webhook-na-transacao.md)). Com isso, o job com `200` imediato é a action enfileirando na mesma transação. O `#[webhook(provider = ..)]` ainda é planejado.

> **Estado da saída ([ADR 0426](decisoes/0426-webhooks-enviados.md)):** a crate `rors-webhooks` (`rors::webhook`, com `sqlite` ou `postgres`) envia um `POST` JSON assinado para um destino nomeado:
>
> ```rust
> let hook = rors::webhook::OutgoingWebhook::new("payments", "payment.paid", &payload)?;
> hook.deliver_later(&ctx, &mut tx).await?; // só sai se a transação fizer commit
> ```
>
> Cada destino é uma seção `[outgoing_webhooks.<nome>]`:
> - `url`, obrigatória, `https://` (o `http://` só vale em `development` e `test`), sensível e definida por `RORS__OUTGOING_WEBHOOKS__<NOME>__URL`;
> - `secret`, com pelo menos 32 bytes, definido por `RORS__OUTGOING_WEBHOOKS__<NOME>__SECRET`;
> - `header`, com padrão `webhook-signature`;
> - `timeout`, com padrão `10s` e faixa de `1s` a `1m`;
> - `allow_private_networks`, com padrão `false`; ligado, link-local e os metadados de nuvem (`169.254.169.254`) continuam recusados, e fora de `development` e `test` o boot registra o destino no log de auditoria (`RORS-HOOK-005`, [ADR 0429](decisoes/0429-auditoria-de-destino-aberto-a-redes-privadas.md)); o `rors check security` o lista entre as exceções ([ADR 0430](decisoes/0430-check-security-lista-destino-aberto.md)).
>
> O `header` não pode ser um cabeçalho que a entrega já manda ou que muda o enquadramento (`host`, `content-length`, `transfer-encoding` e afins). O `config show`, o painel e o MCP mostram da URL só `esquema://host/****`. O destino ausente é `RORS-HOOK-001`, e o evento (`[a-z0-9_.-]`, até 64) ou corpo acima de 32 KiB inválido é `RORS-HOOK-004`. O job `rors.DeliverWebhook` (fila `default`, até 8 tentativas) faz cada tentativa assim:
> - resolve o host uma vez;
> - recusa sem conectar (`RORS-HOOK-002`) se algum endereço não for público: loopback, redes privadas, link-local e `169.254.169.254`, CGNAT, ULA, multicast e faixas reservadas, inclusive dentro de IPv4 mapeado, NAT64 e 6to4;
> - conecta só num endereço conferido, sem resolver de novo (contra *DNS rebinding*), com TLS pelas raízes públicas;
> - assina o corpo no formato que o `Webhook<S>` confere na entrada e manda `webhook-id` (o mesmo em todas as tentativas) e `webhook-event`;
> - aceita só 2xx, sem seguir redirecionamentos.
>
> Qualquer outra falha é `RORS-HOOK-003`, e o job tenta de novo. As mensagens não levam a URL nem o segredo. O `/metrics` conta as entregas e as falhas por destino e motivo ([ADR 0427](decisoes/0427-metricas-dos-webhooks-enviados.md), em [docs/10](10-observabilidade.md)). Destinos por cliente em tabela, o histórico de entregas no painel e a assinatura pós-quântica são planejados.

## 8.6 GraphQL (`rors-graphql`, opcional)

**Base:** `async-graphql`, que é madura, usa macros e suporta subscriptions e federation. O RoRs adiciona a integração com Records, Policies e eager loading.

```bash
rors g graphql Product           # tipo, queries, mutations e testes
```

```rust
#[graphql_object(from = Product, policy = ProductPolicy)]
impl ProductGql {
    fields!(id, name, price, stock);                 // projeção explícita, sem expor colunas internas
    #[assoc] async fn category(&self) -> Category;   // DataLoader automático (sem N+1)
    #[assoc] async fn reviews(&self, first: i32) -> Connection<Review>;
}

#[graphql_mutation]
async fn create_product(ctx: &GqlCtx, input: ProductForm) -> Result<ProductGql> {
    // reutiliza o mesmo changeset e a mesma policy da action HTTP
}
```

| Preocupação | Solução padrão |
|-------------|----------------|
| N+1 | `#[assoc]` usa o mecanismo de preload do `rors-record` com batch por requisição |
| Autorização | Policy por objeto e por campo (`#[authorize(ProductPolicy::view_cost)]`) |
| Abuso | Limites de profundidade, complexidade e aliases. Introspection desligada em produção |
| Performance | **Persisted queries** (allowlist gerada no build do frontend) e cache por operação |
| Subscriptions | Transporte `graphql-ws` sobre o Cable (§8.7) |
| Federation | Apollo Federation v2 opcional (`--federation`) |
| Tipos no frontend | `graphql-codegen` gera hooks tipados a partir do schema exportado |

**Recomendação:** REST + Bridge cobre a maioria das aplicações. GraphQL é indicado quando há **muitos clientes heterogêneos** (mobile, parceiros) consumindo grafos de dados variáveis.

## 8.7 WebSockets (`rors-cable`)

```mermaid
flowchart LR
    B1[Navegador A] <-- WS --> N1[Nó web 1]
    B2[Navegador B] <-- WS --> N2[Nó web 2]
    N1 <--> PS[(Pub/Sub<br/>PG NOTIFY · Redis · NATS)]
    N2 <--> PS
    J[Worker / Job] -- broadcast --> PS
```

| Aspecto | Design |
|---------|--------|
| Canais | `#[channel("orders:{order_id}")]` com parâmetros tipados e autorização em `join` |
| Mensagens | Enums `Contract` → tipos TS. Codificação JSON (padrão) ou MessagePack (`?codec=msgpack`) |
| Autenticação | No handshake (cookie de sessão ou token). Reautorização periódica para sessões revogadas |
| Presença | `Presence::track(user)` com CRDT simples entre nós (ao estilo do Phoenix Presence) |
| Entrega | *At-most-once* por padrão. Com `#[channel(durable)]`, há buffer por canal com offset, e o cliente retoma com `resume_from` após reconectar |
| Backpressure | Fila limitada por conexão. Clientes lentos são desconectados com código 1013 em vez de consumir memória ilimitada |
| Escala | Cada conexão é uma task Tokio, com poucos KB por conexão ociosa. O pub/sub entre nós é trocável |
| Cliente | `@rors/cable`: reconexão com backoff, `useChannel`, `usePresence` |
| Broadcast a partir de dados | `#[record(broadcasts = "catalog:products")]` publica created/updated/deleted após o commit (via outbox) |

## 8.8 Server-Sent Events (SSE)

O SSE é preferível a WebSocket quando o fluxo é **só do servidor para o cliente**: notificações, progresso de jobs e **streaming de respostas de LLM**. Ele atravessa proxies HTTP sem configuração especial.

> **Estado ([ADR 0293](decisoes/0293-last-event-id-e-sse-sem-buffer.md)):** o fluxo é o `Sse` do axum, em `rors::axum::response::sse`, que pede uma crate de `Stream` no app. O framework traz:
> - o extrator `rors::LastEventId`, com o `Last-Event-ID` da reconexão em `as_str()` (`None` sem ele ou vazio); um valor com mais de 256 bytes ou fora do ASCII visível é `400` (`RORS-WEB-400`);
> - o `X-Accel-Buffering: no` em toda resposta `text/event-stream`, sem trocar o valor que a action puser;
> - os eventos tipados ([ADR 0360](decisoes/0360-eventos-sse-tipados.md)): `SseEvent::new(valor)` leva o `data` em JSON, com `with_id`, `with_event` e `with_retry`; `EventStream::new(stream)` é a resposta, para qualquer `rors::sse::Stream`, com keep-alive a cada 15 s (`with_keep_alive(..)`, `without_keep_alive()`); `EventStream::channel(capacidade)` devolve um `EventSender` e a resposta, sem crate de stream no app, e o `send` devolve `Err(Disconnected)` quando o cliente foi embora. Um `id` ou nome com quebra de linha, ou um valor que não serializa, encerra o fluxo ali, sem pânico. O `web.timeout` vale até a resposta começar, não para o fluxo.
>
> O `useEventSource`, o `ctx.events()` com retomada durável e o `#[bridge(live)]` do exemplo abaixo são planejados. Hoje, a action do exemplo usa `EventStream::channel` e lê o `LastEventId`.

```rust
#[action(GET "/imports/{id}/progress")]
pub async fn import_progress(ctx: Ctx, Path(id): Path<ImportId>, last: LastEventId) -> Result<Sse<impl Stream<Item = SseEvent<ImportProgress>>>> {
    let stream = ctx.events().subscribe::<ImportProgress>(id).resume_from(last);
    Ok(Sse::new(stream).keep_alive(Duration::from_secs(15)))
}
```

- **Eventos tipados** (`SseEvent<T>` → `useEventSource<ImportProgress>(routes.imports.progress({ id }))`).
- **Retomada:** `Last-Event-ID` é suportado nativamente quando a fonte é durável.
- **Compatibilidade:** compressão desligada automaticamente para `text/event-stream`, e os headers anti-buffering (`X-Accel-Buffering: no`) são incluídos.
- **Integração com o Bridge:** `#[bridge(live)]` em uma prop faz a página receber atualizações via SSE sem código extra.

## 8.9 Escolha do canal de comunicação

| Necessidade | Use |
|-------------|-----|
| Páginas da aplicação web | Bridge (`Page<T>`) |
| Clientes externos, mobile, parceiros | REST (`/api/v1`) + OpenAPI |
| Grafos variáveis com muitos clientes | GraphQL |
| Atualizações servidor → cliente | SSE |
| Bidirecional e de baixa latência (chat, colaboração, jogos) | WebSocket (Cable) |
| Ferramentas para agentes de IA | MCP (`/mcp`), ver [IA nativa](14-ia-nativa.md) |
| Comunicação assíncrona entre serviços | Outbox → RabbitMQ, Kafka, NATS, SQS/SNS, Service Bus, Pub/Sub, Pulsar ([Mensageria](16-mensageria.md)) |
| Comunicação síncrona entre serviços | gRPC (`tonic`) ou REST interno |
