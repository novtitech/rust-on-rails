# 3. Arquitetura interna

## 3.1 Camadas do framework

```mermaid
flowchart TB
    subgraph L5["Camada 5: Ferramentas"]
        CLI[rors CLI] --- GEN[Geradores] --- DEV[Dev Server + Painel /_rors] --- LSP[Diagnósticos / explain]
    end
    subgraph L4["Camada 4: Aplicação (código do usuário)"]
        SL[Fatias: actions, domain, records, pages, policies, jobs, events]
    end
    subgraph L3["Camada 3: Módulos de produto"]
        AUTH[auth] --- POL[policy] --- MAIL[mailer] --- CABLE[cable] --- JOBS[jobs] --- I18N[i18n] --- STOR[storage] --- CACHE[cache]
    end
    subgraph L2["Camada 2: Núcleo"]
        WEB[web: roteamento, extractors, respostas] --- REC[record: ORM + query builder + sql!] --- MIG[migrate] --- EVT[events + outbox] --- CFG[config + credentials] --- TEL[telemetry]
    end
    subgraph L1["Camada 1: Fundação (ecossistema)"]
        TOKIO[tokio] --- HYPER[hyper/axum/tower] --- SQLX[sqlx / tiberius] --- TRACING[tracing/otel] --- SERDE[serde/specta]
    end
    L5 --> L4 --> L3 --> L2 --> L1
```

**Regra interna:** uma camada só conhece as camadas abaixo dela. As crates da camada 3 são *opcionais* (feature flags), então um app só-API não compila `cable` nem SSR.

## 3.2 Componentes (crates)

O framework é publicado como uma *crate fachada* (`rors`) que reexporta as crates internas conforme as features habilitadas.

| Crate | Responsabilidade | Equivalente Rails |
|-------|------------------|-------------------|
| `rors-core` | `App`, ciclo de vida, sistema de módulos, contexto tipado (`Ctx`), injeção de dependências em compilação | Railties |
| `rors-web` | Roteamento, `#[action]`, extractors, respostas (`Json`, `Page`, `Redirect`, `Stream`, `Sse`), sessões, CSRF, cookies, flash | Action Controller / Action Dispatch |
| `rors-record` | ORM com 3 níveis (Active Record, query builder tipado, `sql!`), associações, changesets, escopos, multi-db | Active Record |
| `rors-record` (migrations) | DSL de migrations, snapshot de schema, lint de migrations perigosas (no `rors-record` desde o M2.1, ADR 0003) | Active Record Migrations |
| `rors-events` | Event bus em processo, assinantes, Transactional Outbox, adaptadores de broker | Active Support Notifications (bem mais completo) |
| `rors-messaging` | Integração entre sistemas: RabbitMQ, Kafka, NATS, Redis Streams, SQS/SNS, Service Bus, Pub/Sub, Pulsar, MQTT, com outbox/inbox, sagas e AsyncAPI ([Mensageria](16-mensageria.md)) | (não existe no Rails) |
| `rors-kv`, `rors-document`, `rors-wide`, `rors-analytics`, `rors-es` | Redis, MongoDB, Cassandra/ScyllaDB, ClickHouse e event store ([NoSQL e Event Store](15-nosql-e-event-store.md)) | (gems externas) |
| `rors-jobs` | Filas no banco (`SKIP LOCKED`) e tentativas (M5.1), unicidade com `unique_for` (M5.8), cron com o agendador (M5.9), prioridade com `priority` ([ADR 0080](decisoes/0080-prioridade-de-jobs.md)); adaptador Redis opcional planejado | Active Job + Solid Queue |
| `rors-cron` | Expressões cron sem dependências: leitura, conferência na compilação de `#[job(cron = "…")]` e próximos horários em UTC (M5.9) | Tarefas recorrentes do Solid Queue (`fugit`) |
| `rors-mailer` | `Mail` validado, envio via job e SMTP com TLS (M5.2); corpos em templates Askama com `#[derive(MailTemplate)]` (M5.11); `#[mailer]` e SES/SendGrid planejados | Action Mailer |
| `rors-webhooks` | Webhooks enviados: `OutgoingWebhook` e `deliver_later` pelo job `rors.DeliverWebhook`, `POST` assinado com HMAC-SHA256 e recusa de endereços que não são públicos ([ADR 0426](decisoes/0426-webhooks-enviados.md)); destinos por cliente e painel de entregas planejados | Webhooks de saída |
| `rors-cable` | Canais WebSocket e SSE, presença, pub/sub (PG `LISTEN/NOTIFY` → Redis/NATS) | Action Cable |
| `rors-view` | Protocolo **Bridge** (páginas React), SSR opcional, templates Askama, islands | Action View |
| `rors-assets` | Integração com Vite, manifest, fingerprint, embutir assets no binário | Asset Pipeline / Propshaft |
| `rors-auth` | Senhas (Argon2id), sessões, passkeys (WebAuthn), OAuth/OIDC, MFA TOTP, tokens de API, magic links | Devise / `has_secure_password` / gerador `authentication` do Rails 8 |
| `rors-policy` | Policies por recurso, escopos de autorização, RBAC/ABAC | Pundit / CanCanCan |
| `rors-i18n` | Fluent com chaves e argumentos verificados na compilação, plural e ordinais, idioma por `?locale`, sessão e `Accept-Language` (M5.5); formatação de moeda e data por locale planejada | I18n |
| `rors-telemetry` | Logs estruturados, traces, métricas Prometheus, exportação OTLP, `/up`, `/metrics` | Logger + Instrumentation |
| `rors-cache` | Cache de valores da aplicação: `.cache()` e `ctx.cache()`, valores em JSON com prazo, serviços `memory` e `null` ([ADR 0462](decisoes/0462-cache-em-memoria.md)) e `database`, compartilhado entre as instâncias ([ADR 0463](decisoes/0463-cache-no-banco.md)), com o `fetch` que calcula uma vez para as chamadas simultâneas ([ADR 0464](decisoes/0464-fetch-com-calculo-unico.md)) e as chaves separadas por tenant ([ADR 0477](decisoes/0477-cache-separado-por-tenant.md)); Redis, cache de fragmentos e de queries planejados | Active Support Cache |
| `rors-storage` | Arquivos da aplicação: `.storage()` e `ctx.storage()`, chaves validadas, serviços `disk` (gravação atômica) e `memory` ([ADR 0431](decisoes/0431-armazenamento-de-arquivos.md)); uploads, variantes de imagem, S3/GCS/Azure e URLs assinadas planejados | Active Storage |
| `rors-flags` | Feature flags de runtime compatíveis com OpenFeature ([Configuração](17-configuracao-e-modularidade.md#177-feature-flags-da-aplicação-runtime)) | (Flipper) |
| `rors-test` | `TestApp`, cliente HTTP, factories, transação por teste, fakes de portas, snapshot | Minitest/RSpec + FactoryBot |
| `rors-contract` | `#[derive(Contract)]`, geração de TS, rotas tipadas, OpenAPI | (não existe no Rails) |
| `rors-crypto` | API criptográfica com agilidade de algoritmo, perfis pós-quânticos, colunas criptografadas, CBOM ([Segurança](09-seguranca.md)) | Active Record Encryption (bem mais amplo) |
| `rors-graphql` (opcional) | GraphQL sobre `async-graphql` com DataLoader automático e policies ([Sistema Web](08-sistema-web.md)) | (gems externas) |
| `rors-identity` (opcional) | Servidor OAuth 2.1 / OpenID Connect | (Doorkeeper) |
| `rors-ai-dev` | MCP do projeto, skills, papéis de agente, memória, `rors verify`, guardrails ([IA nativa](14-ia-nativa.md)) | (não existe no Rails) |
| `rors-ai` | IA em tempo de execução: provedores LLM, `#[action(tool)]`, MCP da aplicação, RAG, evals | (não existe no Rails) |
| `rors-cli` | Binário `rors`: geradores, dev server, build, deploy | Rails CLI |
| `rors-macros` | Macros procedurais (`#[action]`, `#[derive(Record)]`, `sql!`, `t!`...) | (metaprogramação Ruby) |

> **Estado do `rors-storage` ([ADR 0431](decisoes/0431-armazenamento-de-arquivos.md)):** `.storage()` em `App::builder()` confere `[storage]` no boot e registra o serviço; nas actions e nos jobs, `ctx.storage()` grava, lê, consulta e apaga arquivos por chave:
>
> ```rust
> use rors::storage::{CtxStorageExt as _, StorageKey};
>
> let key = StorageKey::generate("relatorios")?; // relatorios/<uuid v7>
> ctx.storage().put(&key, csv.into_bytes()).await?;
> let csv = ctx.storage().get(&key).await?; // Option<Bytes>
> ```
>
> A chave é o único endereço: segmentos de letras ASCII, dígitos, `.`, `_` e `-` separados por `/`, até 512 bytes, sem `.`, `..`, segmento vazio, `/` no começo ou no fim, nem o prefixo reservado `.rors`. Fora disso é `RORS-STOR-002`, e a mensagem não repete a chave recusada. As chaves de configuração:
> - `storage.service`, com padrão `disk`. O `memory` guarda em memória e só vale em `development` e `test`. O `s3` guarda num bucket do AWS S3 ou compatível (R2, MinIO, Tigris), configurado em `[storage.s3]`: `bucket`, `region` (padrão `us-east-1`), `endpoint` (vazio usa o do AWS S3; `http://` só em `development` e `test`, ou com `allow_insecure_http` para um host da rede interna, sem URLs assinadas a menos que `public_endpoint` dê o domínio que o navegador usa, [ADR 0468](decisoes/0468-s3-http-na-rede-interna.md) e [ADR 0472](decisoes/0472-endpoint-publico-das-urls-assinadas.md)), `ca_file` (um PEM com as CAs de um S3 com certificado de uma CA própria, que substitui as raízes públicas, [ADR 0475](decisoes/0475-ca-propria-do-s3.md)), `path_style`, `timeout` (padrão `30s`), `part_size` (padrão 8 MiB) e as credenciais `access_key_id` e `secret_access_key`, por `RORS__STORAGE__S3__…`. As requisições vão assinadas pela SigV4 sobre HTTPS; nesta versão, só o `get` junta o arquivo na memória até `storage.max_object_bytes` ([ADR 0443](decisoes/0443-servico-s3.md)). As gravações em *streaming* (`put_stream`, upload) acima de uma parte vão em partes, com uma parte na memória de cada vez e o envio cancelado na falha ou no abandono ([ADR 0448](decisoes/0448-envio-em-partes-do-s3.md)), e o `open` e os downloads leem do bucket aos pedaços, pedindo só o trecho de um `Range` e conferindo a versão com `If-Match` ([ADR 0444](decisoes/0444-leitura-do-s3-em-streaming.md));
> - `storage.root`, com padrão `storage`: relativa à raiz do projeto ou absoluta, sem `..`. O boot cria a pasta;
> - `storage.max_object_bytes`, com padrão 25 MiB e faixa de 1 byte a 5 GiB.
>
> Configuração inválida impede o boot (`RORS-STOR-001`). O arquivo acima do limite é recusado antes de gravar e ao ler (`RORS-STOR-003`). O `disk` grava em `<root>/.rors-tmp/` e renomeia, de modo que quem lê vê o arquivo inteiro antigo ou o novo. `list(prefixo, after, limite)` devolve uma página (`Listing`) com os arquivos sob `prefixo/` em ordem de chave, cada um com chave, tamanho e data (`StoredEntry`), e o cursor `next` da próxima; o limite vai de 1 a `MAX_LIST_PAGE` (1000). No `s3` é o `ListObjectsV2` com `encoding-type=url`, e uma resposta que não respeita o pedido (cursor que não avança, chave fora do prefixo) dá `RORS-STOR-004`; no `disk`, os links simbólicos dentro da pasta não são seguidos e acima de 1 milhão de entradas percorridas (`MAX_LIST_SCAN`) a listagem é recusada (`RORS-STOR-004`); o que não é `StorageKey`, como os envios diretos pendentes, fica de fora, por isso uma página pode vir vazia com `next` ([ADR 0460](decisoes/0460-listagem-por-prefixo-no-storage.md)). `put_stream` grava os pedaços de um `Stream` à medida que chegam, como o corpo de uma requisição (`body.into_data_stream()`), sem juntar o arquivo na memória do `disk`. O limite é conferido a cada pedaço, a gravação é atômica como a do `put` e o temporário sai se a gravação parar no meio (limite, origem que falhou com `RORS-STOR-006`, *future* descartado) ([ADR 0433](decisoes/0433-gravacao-em-streaming-no-storage.md)). `open` abre a chave para ler em pedaços de 64 KiB (`StoredFile` e `ObjectStream`), e `ctx.storage().download(&key, "nome.csv").await?` devolve a resposta de download em pedaços, com `Content-Length` e o nome limpo, ou `404` se a chave não existe ([ADR 0434](decisoes/0434-leitura-em-streaming-e-download-do-storage.md)). O download leva o `Last-Modified` da última gravação (no `memory`, a hora do `put`); com `.revalidate()`, o `If-Modified-Since` igual ou posterior recebe `304` sem corpo ([ADR 0435](decisoes/0435-last-modified-no-download-do-storage.md)). Para retomar downloads, `download_range(&key, nome, range.as_ref())` com `range: Option<ByteRange>` na action responde `206` com `Content-Range` a um trecho (`bytes=a-b`, `bytes=a-`, `bytes=-n`), lendo do disco a partir do começo dele, e `416` a um trecho depois do fim. Vários trechos, outra unidade ou `If-Range` que não é a data do arquivo fazem o arquivo ir inteiro ([ADR 0436](decisoes/0436-pedidos-parciais-no-download-do-storage.md)). Um arquivo de formulário chega pelo extrator `Multipart` e vai para uma chave nova com `ctx.storage().put_upload("prefixo", part).await?`, em *streaming*, valendo o `body_limit` da action e `storage.max_object_bytes` ([ADR 0438](decisoes/0438-upload-multipart.md)). A chave nova leva só a extensão do nome enviado, quando tem de 1 a 10 letras ou dígitos (`<prefixo>/<uuid v7>.pdf`), e `StorageKey::extension()` a devolve para dar nome ao download ([ADR 0440](decisoes/0440-upload-no-scaffold.md)). O `Upload` traz o tipo reconhecido pelos primeiros bytes (`kind`: `FileKind::Pdf`, `Png`, `Jpeg`, `Gif`, `Webp` ou `Zip`, ou `None`), e `put_upload_as("prefixo", part, &[FileKind::Pdf])` só aceita os tipos da lista. O arquivo de outro tipo, ou de tipo não reconhecido (texto, SVG, HTML), é recusado com `415` (`RORS-WEB-415`) antes de gravar qualquer byte, e a chave leva a extensão do tipo real, não a do nome enviado ([ADR 0456](decisoes/0456-tipo-do-arquivo-pelo-conteudo.md)). No envio direto, `start_direct_upload_as` confere o pedido pela extensão do nome (`415` antes de assinar), e `finish_direct_upload_as` lê os primeiros bytes do pendente no bucket (`Range` e `If-Match`) antes da cópia: o conteúdo precisa ser do tipo da extensão da chave, e o recusado sai da área dos pendentes sem chegar à chave final. A confirmação traz o `kind` também sem lista ([ADR 0457](decisoes/0457-tipo-do-arquivo-no-envio-direto.md)). `discard(&chave)` apaga sem devolver erro o arquivo que saiu de um registro, mandando a falha para o log ([ADR 0441](decisoes/0441-arquivo-unico-e-descartado.md)). Nos geradores, o tipo de campo `attachment` guarda a chave numa coluna `<nome>_key` ([ADR 0437](decisoes/0437-tipo-attachment-nos-geradores.md)), conferida por `StorageKey::check_in`, que só aceita chaves sob `<tabela>/<campo>/`: assim a coluna não aponta para outro arquivo do app ([ADR 0439](decisoes/0439-chave-do-attachment-presa-ao-campo.md)). No boot, o `disk` apaga de `.rors-tmp/` as sobras de gravações interrompidas com mais de 24 horas; as recentes ficam, porque outro processo com a mesma raiz pode estar gravando ([ADR 0432](decisoes/0432-limpeza-das-sobras-do-storage.md)). A falha de disco é `RORS-STOR-004` e leva a chave, nunca o caminho. `ctx.storage()` sem `.storage()` é bug do app e entra em pânico com `RORS-STOR-005`. No `s3`, `presigned_download(&chave, nome, prazo)` devolve uma URL assinada pela consulta para o navegador baixar direto do bucket (a action responde com `Redirect::to(&url)`). A resposta vem como anexo com o nome limpo e `no-store`. No `disk` e no `memory` devolve `None`, e a action serve com `download_range`. O prazo vai de 1 segundo a 7 dias (`RORS-STOR-007`). Quem tem a URL baixa o arquivo até ela vencer, sem login. Ela não pode ser revogada antes do prazo, a não ser trocando as credenciais do bucket, e continua valendo se o acesso for retirado depois. Ela também fica no histórico do navegador e mostra ao cliente o id da chave de acesso, a região e o bucket. Por isso, confira o acesso antes de gerá-la, use minutos e não a registre em log ([ADR 0449](decisoes/0449-urls-pre-assinadas-do-s3.md)). Para o envio direto do navegador ao bucket, `presigned_upload("prefixo", nome, tamanho, prazo)` devolve um `DirectUpload` (`key`, `url` de `PUT` e `headers`). A URL só aceita exatamente aquele tamanho, com `Content-Type: application/octet-stream`, e grava na área dos pendentes (`.rors-uploads/<chave>`), nunca na chave final. A action depois confere o prefixo da chave e chama `confirm_upload(&chave)`, que copia o arquivo no próprio bucket para a chave final, presa à versão conferida, e devolve o tamanho, ou `None` se o arquivo não chegou. No `disk` e no `memory` devolve `None`, e o arquivo vem pela action com `put_upload`. O bucket precisa de CORS para o `PUT` e de uma regra de ciclo de vida em `.rors-uploads/`. Como no download, a URL vale até vencer, sem revogação: use minutos e limite quantas URLs cada usuário pede ([ADR 0453](decisoes/0453-envio-direto-ao-bucket.md)). Na action, `start_direct_upload("prefixo", &pedido, prazo)` e `finish_direct_upload("prefixo", &confirmação)` fazem o mesmo com os erros já em `AppError`, como o `put_upload`. A primeira responde `413` acima do limite. A segunda confere a chave com `check_in` antes de tocar o serviço e responde `422` para outra chave, `409` se o arquivo não chegou e `413` acima do limite. Os corpos `UploadRequest` e `UploadConfirmation` recusam campos desconhecidos ([ADR 0454](decisoes/0454-envio-direto-no-scaffold.md)).

> **Estado do `rors-cache` (ADRs [0462](decisoes/0462-cache-em-memoria.md), [0463](decisoes/0463-cache-no-banco.md), [0464](decisoes/0464-fetch-com-calculo-unico.md), [0477](decisoes/0477-cache-separado-por-tenant.md), [0479](decisoes/0479-prazo-do-cache.md) e [0480](decisoes/0480-metricas-do-cache.md)):** `.cache()` em `App::builder()` confere `[cache]` no boot e registra o `Cache` para `ctx.cache()`, nas actions e nos jobs. Cada valor vai em JSON sob uma chave de texto (de 1 a 250 bytes, sem caracteres de controle, senão `RORS-CACHE-002`), com um prazo de até um ano. O `fetch` é a forma de usar:
>
> ```rust
> let total: u64 = ctx
>     .cache()
>     .fetch("produtos:total", Duration::from_secs(60), || async {
>         Ok::<_, AppError>(Product::query().count(&ctx.db()).await?)
>     })
>     .await?;
> ```
>
> O `fetch` devolve o valor guardado ou calcula, guarda e devolve. Um erro do cálculo não guarda nada, e um valor guardado de outro tipo (o formato mudou num deploy) é calculado de novo. Há também `get`, `put` e `delete`; o `get` de outro tipo dá `RORS-CACHE-004`. A configuração tem seis chaves:
> - `cache.store`, com padrão `memory`: guarda na memória do processo (cada instância tem o seu, e reiniciar esvazia). O `database` guarda na tabela `rors_cache` do banco da aplicação, compartilhada entre as instâncias e mantida entre reinícios; precisa de `.database()` antes de `.cache()` e da tabela, criada numa migration com `rors::cache::create_cache_table(m)`. O `null` não guarda nada, para desligar o cache sem mudar o código;
> - `cache.max_entries`, com padrão 10 000 (de 1 a 10 milhões). Cheio, saem primeiro os vencidos e depois os que venceriam antes. No `database`, isso acontece na purga, a cada 256 gravações de cada processo: entre uma purga e outra, a tabela passa do limite por algumas linhas;
> - `cache.max_value_bytes`, com padrão 1 MiB (de 1 byte a 64 MiB), medido no JSON. O `put` de um valor maior dá `RORS-CACHE-003`, e o `fetch` o devolve sem guardar;
> - `cache.single_flight`, com padrão `true`: chamadas simultâneas do `fetch` para a mesma chave vazia calculam uma vez. A primeira calcula e guarda, e as outras esperam por ela e leem o valor guardado. Se a primeira não guardou (erro, valor grande demais, cancelada), cada uma das outras calcula, sem fila. Vale dentro de cada processo, e não no `null`;
> - `cache.scope_by_tenant`, com padrão `true`: dentro de um escopo de tenant (a camada `Tenant` da requisição, um job com tenant ou `with_tenant`), a chave guardada ganha o prefixo `tenant:<id>:`, e o mesmo `fetch("painel", ..)` guarda um valor por tenant. Sem escopo, ou em `across_tenants`, a chave é a da aplicação. O prefixo `tenant:` fica reservado (uma chave que começa com ele dá `RORS-CACHE-002`), e o limite de 250 bytes vale para a chave com o prefixo. `false` volta à chave única para todos os tenants;
> - `cache.timeout`, com padrão `1s` (de `1ms` a `1m`): o prazo de cada operação do `database`. Estourado, `get`, `put` e `delete` dão `RORS-CACHE-006`, e o `fetch` calcula sem esperar o banco travado (o `busy_timeout` do SQLite é de 5 s). A purga corre dentro do prazo da gravação que a dispara.
>
> As leituras e gravações contam no `/metrics` por resultado: `rors_cache_reads_total{result}` (`hit`, `miss`, `error`, `timeout`) e `rors_cache_writes_total{result}` (`stored`, `error`, `timeout`), docs/10.
>
> Configuração inválida impede o boot (`RORS-CACHE-001`), e `ctx.cache()` sem `.cache()` é `RORS-CACHE-005`. Uma falha do banco no `database` (fora do ar, ou sem a tabela) dá `RORS-CACHE-006` no `get`, no `put` e no `delete`; o `fetch` não falha por ela: calcula o valor, devolve, registra a falha no log (`warn`) e não tenta gravar. Fora do tenant, a chave vale para a aplicação inteira: inclua nela o que mais separa os valores, como o id do usuário (nunca um dado pessoal, que iria para o log nas mensagens de erro). No `database`, a gravação não participa da transação aberta.

## 3.3 Fluxo de uma requisição

```mermaid
sequenceDiagram
    autonumber
    participant C as Cliente
    participant H as Hyper (HTTP/1.1, HTTP/2)
    participant MW as Tower Middleware
    participant R as Router (tabela compilada)
    participant EX as Extractors
    participant P as Policy
    participant A as Action
    participant DB as Record / Transação
    participant OB as Outbox
    participant RS as Resposta

    C->>H: POST /products
    H->>MW: Request
    Note over MW: trace + request_id → timeout → limite de concorrência → compressão → secure headers → CORS → sessão → CSRF → autenticação → tenant → rate limit
    MW->>R: Request enriquecido
    R->>EX: match O(1) por método+path (radix tree)
    Note over EX: Ctx, Current<User>, Form<ProductForm> (desserializa + valida)<br/>erro de validação → 422 tipado
    EX->>P: authorize!(ProductPolicy::create(&user))
    P-->>A: permitido (ou 403 / redirect para login)
    A->>DB: begin → Product::create(input, &tx)
    A->>OB: tx.emit(ProductCreated) / Job.enqueue(&tx)
    DB->>DB: commit (dados + eventos + jobs atomicamente)
    A->>RS: Redirect / Page / Json / Stream
    RS->>C: Resposta (HTML shell, JSON Bridge ou API)
    OB-->>OB: Dispatcher entrega eventos após o commit (assinantes, jobs, broker)
```

### Detalhes importantes do fluxo

1. **Tabela de rotas montada em compilação.** As macros `#[action]` registram rotas via *distributed slices* (`linkme`). Em tempo de execução, o boot apenas monta a radix tree. Rotas duplicadas ou conflitantes geram erro no boot de teste (`rors check routes`).
2. **Extractors são o "strong parameters" do RoRs.** `Form<T>`, `Json<T>`, `Query<T>` e `Path<T>` desserializam **e validam** (`#[derive(Validate)]`). Campos não declarados são ignorados, então mass assignment é impossível por construção.
3. **Erros têm um único caminho.** Toda action retorna `rors::Result<T>`, e o `AppError` é convertido em:
   - HTML/Bridge: página de erro ou redirect com flash;
   - API: `application/problem+json` (RFC 9457);
   - dev: página de erro rica com o trace, a query que falhou e o código-fonte.
4. **Efeitos após o commit.** Eventos e jobs emitidos com `&tx` só são entregues se a transação fizer commit. Isso resolve o problema clássico dos callbacks `after_save` do Rails.
5. **Backpressure.** `ConcurrencyLimit`, `LoadShed` e timeouts por rota protegem o processo de sobrecarga, e trabalho bloqueante vai para `spawn_blocking` automaticamente em `#[action(blocking)]`.

## 3.4 Anatomia de uma Action

Uma action é uma função assíncrona. Não existe classe controller.

```rust
// app/src/features/catalog/actions/create_product.rs
use rors::prelude::*;
use crate::features::catalog::{Product, ProductForm, ProductPolicy, events::ProductCreated};

#[action(POST "/products", name = "products.create")]
pub async fn create_product(
    ctx: Ctx,
    user: Current<User>,
    Form(input): Form<ProductForm>,
) -> Result<Redirect> {
    authorize!(ProductPolicy::create(&user))?;

    let tx = ctx.db().begin().await?;
    let product = Product::create(input, &tx).await?;
    tx.emit(ProductCreated { id: product.id });
    tx.commit().await?;

    Ok(redirect_to!(products.show, id = product.id)
        .notice(t!("catalog.product.created", name = &product.name)))
}
```

```rust
// app/src/features/catalog/actions/list_products.rs  (Query: sem efeitos colaterais)
#[action(GET "/products", name = "products.index")]
pub async fn list_products(ctx: Ctx, Query(f): Query<ProductFilter>) -> Result<Page<ProductsIndex>> {
    let products = Product::query()
        .scoped(&f)                       // escopos declarados no Record
        .preload(Product::category)
        .paginate(f.page, 24)
        .all(ctx.db().reader())             // réplica de leitura, se configurada
        .await?;

    Ok(Page::new("catalog/ProductsIndex", ProductsIndex { products, filter: f }))
}
```

`#[action]` gera:
- o registro da rota e o nome (`products.create`) usado por `redirect_to!` e pelos helpers TS;
- os metadados para `rors routes`, OpenAPI e o painel `/_rors`;
- um span de tracing com atributos (`action`, `user.id`, `tenant`);
- a classificação **Command** (POST/PUT/PATCH/DELETE) ou **Query** (GET/HEAD). Uma Query que tenta abrir transação de escrita gera aviso em dev.

## 3.5 Sistema de módulos

### Fatia = módulo Rust com um manifesto

Toda pasta em `app/src/features/*` é uma fatia. As actions, os jobs e os assinantes declarados com macros são **descobertos automaticamente** (convenção). O arquivo `mod.rs` só existe para expor a API pública e configurar o que foge da convenção.

```rust
// app/src/features/catalog/mod.rs
mod actions;
mod domain;
mod policies;
mod records;
pub mod events;

pub use records::{Product, ProductId, Category};
pub use events::ProductCreated;

#[rors::slice]
impl Catalog {
    // Opcional: só o que foge da convenção
    fn configure(app: &mut SliceBuilder) {
        app.subscribe::<orders::OrderPlaced>(handlers::reserve_stock)
           .layer(rate_limit::per_ip(100, Minute));
    }
}
```

### Composição da aplicação

```rust
// app/src/app.rs
pub fn app() -> App {
    App::builder()
        .config::<AppConfig>()                     // config tipada, validada no boot
        .slice::<features::accounts::Accounts>()
        .slice::<features::catalog::Catalog>()
        .slice::<features::orders::Orders>()
        // Ports & Adapters: ligação em compilação, sem container de reflexão
        .provide::<dyn PaymentGateway>(|cfg| StripeGateway::new(&cfg.stripe))
        .provide::<dyn Storage>(|cfg| S3Storage::new(&cfg.storage))
        .routes(routes::draw)
        .build()
}
```

```rust
// app/src/routes.rs: só montagem e escopos (as rotas ficam nas actions)
pub fn draw(r: &mut Routes) {
    r.mount::<Catalog>("/");
    r.mount::<Orders>("/orders").layer(require_login());
    r.scope("/admin", |r| {
        r.layer(require_role(Role::Admin));
        r.mount::<admin::Admin>("/");
    });
    r.api("/api/v1", |r| r.mount::<catalog::api::CatalogApi>("/"));
}
```

### Injeção de dependências sem reflexão

- `Ctx` é um handle barato (`Arc` interno) para os serviços registrados.
- `ctx.get::<dyn PaymentGateway>()` é resolvido por `TypeId` com verificação no **boot**: se faltar um provider, a aplicação não sobe, e `rors check` acusa o problema antes do deploy.
- Nos testes: `TestApp::new().provide::<dyn PaymentGateway>(FakePaymentGateway::approving())`.

### Engines (plugins)

Fatias reutilizáveis distribuídas como crates, equivalentes às Rails Engines:

```bash
rors add rors-admin        # painel administrativo gerado a partir dos Records
rors add rors-billing      # assinaturas e cobrança recorrente
```

Uma engine é uma crate que exporta um `#[rors::slice]`, suas migrations e suas páginas. `rors add` registra a fatia e copia as migrations.

### Fatia → crate (escala de compilação)

```bash
rors extract crate catalog
```

O comando move `features/catalog` para `crates/catalog/` no workspace, ajusta os imports e transforma as regras de fronteira em dependências do Cargo. Isso traz **compilação paralela e incremental por fatia**, essencial em bases grandes.

## 3.6 Equivalentes dos recursos amados do Rails

| Rails | RoRs | Como funciona | O que melhora |
|-------|------|---------------|---------------|
| **Active Record** | `rors-record` | `#[derive(Record)]`, associações, escopos, changesets, 3 níveis de API | Tipos verificados, sem N+1 silencioso, sem callbacks ocultos ([detalhes](04-camada-de-dados.md)) |
| **Action Controller** | Actions | Uma função por caso de uso, extractors validados | Sem "fat controller" e sem filtros `before_action` invisíveis (middlewares e policies explícitos) |
| **Action Mailer** | `rors-mailer` | `Mail` e `deliver_later` (M5.2, [ADR 0023](decisoes/0023-mailer.md)); preview em `/_rors/mail` (M6.10, [ADR 0037](decisoes/0037-preview-de-emails-no-painel.md)); templates Askama de texto e HTML com `#[derive(MailTemplate)]` (M5.11, [ADR 0048](decisoes/0048-templates-de-email.md)); `#[mailer]` planejado | Template verificado em compilação, envio sempre via job transacional |
| **Action Cable** | `rors-cable` | `#[channel("orders:{id}")]`, mensagens tipadas, `useChannel()` tipado no TS | Tipos compartilhados, milhões de conexões por nó com Tokio, fallback SSE |
| **Action View** | `rors-view` | Páginas React via Bridge, ou Askama + islands | Props tipadas, SSR opcional com streaming ([detalhes](05-frontend.md)) |
| **Asset Pipeline** | `rors-assets` + Vite | Vite no dev (HMR), manifest e fingerprint no build, assets embutidos no binário | Deploy de um arquivo só, `Cache-Control: immutable` automático |
| **Scaffolding** | `rors generate scaffold` | Gera a fatia completa: migration, record, actions, páginas TSX, policy, testes | Gera também os tipos TS e os testes de policy |
| **Migrations** | `rors-record` | DSL Rust reversível ou SQL puro, snapshot `db/schema.rs` | Lint de migrations perigosas (estilo `strong_migrations`) e geração por dialeto |
| **Helpers** | Funções + `shared/` + helpers TS gerados | `format_money`, `routes.*`, `t()` | Helpers de rota tipados nos dois lados |
| **Generators** | `rors generate *` | Templates customizáveis em `.rors/templates/` | Geradores do usuário em Rust ou Tera |
| **Convention over Configuration** | Macros + descoberta automática | Nomes de tabela, rotas REST, filas, chaves I18n por convenção | Convenções verificadas em compilação, `rors explain` |
| **Hot Reload** | `rors server` | Hot-patching de funções + reinício incremental + Vite HMR | Ver §3.7 |
| **Background Jobs** | `rors-jobs` | `#[derive(Job)]`, fila no próprio banco (`SKIP LOCKED`), `#[job(cron = "…")]` | Enfileiramento transacional, sem Redis obrigatório |
| **I18n** | `rors-i18n` (Fluent) | `t!("chave", var = x)`, arquivos `.ftl` | Chave ausente = erro de compilação, gramática rica (plural, gênero) |
| **Authentication** | `rors generate auth` | Código gerado na sua app (estilo Rails 8): senha, passkeys, OAuth, MFA | Argon2id, passkeys e proteção contra enumeração por padrão |
| **Authorization** | `rors-policy` | `impl Policy<Product>`, `authorize!`, `policy_scope` | `rors check` encontra actions sem autorização |
| **ORM** | `rors-record` | Ver [Camada de Dados](04-camada-de-dados.md) | SQL Server, réplicas, multi-tenant |
| **Logging** | `rors-telemetry` | JSON estruturado em produção, legível em dev, filtragem de parâmetros sensíveis | Correlação automática com trace_id |
| **Telemetria** | `rors-telemetry` | OpenTelemetry (traces, métricas, logs), `/metrics` Prometheus | Spans automáticos por action, query, job, e-mail e evento |
| **CLI integrada** | `rors` | Ver [CLI](07-cli.md) | `explain`, `check`, `doctor`, `deploy` |

### Exemplos curtos

**Job** (implementado no M5.1, [ADR 0022](decisoes/0022-jobs-no-banco.md); o `#[mailer]` é planejado)
```rust
#[derive(Job, Serialize, Deserialize)]
#[job(queue = "mailers", max_attempts = 5)]
pub struct SendOrderConfirmation { pub order_id: i64 }

impl Perform for SendOrderConfirmation {
    async fn perform(self, ctx: Ctx) -> Result<(), JobError> {
        let order = Order::find(OrderId::new(self.order_id), &ctx.db()).await?;
        let mail = Mail::new(order.email.clone(), "Pedido confirmado")
            .with_template(&OrderConfirmation { number: order.id.get() })?;
        ctx.mailer().deliver(&mail).await?;
        Ok(())
    }
}

// Corpos em `templates/order_confirmation.txt` e `.html`, ao lado deste arquivo (M5.11)
#[derive(MailTemplate)]
#[mail(text = "templates/order_confirmation.txt", html = "templates/order_confirmation.html")]
struct OrderConfirmation { number: i64 }

// Dentro de uma action: só será executado se a transação fizer commit
SendOrderConfirmation { order_id: order.id.get() }.enqueue(&mut tx).await?;
```

Os templates de e-mail são conferidos na compilação: uma variável que não é campo do struct não compila, e o HTML escapa os valores. O texto (`.txt`) é obrigatório, e o HTML (`.html`) é opcional ([ADR 0048](decisoes/0048-templates-de-email.md)). Uma função `#[rors::mailer::mail_preview]` que monta o e-mail com dados fictícios aparece no painel `/_rors/mail`, renderizada sem enviar ([ADR 0145](decisoes/0145-previews-de-email.md)).

Um job com `#[job(unique_for = "10m")]` não ganha cópia na fila enquanto um igual (mesmo nome e mesmos dados) estiver pendente ou rodando dentro do prazo: `enqueue` devolve o id do que já está lá ([ADR 0045](decisoes/0045-unicidade-de-jobs.md)). Um job com `#[job(cron = "30 3 * * *")]` (e `Default`) é enfileirado pelo agendador no horário, em UTC, uma vez por horário mesmo com vários workers ([ADR 0046](decisoes/0046-jobs-agendados-cron.md)). Um job com `#[job(priority = 10)]` (de -100 a 100, padrão 0) sai antes dos jobs de menor prioridade já prontos na mesma fila; a coluna vem de `rors::jobs::add_job_priority(m)` ([ADR 0080](decisoes/0080-prioridade-de-jobs.md)).

**Policy** (as decisões são funções que devolvem `Decision`, aplicadas com `authorize!`: [ADR 0025](decisoes/0025-policies-e-check-authz.md); a trait `Policy<R>` existe só com `type Subject` e `scope`, aplicada com `query().scoped::<P>(&user)`: [ADR 0373](decisoes/0373-escopo-de-policy.md), e ao `{id}` da rota pelo extrator `Load<R, P>`: [ADR 0374](decisoes/0374-extrator-load.md); os métodos por ação do exemplo são planejados)
```rust
pub struct ProductPolicy;

impl Policy<Product> for ProductPolicy {
    fn create(user: &User) -> bool { user.has_role(Role::Catalog) }
    fn update(user: &User, p: &Product) -> bool { user.is_admin() || p.owner_id == user.id }
    fn scope(user: &User, q: QueryOf<Product>) -> QueryOf<Product> {
        if user.is_admin() { q } else { q.filter(products::published.eq(true)) }
    }
}
```

**Canal em tempo real**
```rust
#[channel("orders:{order_id}")]
pub struct OrderChannel { order_id: OrderId }

impl Channel for OrderChannel {
    type Message = OrderStatusChanged;           // vira tipo TS
    async fn join(&self, user: &Current<User>, ctx: &Ctx) -> Result<bool> {
        Ok(Order::find(self.order_id, &ctx.db()).await?.customer_id == user.id)
    }
}

OrderChannel { order_id }.broadcast(&ctx, OrderStatusChanged::Shipped).await?;
```
```tsx
useChannel(channels.orders({ orderId }), (msg) => setStatus(msg.status)); // msg: OrderStatusChanged
```

**I18n**
```ftl
# config/locales/pt-BR/catalog.ftl
catalog-product-created = Produto "{ $name }" criado com sucesso.
catalog-stock = { $count ->
    [0] Esgotado
    [one] Resta { $count } unidade
   *[other] Restam { $count } unidades
}
```
```rust
// src/lib.rs: os .ftl entram no binário, conferidos na compilação
rors::App::builder().root(rors::project_root!()).i18n(rors::locales!())

#[action(GET "/ola/{name}", name = "home.greeting")]
pub async fn greeting(locale: Locale, Path(name): Path<String>) -> Result<Json<Value>> {
    // Chave em todos os idiomas e argumentos exatos, ou erro de compilação (RORS-I18N-004)
    Ok(Json(json!({ "greeting": t!(locale, "home-greeting", name = name) })))
}
```

> **Estado (M5.5, [ADR 0026](decisoes/0026-i18n-fluent.md)):**
> - `config/locales/<idioma>/*.ftl` são embutidos por `rors::locales!()` e registrados com `.i18n(..)`; o idioma padrão é `i18n.default_locale` (padrão `pt-BR`), e o boot falha sem ele (`RORS-I18N-001`) ou com um arquivo inválido (`RORS-I18N-002`).
> - `t!(locale, "chave", arg = valor)` confere na compilação que a chave existe em todos os idiomas e que os argumentos são as variáveis usadas; devolve `String`, sem escapar HTML (use `rors::html::escape` em HTML montado à mão). Os argumentos de texto perdem os controles bidirecionais, e só a função `NUMBER` é aceita.
> - O extrator `Locale` escolhe o idioma por `?locale=`, depois pela preferência gravada na sessão com `locale.remember(&session)` ([ADR 0077](decisoes/0077-idioma-por-query-e-sessao.md)), depois pelo `Accept-Language` (até 512 bytes e 16 idiomas; o mesmo idioma de outra região serve); fora de requisições, use `ctx.i18n().locale("en")`.
> - Um `.ftl` novo só é visto com um `build.rs` que tenha `cargo::rerun-if-changed=config/locales`; o `rors new` cria esse `build.rs`, os arquivos `pt-BR` e `en` e o `.i18n(..)`.
> - `i18n.ts` para o React (M5.10, [ADR 0047](decisoes/0047-i18n-ts.md)): `rors contracts` compila os `.ftl` para TypeScript, com `t("chave", { arg })` tipado e a mesma formatação do servidor.
> - Uma resposta que usa `Locale` ganha `Vary: Accept-Language`.
> - `rors check i18n` ([ADR 0078](decisoes/0078-check-i18n.md)) aponta, sem compilar, chaves que faltam em algum idioma e chaves sem uso.
> - Planejados: recarga dos `.ftl` em desenvolvimento, `DATETIME` e moeda, e mensagens nos geradores de fatia, recurso e autenticação.

## 3.7 Hot reload em Rust: estratégia realista

Recompilar Rust é mais lento que recarregar Ruby. Por isso, o RoRs combina quatro técnicas, da mais rápida para a mais lenta:

| Mudança | Técnica | Latência alvo |
|---------|---------|---------------|
| TSX, CSS, Tailwind | Vite HMR | instantâneo |
| Arquivos `.ftl`, `config/*.toml` | Recarga em tempo de execução (só em dev) | < 100 ms |
| Templates Askama | Modo dev interpretado (em produção, compilado) | < 200 ms |
| Corpo de funções Rust | **Hot-patching**: recompila só a crate alterada com Cranelift e aplica o patch no processo vivo (técnica do `subsecond`) | ~1 s |
| Mudança estrutural (structs, assinaturas, macros) | Reinício incremental com `mold`/`lld`, **socket preservado** (`listenfd`) para o navegador não perder a conexão | poucos segundos |

O `rors server` também mantém o estado do dev (sessão de login, conexões do pool) entre reinícios sempre que possível.

> **Estado (M6.15, [ADR 0051](decisoes/0051-rors-server-com-reinicio.md)):** o `rors server` recompila ao salvar e troca o processo só se compilar. A porta não fecha: a CLI fica com ela e repassa as conexões TCP para a aplicação, numa porta local, em vez de passar o socket com `listenfd`, que exigiria `unsafe`. Hot-patching, recarga de `.ftl` e de `config/` sem reinício e a preservação de sessões em memória são planejados.

## 3.8 Concorrência, escalabilidade e resiliência

- **Stateless por padrão:** sessões em cookie criptografado (ou DB/Redis), e nenhum estado em memória obrigatório. Nós web escalam horizontalmente atrás de qualquer load balancer.
- **Jobs:** vários workers consomem a mesma fila com `FOR UPDATE SKIP LOCKED` (PostgreSQL, MySQL 8+, MariaDB 10.6+). Para SQL Server e SQLite, o RoRs usa hints e estratégias equivalentes por dialeto.
- **Cable:** o pub/sub entre nós começa com PostgreSQL `LISTEN/NOTIFY` e troca para Redis ou NATS sem mudar o código.
- **Integração entre serviços:** o outbox publica em RabbitMQ, Kafka, NATS ou nos brokers de nuvem, e o broker é escolhido por configuração ([Mensageria](16-mensageria.md)).
- **Banco:** pool por papel (primário e réplicas), roteamento automático de leituras em Queries e *sticky reads* após escrita na mesma sessão. Hoje existe a réplica de leitura escolhida por consulta, com `ctx.db().reader()` ([ADR 0157](decisoes/0157-replica-de-leitura.md)); os *sticky reads* também existem ([ADR 0207](decisoes/0207-sticky-reads.md)): numa requisição de escrita, e por `database.sticky_reads` (padrão `5s`) nas seguintes do mesmo cliente, o `reader()` usa o primário. O roteamento automático das leituras para a réplica, sem o `reader()`, continua planejado.
- **Resiliência:** timeouts por action e por query, circuit breaker nos adaptadores (`#[port(circuit_breaker)]`), retries com jitter em jobs e shutdown gracioso (drena requisições e devolve jobs à fila).

## 3.9 Segurança por padrão

Resumo abaixo. O detalhamento completo, incluindo JWT, OAuth2/OIDC, RBAC/ABAC e criptografia pós-quântica, está em [Segurança](09-seguranca.md).

| Ameaça | Proteção padrão |
|--------|-----------------|
| SQL injection | Query builder e `sql!` sempre com bind. Interpolação de string em SQL não compila |
| XSS | React e Askama escapam por padrão, e a CSP é gerada com nonce |
| CSRF | Token por sessão em formulários e no Bridge (header) |
| Mass assignment | Extractors tipados: só os campos do struct são aceitos |
| Senhas | Argon2id com parâmetros OWASP, comparação em tempo constante |
| Força bruta | Rate limit por IP e por conta em login, reset e MFA |
| Segredos | `config/credentials/*.age` criptografados, chave fora do repositório |
| Vazamento em logs | Filtro de parâmetros (`password`, `token`, `cpf`...) configurável |
| Código inseguro | Código gerado com `#![forbid(unsafe_code)]` |
| Auditoria | `#[record(audited)]` grava quem alterou o quê e quando (tabela `rors_audits`; existe desde o [ADR 0348](decisoes/0348-auditoria-de-records.md), com as operações em massa desde o [ADR 0349](decisoes/0349-auditoria-das-operacoes-em-massa.md), sem o `upsert`) |
