# Changelog

Todas as mudanças relevantes do Rust on Rails são registradas aqui.

O formato segue o [Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/) e o projeto adota o [Versionamento Semântico](https://semver.org/lang/pt-BR/). Enquanto a versão for `0.x`, versões *minor* podem conter mudanças incompatíveis, sempre listadas em **Incompatível**.

## [Não lançado]

### Adicionado

- Layouts por pasta no preset `fullstack`: `web/src/pages/<pasta>/layout.tsx` envolve as páginas da pasta e das subpastas dentro do `AppLayout`, sem remontar entre as navegações da pasta. `createBridgeApp` aceita `layouts`, o `@rors/react` exporta `layoutChain` e `layoutKeys` (`web/src/rors/layouts.ts`), o `web/AGENTS.md` lista os layouts à parte das páginas e `rors generate layout <pasta>` cria o arquivo. Projetos existentes: atualize `web/src/main.tsx` e traga `layouts.ts` e `app.tsx` de um projeto novo (ADR 0447).
- `rors new --api` e `rors new --microservice`, atalhos dos presets, e o preset `microservice`: API sem `web/` com a fila de jobs já ligada (`.jobs()` e a migration `create_rors_jobs`), recusado sem banco (ADR 0446).
- O `rors new` cria o `Dockerfile` e o `.dockerignore` e, com `--db postgres`, o `deploy/docker-compose.yml` de desenvolvimento; `--no-docker` deixa os três de fora. O `.dockerignore` gerado passa a excluir `storage` (ADR 0445).
- O serviço `s3` do `rors-storage` lê os downloads aos pedaços: o `open` faz só um `HEAD` (tamanho, data, versão e o limite de `storage.max_object_bytes`), o corpo vem do `GET` sem ser juntado na memória, um `Range` pede ao bucket só o trecho (`206`), o `If-Match` recusa uma versão gravada no meio, e um corpo curto ou parado além de `storage.s3.timeout` sem dados vira erro (ADR 0444).
- Serviço `s3` do `rors-storage` (`storage.service = "s3"`): um bucket do AWS S3 ou compatível (Cloudflare R2, MinIO, Tigris), configurado em `[storage.s3]` (`bucket`, `region`, `endpoint`, `path_style`, `timeout` e as credenciais sensíveis `access_key_id` e `secret_access_key`), conferido no boot (`https://` obrigatório fora de `development` e `test`) e acessado por HTTPS com a assinatura SigV4 própria. `LastModified::parse` e `LastModified::to_system_time` no `rors-web` (ADR 0443).
- Base do futuro serviço `s3` do `rors-storage`: assinatura AWS SigV4 própria (interna), sobre o `hmac` e o `sha2` já usados pelos webhooks, conferida pelos exemplos oficiais da documentação do Amazon S3 (ADR 0442).
- A coluna de um `attachment` gerado é única (também num Record com tenant, na tabela inteira): cada arquivo pertence a um registro só. `Storage::discard(&str)` apaga sem devolver erro o arquivo que saiu de um registro, com a falha no log, e o `scaffold` o usa para descartar o arquivo substituído na alteração e os do registro apagado (ADR 0441).
- `rors generate scaffold` aceita `attachment`: gera para cada campo a action de upload (`POST /<recurso>/uploads/<campo>`, com a policy das escritas e `body_limit` de 26 MiB) e a de download (`GET /<recurso>/{id}/<campo>`, com `Range` e nome `<campo>-<id>.<extensão>`). O formulário ganha um campo de arquivo que envia pelo novo `uploadFile` do `@rors/react` (`web/src/rors/upload.ts`), a página Show ganha o link "Baixar", e o projeto recebe `.storage()`, o serviço `memory` nos testes e `/storage` no `.gitignore`. `Storage::put_upload` guarda na chave a extensão curta do nome enviado, e `StorageKey::extension()` a devolve (ADR 0440).
- `StorageKey::check_in(key, prefix)`: confere a chave e exige que fique sob `prefix/`, com erro que diz o prefixo sem repetir a chave. A coluna de um `attachment` gerado passa a aceitar só arquivos enviados ao upload do próprio campo (`<tabela>/<campo>/`), e uma chave de outro arquivo do app dá `422` (ADR 0439).
- Upload multipart: o extrator `Multipart` (`next_part`, partes `Part` com `name`, `file_name` limpo, `content_type`, `text` limitado a 64 KiB e conteúdo em *streaming*), até 64 partes por formulário, e `Storage::put_upload`, que guarda a parte numa chave nova e devolve o `Upload`; acima do `body_limit` ou de `storage.max_object_bytes` é `413`. Dependência nova: `multer` (pela feature `multipart` do `axum`), com `encoding_rs`, `core_detect` e `multiversion_no_op` (ADR 0438).
- Tipo de campo `attachment` nos geradores: `contract:attachment` cria a coluna `contract_key` (`string` de até 512 bytes) com a chave do arquivo no `rors-storage`, conferida no changeset por uma função gerada que só aceita chaves em `<tabela>/<campo>/` (ADR 0439); factory e teste do `generate api` usam chaves válidas nesse prefixo, e o `scaffold` recusa o campo até existir upload de arquivos (ADR 0437).
- Pedidos parciais para retomar downloads: o extrator `Option<ByteRange>` (`Range: bytes=…` e `If-Range`), `ByteRange::resolve`, `Download::partial` (`206`), `Download::range_not_satisfiable` (`416`), `Download::accept_ranges` e `Storage::download_range`, que lê do disco só o trecho pedido (ADR 0436).
- `Storage::download` leva o `Last-Modified` da última gravação (`StoredFile::modified`), e `Download::last_modified` põe a data em qualquer download; com `.revalidate()`, a cópia do navegador recebe `304` enquanto o arquivo não muda (ADR 0435).
- `Storage::open` lê um arquivo em pedaços de 64 KiB (`StoredFile`, `ObjectStream`), `Storage::download` responde o download em pedaços com `Content-Length` (ou `404`), e `Download::stream` envia qualquer `Stream` de tamanho conhecido como anexo (ADR 0434).
- `Storage::put_stream` grava um `Stream` de pedaços (como `body.into_data_stream()`) sem juntar o arquivo na memória do `disk`, com o limite conferido a cada pedaço, gravação atômica, limpeza do temporário quando a gravação para no meio e o código `RORS-STOR-006` para a origem que falha (ADR 0433).
- No boot, o serviço `disk` do `rors-storage` apaga de `storage.root/.rors-tmp/` os arquivos de gravações interrompidas com mais de 24 horas, até 10 000 por boot (ADR 0432).
- Crate `rors-storage` (`rors::storage`): `.storage()` no boot e `ctx.storage()` com `put`, `get`, `exists` e `delete` por `StorageKey` validada, serviços `disk` (gravação atômica sob `storage.root`) e `memory` (só em `development` e `test`), limite `storage.max_object_bytes` e os códigos `RORS-STOR-001` a `RORS-STOR-005` (ADR 0431).
- `rors check security` (e a etapa `security` do `rors verify`) lista como exceção `allow_private_networks` cada destino de webhook enviado aberto a redes privadas no `rors.toml` e em `config/*.toml`, menos os arquivos de `development` e `test` (ADR 0430).
- Fora de `development` e `test`, o boot registra no log de auditoria (`rors.audit`, `RORS-HOOK-005`) cada destino de webhook enviado com `allow_private_networks = true`, sem a URL (ADR 0429).
- `rors generate monitoring`: painel "Webhooks enviados por segundo, por destino" no `jobs.json` e alerta `RorsWebhooksFailing` (mais de 5 falhas a um destino em 30 minutos, por motivo) (ADR 0428).
- Contadores dos webhooks enviados no `/metrics`: `rors_webhooks_delivered_total{destination}` e `rors_webhooks_failed_total{destination,reason}`, com o motivo entre `private_address`, `dns`, `connect`, `tls`, `http`, `timeout`, `status` e `invalid` (ADR 0427).
- Webhooks enviados: crate `rors-webhooks` (`rors::webhook::OutgoingWebhook`), com `deliver_later(&ctx, &mut tx)` pelo job `rors.DeliverWebhook`. Destinos em `[outgoing_webhooks.<nome>]` (`url` e `secret` pelo ambiente, `header`, `timeout`, `allow_private_networks`). O `POST` vai assinado com HMAC-SHA256 no formato que `Webhook<S>` confere, com `webhook-id` e `webhook-event`, e recusa hosts que resolvem para endereços que não são públicos (contra SSRF e *DNS rebinding*). Só 2xx conta como entrega, sem seguir redirecionamentos. Códigos `RORS-HOOK-001` a `RORS-HOOK-004` (ADR 0426).
- Regra `add_column_rewrite` (`Lint::AddColumnRewrite`) no `rors db lint`: aviso para `ADD COLUMN` escrito à mão com padrão volátil, `serial`, `IDENTITY` ou `GENERATED .. STORED` sobre uma tabela existente, que reescreve a tabela no PostgreSQL (ADR 0425).
- No formato de log `json`, cada linha emitida no escopo de um tenant (action com `.tenant::<T>()` ou job com tenant) leva `tenant` na raiz (ADR 0424).
- Logs do painel por tenant: cada linha emitida no escopo de um tenant leva `tenant`, `/_rors/api/logs?tenant=<id>` e a seção Logs de `/_rors?tenant=<id>` mostram só as dele, e o `logs_tail` do MCP ganha o argumento `tenant` (ADR 0423).
- Chave `user` nas regras de `[[security.rate_limit.rules]]`: limita cada usuário logado (`Session::subject`, só como hash), conferida na camada `Session`; sem alguém logado, a regra não se aplica (ADR 0422).
- Regra `alter_column_type` (`Lint::AlterColumnType`) no `rors db lint`: aviso para `ALTER COLUMN .. TYPE` (e `SET DATA TYPE`) escrito à mão sobre uma tabela existente, que em geral reescreve a tabela travada no PostgreSQL, com o expand/contract como correção (ADR 0421).
- Regra `set_not_null` (`Lint::SetNotNull`) no `rors db lint`: aviso para `ALTER TABLE .. SET NOT NULL` escrito à mão sobre uma tabela existente, que trava a tabela no PostgreSQL, com a sequência `CHECK .. NOT VALID` + `VALIDATE CONSTRAINT` como correção (ADR 0420).
- Chave `tenant` nas regras de `[[security.rate_limit.rules]]`: limita cada tenant resolvido pelo `ResolveTenant` do app, conferida na camada `Tenant` antes da action; sem tenant, a regra não se aplica, e uma regra com `tenant` num app sem `.tenant::<T>()` impede o boot com `RORS-SEC-004` (ADR 0419).
- `campo:uuid` nos geradores de dados (`migration`, `model`, `resource`, `scaffold`) e no `rors g api`: o campo `rors::record::Uuid`, a coluna `t.uuid(..)`, um UUID fixo nos testes gerados e `Uuid::now_v7()` na factory (ADR 0418).
- `rors::record::Uuid`, tipo de campo dos Records para colunas `t.uuid(..)` (`UUID` no PostgreSQL, 16 bytes no SQLite), com `Uuid::now_v7()`, a forma canônica no texto e no JSON, o parâmetro conferido no `sql!`, `format: "uuid"` nos contratos e o lint do `dual_write` (ADR 0417).
- `security.authz.reads_by_id` (`warn`, o padrão, ou `deny`): com `deny`, as leituras por `{id}` sem `Load`, `authorize!` nem `skip_authz` fazem o `rors check authz` falhar com `RORS-SEC-022`, e o `rors verify` também, no CI (ADR 0416).
- `rors generate rename_column .. --phase switch` (e `phase: "switch"` no MCP): a fase 3 da renomeação. O campo passa a ter o nome da coluna nova, no Record e nos Changesets dele, e o `dual_write` se inverte para a coluna antiga seguir gravada durante a troca blue/green (ADR 0415).
- `kind: "rename_column"` na ferramenta `generate` do MCP (`name`, `field` e `column`) e a receita "Renomear uma coluna sem janela" no `AGENTS.md` gerado (ADR 0414).
- `rors generate rename_column <Record> <campo> <coluna_nova>`: as fases "expand" e "migrate" de uma renomeação sem janela. Gera a coluna nova anulável, o `dual_write` no Record e a migration de dados que copia os valores em lotes com `rors db data` (ADR 0413).
- `rors generate resource .. --tenant` (e `tenant: true` no MCP): o Record de uma organização e as cinco actions JSON com login e a organização do subdomínio (`require_organization()?`, `404` sem ela), e o teste HTTP com duas organizações (ADR 0411).
- Painel `/_rors`: cada requisição recente traz o tenant em que rodou (campo `tenant` em `/_rors/api/requests` e coluna Tenant na página), e `?tenant=<id>` filtra as requisições junto com os jobs. A marca só existe com o painel ligado (ADR 0410).
- `#[action(.., decompress = true|false)]`: troca o `web.request_decompression` só na action, para descomprimir o gzip só numa importação em lote ou para receber o corpo comprimido com a chave ligada; `"decompress"` no `rors routes --json` (ADR 0409).
- `web.request_decompression` (padrão `false`): o corpo com `Content-Encoding: gzip` chega descomprimido à idempotência, à sessão e à action. O `body_limit` da action (ou os 2 MiB) vale também para o tamanho descomprimido, com `413` acima dele (proteção contra *decompression bomb*). Outra codificação é `415` e um gzip corrompido é `400` (ADR 0408).
- `#[action(.., compress = false)]`: as respostas da action, inclusive as de erro, saem sem gzip e sem `Vary: Accept-Encoding`, mesmo com `web.compression`; `"compress": false` no `rors routes --json` (ADR 0406).
- `rors generate model .. --tenant` (e `tenant: true` no MCP): o Record de uma organização do `rors generate tenant`, com `organization_id` (FK e índice), `#[record(tenant = "organization_id")]`, o changeset sem a coluna, cada `:uniq` único dentro da organização e o teste gravando no escopo do tenant. O `rors generate tenant` passa a exportar `NewOrganization` (ADR 0405).
- `rors generate tenant` (e `kind: "tenant"` no MCP), depois do `auth`: as tabelas `organizations` e `memberships`, `create_organization`, `add_member`, `remove_member`, o resolvedor `OrganizationTenant` pelo subdomínio (só membros entram; os demais recebem `404`), `GET /organization` e o teste (ADR 0404).
- `rors::tenant_subdomain(ctx, parts)`: o subdomínio do tenant debaixo do domínio de `app.url`, para o `ResolveTenant` (um rótulo DNS só, em minúsculas, lido do `Host` e nunca do `X-Forwarded-Host`). Com `app.url` vazia ou com um IP, `500` com o novo `RORS-WEB-013` (ADR 0403).
- `rors check tenant [--json]`, que repassa ao binário do app, e a etapa `tenant` no `rors verify`: Records com tenant sem `.tenant::<T>()` são aviso `RORS-DB-046`, também no CI; `[verify] skip` aceita `tenant` (ADR 0402).
- Painel `/_rors`: `?tenant=<id>` mostra na seção de jobs, e em `/_rors/api/jobs`, só as filas e os falhos de um tenant; na tabela de falhos, o tenant vira link para esse filtro (ADR 0401).
- `<app> jobs status --tenant <id> [--json]`: a contagem por fila só dos jobs de um tenant. A porta `JobsAdmin` ganha `status_for_tenant`, com um padrão que recusa (ADR 0400).
- `<app> jobs retry --tenant <id>`: devolve à fila todos os jobs falhos de um tenant e diz quantos. A porta `JobsAdmin` ganha `retry_tenant`, com um padrão que recusa (ADR 0399).
- `<app> jobs failed --tenant <id> [--json]`: só os jobs falhos de um tenant. A porta `JobsAdmin` ganha `failed_for_tenant`, com um padrão que recusa (ADR 0398).
- `<app> jobs discard --tenant <id>`: apaga todos os jobs de um tenant removido e diz quantos; o `--tenant` só vale nessa forma. A porta `JobsAdmin` ganha `discard_tenant`, com um padrão que recusa (ADR 0397).
- `rors::jobs::discard_tenant_jobs(tenant, exec)`: apaga da fila todos os jobs de um tenant removido (pendentes, agendados, falhos e o que está rodando, que não volta), na transação do chamador. Sem a coluna `tenant_id`, é `RORS-JOB-011` (ADR 0396).
- O `db lint` avisa quando um índice único de um Record com tenant não inclui a coluna do tenant (`tenant_global_unique_index`): o valor ficaria único entre todos os tenants, e o erro de unicidade revelaria a um tenant que outro já o usa (ADR 0395).
- O `db lint` avisa quando a coluna do tenant de um Record aceita `NULL` (`tenant_column_nullable`): uma linha sem tenant não aparece para nenhum tenant (ADR 0394).
- O `db lint` confere a coluna do tenant de cada Record com `#[record(tenant = "..")]`: sem a coluna nas migrations, é erro `tenant_column_missing`; sem um índice que comece por ela, é aviso `tenant_column_without_index`, com a migration que corrige (ADR 0393).
- O tenant nos jobs falhos: o `<app> jobs failed` mostra `tenant N` e o campo `tenant` no `--json` nos jobs gravados com tenant, e o painel `/_rors` ganha a coluna Tenant quando algum job a tem. Sem a coluna `tenant_id` na `rors_jobs`, a listagem é a de antes (ADR 0392).
- `<app> check tenant [--json]`: lista os Records com `#[record(tenant = "..")]` (nome, tabela e coluna) e o resolvedor de `.tenant::<T>()`; Records com tenant sem resolvedor são aviso `RORS-DB-046`, com saída `0`. O `explain model --json` traz a coluna no campo `tenant` (ADR 0391).
- O tenant nos jobs: com a coluna de `rors::jobs::add_job_tenant(m)`, o job enfileirado (ou o evento publicado) dentro de `with_tenant`, como numa requisição com tenant, grava o tenant, e o worker o executa no mesmo escopo; a unicidade (`unique_for`) passa a ser por tenant. Sem a coluna, enfileirar dentro de um escopo de tenant é `RORS-JOB-010` (ADR 0390).
- O tenant da requisição: o app implementa `ResolveTenant` (subdomínio, cabeçalho ou usuário da sessão) e o liga com `.tenant::<T>()`; a action roda no escopo de `rors::record::tenant::with_tenant` com o id devolvido, `Ok(None)` a deixa sem escopo e um erro vira a resposta. O escopo passa a viver em `rors_core::tenant`, reexportado sem mudança em `rors::record::tenant` (ADR 0389).
- Compressão gzip das respostas (`web.compression`, padrão `true`): respostas `200` de texto (HTML, JSON, XML, JavaScript, SVG) de 1 KiB a 8 MiB saem em gzip quando o `Accept-Encoding` aceita, com `Vary: Accept-Encoding` e o mesmo `ETag` do corpo sem compressão. Stream, SSE, `HEAD` e `Cache-Control: no-transform` passam intactos (ADR 0388).
- Multi-tenant por linha: `#[record(tenant = "account_id")]` filtra toda consulta e escrita pelo tenant de `rors::record::tenant::with_tenant(id, ..)`, inclusive joins, `with`, navegação, escritas em massa e `upsert`; a inclusão preenche a coluna. Fora do escopo é `RORS-DB-044`, e outro tenant numa escrita é `RORS-DB-045`; `tenant::across_tenants(..)` atravessa os tenants (ADR 0387).
- Tokens de API restritos a actions (`rors g api-tokens`): `"actions": ["api.v1.products.index"]` em `POST /api_tokens` (até 50 nomes de rota) e `ApiAccess::action("..")`, que o `rors g api` passa a gerar em toda action com token; um token restrito é `403` numa action fora da lista ou que não declara o nome (ADR 0386). Projetos que já rodaram o `api-tokens` precisam do `api_scopes.rs` novo e da coluna `actions` antes de gerar novas APIs.
- Os eventos de autorização (alvo `rors.policy`: a negação do `authorize!` e o permitido e o negado das actions `sensitive`) ganham o campo `actor`, o `subject` da sessão (vazio sem login), o mesmo ator da auditoria de Records (ADR 0385).
- O `check authz` lista as actions `sensitive` (bloco "Sensíveis" e campo `sensitive` do JSON, sem mudar o código de saída), e o `rors routes --json` traz `"sensitive": true` nelas (ADR 0384).
- `#[action(.., sensitive)]`: cada `authorize!(..)?;` da action registra também a decisão que permite (alvo `rors.policy`, "acesso permitido a uma ação sensível", com `policy`, `action`, `decision` e `reason`), e a negação ganha o campo `action`. A action sensível sem `authorize!` ou com `skip_authz` é erro de compilação (ADR 0383).
- `set_role_permissions(papel, &[Perm], &mut tx)` no `accounts/rbac.rs` gerado pelo `rors g rbac`: troca as permissões de um papel sem recriá-lo, valendo na próxima requisição para todas as contas com o papel (ADR 0382). A reexportação da fatia sai no formato do rustfmt.
- `revoke_role(conta, papel, exec)` no `accounts/rbac.rs` gerado pelo `rors g rbac`: tira o papel da conta e devolve `false` se ela não o tinha. As permissões continuam lidas sem cache, então a revogação vale na próxima requisição (ADR 0381); projetos que já rodaram o gerador podem copiar a função de um projeto novo.
- `rors generate rbac` (e `kind: "rbac"` no MCP), depois do `auth`: o enum `Perm`, as tabelas `roles`, `role_permissions` e `user_roles`, `create_role`, `assign_role`, `permissions_of(conta, &db)` (numa consulta só) e `GET /permissions` com as chaves da conta logada, mais o teste (ADR 0380).
- `#[derive(Permission)]` e `rors::policy::{Permission, Permissions}` (no prelude): o enum das permissões do RBAC com a chave estável em `#[perm("recurso.acao")]`, conferida na compilação (obrigatória, formato e sem repetir), e o conjunto `Permissions::from_keys(..)`, que ignora com aviso as chaves desconhecidas; `authorize!(perms.require(Perm::OrdersRefund))?;` nega com a chave como motivo no log (ADR 0379).
- A referência a um Record com dono no código do `scaffold --owner` e da `api` com dono é lida pelo escopo do alvo: apontar para o registro de outro usuário responde `404`, e não mais `403`; os geradores acrescentam a `<Alvo>Policy` que faltar (ADR 0378).
- O `rors g scaffold --owner` gera a `<Record>Policy` com o `scope` do dono, e as páginas e a API com dono leem por ela: o registro de outro usuário responde `404`, como um id que não existe, e não mais `403`; a `api` sobre um `scaffold --owner` anterior acrescenta a `<Record>Policy` que faltar (ADR 0377).
- `rors check authz` avisa das leituras (`GET`) com `{id}` sem `Load`, `authorize!` nem `skip_authz` (`reads_unchecked` e `reads_scoped` no `--json`), sem mudar o resultado; `Authz::Scoped` (`"scoped"` no `routes --json`) marca a action com `Load` e sem `authorize!`, que numa action de comando continua sem autorização (ADR 0376).
- O `#[action]` recusa na compilação um parâmetro `Load<R, P>` numa rota sem o segmento `{id}`, com a mensagem apontando o tipo (ADR 0375).
- Extrator `rors::policy::Load<R, P>` (no prelude dos apps com banco): `pub async fn show(post: Load<Post, PostPolicy>)` exige o login do `Subject` da policy, lê o `{id}` da rota e busca pelo `scope`, com `404` (`RORS-DB-012`) igual para o registro fora do escopo e o inexistente (ADR 0374).
- `rors::policy::Policy<R>` (no prelude), com `type Subject` e `scope`: `Post::query().scoped::<PostPolicy>(&user)` soma o filtro do que o usuário pode ver a todo `WHERE` da consulta, inclusive `update_all_rows` e `delete_all_rows`, e `QueryOf::find(id, &db)` devolve o registro fora do escopo como o `404` de um id que não existe (ADR 0373).
- `rors db lint` avisa sobre consultas `sql!` que ainda citam uma coluna marcada com `deprecated_column` (`sql_reads_deprecated_column`), antes da migration que a apaga (ADR 0370).
- `#[record(deprecated_column = "coluna")]` para a fase "switch" do expand/contract: a macro recusa marcar um campo do Record, e o `rors db lint` acusa a coluna marcada que é NOT NULL sem padrão (`deprecated_column_required`) ou que nenhuma migration criou (`deprecated_column_unknown`) (ADR 0369).
- `rors db lint` confere o tipo da coluna nova de um `dual_write`: família diferente do campo é erro (`dual_write_column_type`), um `i64` numa coluna `integer` é aviso (ADR 0368).
- `rors generate magic-link` (e `kind: "magic_link"` no MCP): login por link enviado ao e-mail na fatia `accounts`, com o token de uso único de 15 minutos no fragmento, só o hash no banco, a mesma resposta exista ou não a conta, limites por IP, testes e, com as páginas do `auth`, a página `accounts/MagicLink` (ADR 0367).
- `hook.first_delivery_in(&mut tx, &id)` (`rors::webhook::WebhookTxExt`, no prelude): o id da entrega de webhook gravado na transação do efeito, que só fica lembrado com o commit (ADR 0366).
- Tipo `json` nos geradores (`rors g model/resource/migration … specs:json`): campo `rors::record::Json<serde_json::Value>`; o `rors g api` aceita o campo de um Record existente, e o `Json<T>` do Record ganha o contrato TypeScript e o JSON Schema do valor de dentro (ADR 0365).
- `StreamBody::attachment(nome)`: o corpo em fluxo baixa como arquivo, com o `Content-Disposition` e a limpeza do nome do `Download` (ADR 0364).
- `StreamBody`: resposta com o corpo gerado aos poucos, de um `Stream`, de um canal (`StreamBody::channel`, que só termina bem com `finish()`) ou em NDJSON (`StreamBody::ndjson`); um erro no meio corta a conexão sem o fim do corpo, e o cliente percebe a resposta incompleta ([ADR 0363](docs/decisoes/0363-corpo-em-fluxo.md)).
- `Webhook::first_delivery(&id)`: reconhece a nova tentativa de quem envia pelo id do evento, lembrado por `webhooks.<nome>.remember` (padrão `72h`), em memória (`web.webhook_deliveries = "memory"`, padrão) ou na tabela `rors_webhook_deliveries` (`"database"`, com `rors::webhook::create_webhook_deliveries_table`); a falha do armazenamento é `503 RORS-WEB-012` ([ADR 0362](docs/decisoes/0362-entregas-de-webhook-repetidas.md)).
- Webhooks recebidos: o extrator `Webhook<S>` confere a assinatura HMAC-SHA256 (`t=<segundos>,v1=<hex>`, comparação em tempo constante) e o horário (`tolerance`) antes da action, com `401 RORS-WEB-010`; cada fonte é `[webhooks.<nome>]`, com o segredo por `RORS__WEBHOOKS__<NOME>__SECRET`, e o boot recusa a fonte sem configuração (`RORS-WEB-011`). `rors::webhook::sign` monta o cabeçalho para testes. Dependência `hmac`, que já vinha pelo `hkdf` ([ADR 0361](docs/decisoes/0361-webhooks-recebidos-assinados.md)).
- SSE tipado: `SseEvent<T>` (o `data` em JSON, com `id`, nome e `retry`) e a resposta `EventStream`, com keep-alive de 15 s e `EventStream::channel` para enviar de outra tarefa sem crate de stream no app; um evento que o protocolo não carrega encerra o fluxo sem pânico. Dependência `futures-core`, que já vinha pelo axum ([ADR 0360](docs/decisoes/0360-eventos-sse-tipados.md)).
- `rors::record::Json<T>`: campo de Record para colunas `json` (`JSONB` no PostgreSQL, `TEXT` no SQLite), convertido com `serde`; um valor que o JSON não representa recusa a consulta antes do banco. Ativa a feature `json` do `sqlx` no `rors-record`, sem crate nova ([ADR 0359](docs/decisoes/0359-coluna-json-no-record.md)).
- `[frontend.budget] measure = "gzip"`: os orçamentos por página medem o tamanho em gzip, perto do que a rede transfere; o padrão continua `raw`. Dependência nova `flate2` (backend em Rust puro), só no binário `rors` ([ADR 0358](docs/decisoes/0358-orcamento-medido-em-gzip.md)).
- O `jobs.json` do `rors g monitoring --grafana` mostra os eventos publicados por segundo e as entregas e falhas por assinante ([ADR 0357](docs/decisoes/0357-eventos-no-dashboard-de-jobs.md)).
- O `/metrics` publica os eventos de domínio deste processo: `rors_events_emitted_total{event}`, `rors_events_delivered_total{event,subscriber}` e `rors_events_failed_total{event,subscriber}` ([ADR 0356](docs/decisoes/0356-metricas-dos-eventos-de-dominio.md)).
- `[frontend.budget] page_css`: o mesmo orçamento por página para o CSS, conferido na etapa `budget` do `rors build` ([ADR 0355](docs/decisoes/0355-orcamento-de-css-por-pagina.md)).
- `[frontend.budget] page_js = "150KB"`: o `rors build` soma, pelo manifest do Vite, o JavaScript que cada página carrega ao abrir e falha com `RORS-VIEW-006` se uma passar do orçamento ([ADR 0354](docs/decisoes/0354-orcamento-de-javascript-por-pagina.md)).
- O `upsert` de um Record `audited` grava uma linha `create` ou `update` na trilha, conforme incluiu ou alterou a linha ([ADR 0353](docs/decisoes/0353-auditoria-do-upsert.md)).
- O ator da auditoria de Records vem da sessão: sem `audit::with_actor`, quem está logado (`Session::login`) assina a mudança; o ator e a coluna `actor` passam a aceitar 256 bytes, o limite do `subject` ([ADR 0352](docs/decisoes/0352-ator-da-auditoria-pela-sessao.md)).
- `rors db lint` acusa como erro (`dual_write_column_missing`) um `dual_write` cuja coluna nova nenhuma migration cria, também no `rors verify` e no `rors build` ([ADR 0351](docs/decisoes/0351-lint-do-dual-write.md)).
- `#[record(dual_write(campo = "coluna_nova"))]`: toda escrita do campo (`create`, `update`, `insert_all`, `update_all`, `upsert`) grava o mesmo valor na coluna nova, a fase "expand" de um expand/contract ([ADR 0350](docs/decisoes/0350-dual-write-no-expand-contract.md)).
- Auditoria das operações em massa: num Record com `#[record(audited)]`, `insert_all`, `update_all`, `delete_all` e `hard_delete_all` gravam uma linha da trilha por linha tocada (as chaves vêm do `RETURNING`), e `create_nested` e `update_nested` gravam a linha do Record de fora ([ADR 0349](docs/decisoes/0349-auditoria-das-operacoes-em-massa.md)).
- Auditoria de Records: `#[record(audited)]` grava em `rors_audits` (criada por `rors::record::create_audits_table(m)`), na mesma transação, a ação, as colunas gravadas e o ator de `audit::with_actor` em cada `create`, `update`, `delete`, `hard_delete` e `restore`; `audit::trail` lê a trilha. Novos códigos `RORS-DB-042` e `RORS-DB-043` ([ADR 0348](docs/decisoes/0348-auditoria-de-records.md)).
- `#[subscriber(queue = "…")]` escolhe a fila das entregas de um assinante de eventos (padrão `default`), e o aviso do worker sobre filas fora de `jobs.queues` lista os assinantes ([ADR 0347](docs/decisoes/0347-fila-por-assinante.md)).
- Eventos de domínio com outbox: um tipo com `impl rors::jobs::Event`, assinantes com `#[subscriber]` e `rors::jobs::emit(&evento, &mut tx)`, que grava uma entrega `rors.DeliverEvent` por assinante na mesma transação; o boot recusa dois assinantes com o mesmo nome (`RORS-JOB-009`) ([ADR 0346](docs/decisoes/0346-eventos-de-dominio-pela-fila-de-jobs.md)).
- `select` no segundo join: `Post::query().join(posts::author).join(posts::tags).select((posts::title, authors::name, tags::name))` lê só as colunas pedidas das três tabelas, com `all`, `first` e `paginate` ([ADR 0345](docs/decisoes/0345-select-no-segundo-join.md)).
- `paginate` no segundo join: `Post::query().join(posts::author).join(posts::tags).paginate(page, per_page, &db)` devolve os trios da página e o total, com as regras do `paginate` do join simples ([ADR 0344](docs/decisoes/0344-paginate-no-segundo-join.md)).
- Segundo join na mesma consulta: `Post::query().join(posts::author).join(posts::tags)` devolve trios `(Post, Author, Tag)` (`Joined2`), com `filter` e `order` nas três tabelas (`OnSecond` marca o lado do segundo join), `limit`, `offset`, `all`, `first` e `count` ([ADR 0343](docs/decisoes/0343-segundo-join.md)).

### Alterado

- O `rors db lint` aceita o `drop_column` de uma coluna marcada com `#[record(deprecated_column = "..")]`: é o contract do expand/contract. O achado continua na lista, com o Record no motivo; o `m.allow(..)` da migration vence (ADR 0412).
- `link` e `unlink` da `many_to_many` conferem o tenant dos dois lados quando o Record tem `#[record(tenant = "..")]`. Antes, gravavam ou apagavam a linha da junção sem olhar o escopo. O lado de outro tenant é `404` (`RORS-DB-012`), como um id que não existe, e sem escopo é `RORS-DB-044` (ADR 0407).
- O `CspNonce` guarda o nonce no próprio valor, sem `Arc`, e passa a ser `Copy`: uma alocação a menos por requisição; o teto do teste de fumaça do `rors-bench` cai para 33 ([ADR 0372](docs/decisoes/0372-nonce-da-csp-sem-alocacao.md)).
- O limitador de taxa monta a chave da regra na pilha, sem alocar em toda requisição; o teto de alocações do teste de fumaça do `rors-bench` cai de 35 para 34, agora com o limitador ligado ([ADR 0371](docs/decisoes/0371-chave-do-limitador-na-pilha.md)).

### Corrigido

- O worker de jobs não deixa mais um job preso como "em execução" até `jobs.lock_timeout` quando o desligamento chega no instante em que a reserva do job volta do banco: a reserva não é mais cancelada pelo desligamento, e o worker devolve à fila, ao parar, todo job que ainda esteja reservado por ele, não só quando `jobs.shutdown_timeout` estoura.

## [0.6.0] - 2026-12-11

### Adicionado

- `Download::file` leva o `Last-Modified` com a data de modificação do arquivo, e `Download::revalidate()` troca o `Cache-Control: no-store` por `private, no-cache`: o navegador guarda a cópia e recebe `304` sem corpo enquanto o arquivo não muda; o padrão continua `no-store` ([ADR 0342](docs/decisoes/0342-last-modified-no-download.md)).
- No PostgreSQL, cada lote de `rors db data` espera por um lock no máximo `database.migration_lock_timeout` (padrão `10s`), contado depois da trava da linha de progresso; passado o prazo, só o lote é desfeito com `RORS-DB-041` e a próxima execução retoma do mesmo cursor; `DataMigrator::with_lock_timeout` troca o prazo ([ADR 0341](docs/decisoes/0341-lock-timeout-nas-migrations-de-dados.md)).
- `Authenticated::sign_in_required`: o tipo de identidade escolhe a resposta do `Current<T>` sem login (padrão: o `401` de sempre), e o `rors g auth`, num projeto com idiomas, responde no idioma da requisição com a chave `accounts-sign-in-required` do `accounts.ftl` ([ADR 0340](docs/decisoes/0340-login-obrigatorio-no-idioma-da-requisicao.md)).
- `database.migration_lock_timeout` (padrão `10s`, até `10m`; `0s` desliga): no PostgreSQL, cada migration roda com `SET LOCAL lock_timeout` e, se outra transação segura a tabela além do prazo, é desfeita com `RORS-DB-040` em vez de parar o app na fila do lock; `Migrator::with_lock_timeout` troca o prazo ([ADR 0339](docs/decisoes/0339-lock-timeout-nas-migrations.md)).
- `rors deploy k8s --eject kustomize`: o `Job` da migração sai com `activeDeadlineSeconds` (padrão 10 minutos), trocado por `--migrate-timeout 30m` (de 1m a 24h); uma migração travada num lock termina como falha em vez de segurar o deploy ([ADR 0338](docs/decisoes/0338-prazo-do-job-da-migracao.md)).
- OpenAPI: um campo da query ou do filtro com `#[contract(deprecated)]` vira um parâmetro com `deprecated: true`, e a página `/api/docs` marca "depreciado" ao lado dos parâmetros e dos campos de esquema depreciados ([ADR 0337](docs/decisoes/0337-parametros-depreciados-no-openapi.md)).
- `#[contract(deprecated)]` e `#[contract(deprecated = "Use `price_cents`.")]` num campo de `#[derive(Contract)]`: `@deprecated` no JSDoc do `contracts.ts` e `deprecated: true` no JSON Schema e no OpenAPI, sem contar como quebra no `rors contracts` ([ADR 0336](docs/decisoes/0336-campos-depreciados-nos-contratos.md)).
- `api-client.ts`: a função de uma rota depreciada (no `#[action]` ou por `[[web.deprecations]]`) leva `/** @deprecated Depreciada desde …; sai em …. Veja … */`, e o editor risca a chamada ([ADR 0335](docs/decisoes/0335-deprecated-no-api-client.md)).
- `#[action(.., deprecated = "AAAA-MM-DD", sunset = "AAAA-MM-DD", deprecation_link = "https://…")]`: a rota da action responde com `Deprecation`, `Sunset` e `Link: rel="deprecation"`, inclusive nos erros, e sai depreciada no OpenAPI, no `rors routes` e no painel; as datas e o link são conferidos na compilação, e a action vence a regra de prefixo de `[[web.deprecations]]` ([ADR 0334](docs/decisoes/0334-depreciacao-por-action.md)).
- `rors g api`: o `delete` gerado também confere o `If-Match`: com a etiqueta de outra versão é `412` (`RORS-WEB-412`) e o registro fica; sem o cabeçalho, apaga como antes ([ADR 0333](docs/decisoes/0333-if-match-no-delete-do-generate-api.md)).
- `rors g api`: o `update` gerado aceita `If-Match` com o `ETag` do `show` e responde `412` (`RORS-WEB-412`) a uma etiqueta de outra versão; a resposta leva o `ETag` novo. Sem o cabeçalho, grava como antes; com dono, a policy vem antes da conferência. O teste gerado cobre o `412` e o sucesso ([ADR 0332](docs/decisoes/0332-if-match-no-generate-api.md)).

### Incompatível

- `ActionDef` e `RouteInfo` ganharam o campo `sensitive` ([ADR 0384](docs/decisoes/0384-acoes-sensiveis-no-check-authz.md)); quem monta um deles campo a campo precisa acrescentar `sensitive: false` (o `#[action]` já o preenche).
- No PostgreSQL, um lote de migration de dados que espera mais de 10 segundos por um lock agora é desfeito com `RORS-DB-041`; para o comportamento anterior, `database.migration_lock_timeout = "0s"` ([ADR 0341](docs/decisoes/0341-lock-timeout-nas-migrations-de-dados.md)).
- No PostgreSQL, uma migration que espera mais de 10 segundos por um lock de tabela agora é desfeita com `RORS-DB-040`; para o comportamento anterior, `database.migration_lock_timeout = "0s"` ([ADR 0339](docs/decisoes/0339-lock-timeout-nas-migrations.md)).
- Um `#[contract(...)]` num campo de `#[derive(Contract)]`, antes ignorado, agora só aceita `deprecated`; outra opção é erro de compilação ([ADR 0336](docs/decisoes/0336-campos-depreciados-nos-contratos.md)).
- `ActionDef` ganhou o campo `deprecated` ([ADR 0334](docs/decisoes/0334-depreciacao-por-action.md)), preenchido pelo `#[action]`, e `rors_contract::client::ClientOp` o campo `deprecated` ([ADR 0335](docs/decisoes/0335-deprecated-no-api-client.md)); quem monta um deles campo a campo precisa acrescentar `deprecated: None`.

## [0.5.0] - 2026-12-11

### Adicionado

- Extrator `rors::IfUnmodifiedSince`: `if_unmodified_since.check(&last_modified)?` dá `412` com `RORS-WEB-412` se o recurso mudou depois da data do cliente; com `If-Match` ou data inválida, o cabeçalho é ignorado (RFC 9110 §13.1.4). O `categories.update` do `hello` confere os dois ([ADR 0331](docs/decisoes/0331-if-unmodified-since.md)).
- `rors::LastModified` põe o `Last-Modified` na resposta (`from_unix_secs`, `from_unix_micros`, `from_system_time`), e o `GET` com `If-Modified-Since` igual ou mais novo recebe `304` sem corpo, mesmo com `web.etag = false`; com `If-None-Match`, vale só a etiqueta. As três formas de data HTTP da RFC 9110 são aceitas ([ADR 0330](docs/decisoes/0330-last-modified.md)).
- O painel `/_rors` marca as rotas de um prefixo de `[[web.deprecations]]` com as datas da regra, no HTML e no campo `deprecated` do `/_rors/api/routes` ([ADR 0329](docs/decisoes/0329-depreciacao-no-painel.md)).
- O `rors routes` avisa as rotas de um prefixo de `[[web.deprecations]]` com as datas da regra (`⚠ depreciada desde …, sai em …`), e o `--json` (e o `routes_list` do MCP) traz o campo `deprecated`; `App::route_infos()` devolve as rotas já marcadas ([ADR 0328](docs/decisoes/0328-depreciacao-no-rors-routes.md)).
- O `rors-proxy status` mostra os túneis WebSocket abertos de cada app, na coluna `TÚNEIS` e no campo `tunnels` do `--json`; um proxy anterior, sem o campo, aparece com `0` ([ADR 0327](docs/decisoes/0327-tuneis-no-status-do-proxy.md)).
- O `rors-proxy` repassa WebSocket: um `GET` com `Upgrade: websocket` vira um túnel com o upstream depois do `101`, contando nos limites de conexões e fechado pelo `server.idle_timeout`, no desligamento ou quando uma ponta fecha. Antes, o `Upgrade` era removido. Outros `Upgrade` continuam removidos, e um `101` para outro protocolo vira `502` ([ADR 0325](docs/decisoes/0325-websocket-no-rors-proxy.md)).
- O `preflight` do `rors deploy onprem` confere, com um pacote ligado à glibc, se o servidor a tem (`getconf GNU_LIBC_VERSION`), e para antes do envio num servidor musl (Alpine), sugerindo a plataforma `*-linux-musl` ([ADR 0324](docs/decisoes/0324-glibc-no-preflight.md)).
- `rors deploy k8s --gateway [namespace/]nome:listener` prende o `HTTPRoute` a um listener do Gateway pelo `sectionName` ([ADR 0323](docs/decisoes/0323-listener-do-gateway.md)).
- O dashboard Banco do `rors g monitoring --grafana` ganha a variável `slice` da Visão geral, que filtra os painéis de N+1 por rota e por fatia ([ADR 0322](docs/decisoes/0322-variavel-de-fatia-no-banco.md)).
- A memória do `--web-resources`, do `--worker-resources` e do `--migrate-resources` aceita os sufixos `Ki`, `Ti`, `k`, `M`, `G` e `T` do Kubernetes, além de `Mi` e `Gi`, de 1Mi a 1024Gi contados em bytes ([ADR 0321](docs/decisoes/0321-unidades-de-memoria-no-k8s.md)).
- Os eventos `servidor iniciado` e `processo iniciado` de um binário do `rors build` com mudanças não commitadas ganham o campo `dirty=true`, também no formato `pretty` ([ADR 0320](docs/decisoes/0320-build-com-mudancas-no-inicio.md)).
- O `rors check crypto` e o `rors check security` leem as crates de padrões de `members` com `*` em qualquer nível (`crates/*/*`, `plugins/*/impl/*`), até 4 `*`, sem `**` nem glob parcial e sem seguir links simbólicos ([ADR 0319](docs/decisoes/0319-globs-de-varios-niveis-no-workspace.md)).
- `rors g page <fatia>/<Pagina> --nav` (e `nav: true` no MCP) põe a página no menu do `AppLayout`, acima da marca `// rors:nav` de `web/src/layouts/nav.ts`; sem o arquivo ou sem a marca, recusa sem gravar nada ([ADR 0317](docs/decisoes/0317-pagina-no-menu.md)).
- O preset `fullstack` ganha o menu `web/src/layouts/nav.ts`, que os dois `AppLayout` mostram, e o `rors g scaffold` acrescenta nele o link da lista do recurso, acima da marca `// rors:nav`; sem a marca, o scaffold não mexe no menu ([ADR 0316](docs/decisoes/0316-menu-de-navegacao-do-scaffold.md)).
- O `--worker-replicas` do `rors deploy k8s --keda` é repetível: `--worker-replicas lote:1-100` troca os limites só do `ScaledObject` do grupo `lote`, e o valor sem prefixo continua valendo para os outros ([ADR 0315](docs/decisoes/0315-replicas-por-grupo-de-worker.md)).
- O `--worker-resources` do `rors deploy k8s` é repetível: `--worker-resources lote:cpu=2,memory=2Gi,memory-limit=4Gi` troca os recursos só do grupo `lote` do `--worker`, e o valor sem prefixo continua valendo para os outros ([ADR 0314](docs/decisoes/0314-recursos-por-grupo-de-worker.md)).
- A pausa `manual` no `--canary-steps` (`10:5m,50:manual`) gera `pause: {}`: o canary espera, sem prazo, o `kubectl argo rollouts promote`, com a análise dos SLOs rodando ao fundo ([ADR 0312](docs/decisoes/0312-pausa-manual-no-canary.md)).
- `rors deploy k8s --eject kustomize --migrate-resources cpu=1,memory=2Gi,memory-limit=4Gi` troca os recursos do `Job` da migração, para uma migração que move mais dados que uma requisição do web; sem a opção, o `Job` segue o web ([ADR 0311](docs/decisoes/0311-recursos-proprios-da-migracao.md)).
- O `rors g api` gera `?fields=id,name` na lista (`fields: Option<Fields>` no `ListParams`) e no `show` (extrator `Fields`), também na versão com dono; `Fields` passa a ser campo de uma struct de query com `deny_unknown_fields`, como o `Sorting` ([ADR 0309](docs/decisoes/0309-campos-esparsos-no-generate-api.md)).
- O `Dockerfile` gerado declara `ARG RORS_BUILD_DIRTY`, e o `rors build --docker` passa `--build-arg RORS_BUILD_DIRTY=1` com mudanças não commitadas: a imagem leva a marca `dirty` ao `/metrics` e aos logs, como o binário do `rors build` ([ADR 0308](docs/decisoes/0308-build-com-mudancas-na-imagem.md)).
- `rors deploy k8s --eject kustomize --rollouts --canary-steps 10:5m,25:10m,50:10m` troca os passos do canary do Argo Rollouts (padrão `20:5m,50:5m`; pesos crescentes de 1 a 99 e pausas de 1m a 24h) ([ADR 0306](docs/decisoes/0306-passos-do-canary.md)).
- No formato `json`, toda linha de log de um binário do `rors build` com mudanças não commitadas leva `"dirty": true` na raiz, ao lado do `commit`, com a mesma regra do rótulo `dirty` do `rors_build_info` ([ADR 0303](docs/decisoes/0303-build-com-mudancas-nos-logs.md)).
- `rors deploy k8s --eject kustomize --web-resources cpu=250m,memory=256Mi,memory-limit=1Gi` (e `--worker-resources`) troca os recursos do contêiner do web e de cada worker; a chave ausente fica com o padrão (100m, 128Mi e 512Mi), e o pedido de memória acima do limite é recusado antes do `apply` ([ADR 0302](docs/decisoes/0302-recursos-dos-conteineres-no-k8s.md)).
- `rors deploy k8s --eject kustomize --keda --worker-replicas 2-30` troca os limites de réplicas de todos os `ScaledObject` do worker (padrão 1-10; mínimo 1, porque o agendador do cron roda no worker) ([ADR 0301](docs/decisoes/0301-limites-de-replicas-do-worker-no-keda.md)).
- `rors deploy k8s --eject kustomize --web-replicas 3-20` troca os limites de réplicas do web no HPA ou no `ScaledObject` do `--rps` (padrão 2-10; mínimo 2, por causa do `PodDisruptionBudget`) ([ADR 0300](docs/decisoes/0300-limites-de-replicas-do-web-no-k8s.md)).
- Um binário do `rors build` feito com mudanças não commitadas publica `dirty="true"` no `rors_build_info`, ao lado do `commit` ([ADR 0299](docs/decisoes/0299-build-com-mudancas-nas-metricas.md)).
- Os testes de fumaça do `rors deploy onprem` aceitam o status exato e um texto esperado no corpo: `smoke = ["GET /products 200 Lista de produtos", "GET /login 302"]`; um `302` não passa por um `200` ([ADR 0298](docs/decisoes/0298-status-e-texto-nos-testes-de-fumaca.md)).
- `#[derive(Contract)]` aceita lifetimes (`ProductCardRef<'a>` com `&'a str`), que somem no TypeScript e no JSON Schema, e `Cow<'_, T>` tem o tipo de `T` ([ADR 0297](docs/decisoes/0297-lifetimes-nos-contratos.md)).
- `#[serde(flatten)]` num `Option<T>` nos contratos: no TypeScript, todos os campos de `T` ou nenhum (`Draft = { title: string } & (Audit | { [K in keyof Audit]?: never })`); no JSON Schema, um `anyOf` com o esquema de `T` ([ADR 0296](docs/decisoes/0296-flatten-num-option-nos-contratos.md)).
- O `rors contracts` compara as variantes dos enums com dados do `openapi.json` pela etiqueta: uma variante removida, uma variante nova num esquema de resposta e as quebras dos campos dentro de cada variante são recusadas ([ADR 0295](docs/decisoes/0295-quebras-nas-variantes-dos-enums.md)).
- Nos contratos, o `///` de uma variante de enum vira JSDoc acima da linha dela na união e `description` no ramo do `oneOf`; o de um campo de variante, JSDoc inline e `description` da propriedade ([ADR 0294](docs/decisoes/0294-jsdoc-das-variantes-nos-contratos.md)).
- O extrator `rors::LastEventId` lê o `Last-Event-ID` com que o navegador retoma um SSE (até 256 bytes ASCII visíveis; fora disso, `400`), e toda resposta `text/event-stream` sai com `X-Accel-Buffering: no` ([ADR 0293](docs/decisoes/0293-last-event-id-e-sse-sem-buffer.md)).
- A ordem da janela aceita uma tupla de critérios: `order_by((a.desc(), b.asc()))` e `partition_by(..).order((..))` ([ADR 0292](docs/decisoes/0292-tupla-na-ordem-da-janela.md)).
- O `order` depois do `select` também aceita uma tupla de colunas e agregações: `.order((count_star::<Post>().asc(), authors::name.asc()))`, com e sem join ([ADR 0291](docs/decisoes/0291-tupla-na-ordem-depois-do-select.md)).
- `order` aceita uma tupla de dois a quatro critérios, na ordem dela: `.order((products::price.desc(), products::name.asc()))`, também no join com as duas tabelas misturadas ([ADR 0290](docs/decisoes/0290-ordem-por-tupla.md)).
- Join por `has_many(.., through = ..)` no join tipado: `Reader::query().join(readers::books)` dá um par por alvo, cada um uma vez, sem as linhas de junção apagadas por soft delete ([ADR 0289](docs/decisoes/0289-join-por-has-many-through.md)).
- Join por `many_to_many` no join tipado: `Reader::query().join(readers::wishlist)` dá um par por alvo ligado na tabela de junção, cada alvo uma vez, com o `id` do alvo desempatando ([ADR 0288](docs/decisoes/0288-join-por-many-to-many.md)).
- Join por `has_one` no join tipado: `Author::query().join(authors::latest_post)` dá um par por Record, com a linha que a associação escolhe pelo `order` e pelo `scope`, a mesma do `with` e do `join_load` ([ADR 0287](docs/decisoes/0287-join-por-has-one.md)).
- No formato `json` dos logs, o `trace_id` e o `request_id` do span mais interno sobem para a raiz da linha, sem o `-` de quando faltam; os spans continuam com eles ([ADR 0286](docs/decisoes/0286-trace-e-request-id-na-raiz-do-log.md)).
- No formato `json` dos logs, toda linha leva também `service` (`app.name`), `env` e `role` (`serve`, `all`, `worker` ou `scheduler`) na raiz ([ADR 0285](docs/decisoes/0285-servico-ambiente-e-papel-em-todo-evento.md)).
- `rors generate page <fatia>/<Pagina> --defer <prop>` (e `defer` no MCP) gera a página com uma prop adiada de exemplo: a action a calcula só na recarga parcial, o componente a mostra num `<Deferred>` e o teste confere as duas visitas ([ADR 0284](docs/decisoes/0284-prop-adiada-no-generate-page.md)).
- No formato `json` dos logs, toda linha leva `service_version` e `commit` na raiz, com os nomes e valores do `rors_build_info`; um valor ausente fica de fora ([ADR 0283](docs/decisoes/0283-versao-e-commit-em-todo-evento.md)).
- Join por `has_many` no join tipado: `Author::query().join(authors::posts)` dá um par por post, com o `scope` da associação e o `id` da ligada desempatando ([ADR 0282](docs/decisoes/0282-join-por-has-many.md)).
- `Record::exists(id, &db)`, sem ler as colunas e com o soft delete, e `record.preload(associações, &db)` e `rors::record::preload(records, ..)`, que carregam as associações de Records já lidos com o mesmo `With` do `with` ([ADR 0281](docs/decisoes/0281-exists-e-preload.md)).
- `record.reload(&db)` nos Records, que relê a linha pela chave e troca o valor em memória; com soft delete, e com `RORS-DB-012` sem mudar o Record se a linha não existir mais ([ADR 0280](docs/decisoes/0280-reload.md)).
- `and`, `or` e `not` entre condições de `having`, cada combinação entre parênteses, com o limite de profundidade dos filtros (`RORS-DB-017`), também no join ([ADR 0279](docs/decisoes/0279-or-e-not-no-having.md)).
- Ordem por agregação nas projeções, com `agregação.asc()`/`.desc()` no `order` depois do `select`, no join e fora dele; o `order` ali também aceita colunas, na sequência das chamadas ([ADR 0278](docs/decisoes/0278-ordem-por-agregacao.md)).
- `having` no join tipado, com o `Having` de sempre sobre uma agregação de qualquer das duas tabelas, a coluna qualificada pelo lado e o `paginate` que conta só os grupos que passam ([ADR 0277](docs/decisoes/0277-having-no-join.md)).
- `group_by` no join tipado, com agregações (`count_star`, `count`, `sum`, `max`…) sobre colunas das duas tabelas na projeção, a conferência das colunas soltas (`RORS-DB-031`) e o `paginate` que conta os grupos ([ADR 0276](docs/decisoes/0276-group-by-no-join.md)).
- `paginate(page, per_page, &db)` no join tipado e na projeção dele, com o `Paginated` de sempre, o total dos pares filtrados e o tamanho limitado a `MAX_PAGE_SIZE` ([ADR 0275](docs/decisoes/0275-paginate-no-join.md)).
- O join tipado ganha `sum`, `avg`, `min`, `max` e `count_distinct` com uma coluna de qualquer das duas tabelas (`Post::query().join(posts::author).sum(authors::age, &db)`), uma linha por par, com os filtros dos dois lados ([ADR 0274](docs/decisoes/0274-agregacoes-no-join.md)).
- `create_nested` e `update_nested` gravam os changesets aninhados em mais de um nível (autor, posts e as etiquetas de cada post), cada nível com a chave do de cima, na mesma transação; antes, os campos `nested` de um changeset de dentro eram validados, mas não gravados ([ADR 0273](docs/decisoes/0273-gravacao-aninhada-em-niveis.md)).
- `#[derive(Contract)]` aceita tipos genéricos sem limites na definição: `export interface Listing<T>` no `contracts.ts`, `Listing<Stock>` em cada uso e o JSON Schema inline com o esquema dos argumentos ([ADR 0272](docs/decisoes/0272-genericos-nos-contratos.md)).
- `#[derive(Contract)]` aceita `#[serde(flatten)]` numa struct com campos nomeados: a declaração é a interseção dos próprios campos com cada tipo achatado (`{ .. } & Audit`), e o JSON Schema, um `allOf`; num `Option` ou num mapa continua `RORS-CONTRACT-005` ([ADR 0271](docs/decisoes/0271-flatten-nos-contratos.md)).
- `#[derive(Contract)]` aceita enums com dados, na forma padrão do serde e com `tag`, `tag` e `content` ou `untagged`: cada variante vira uma linha de uma união TypeScript, e o JSON Schema é um `oneOf` (`anyOf` no `untagged`) ([ADR 0270](docs/decisoes/0270-enums-com-dados-nos-contratos.md)).
- Props adiadas: `Page::defer(prop)` e `Page::defer_in(grupo, prop)` anunciam a prop em `deferredProps`, fora da primeira resposta, e o cliente a busca numa recarga parcial; o `@rors/react` do projeto gerado reexporta o `<Deferred>` (ADR 0266).
- Extrator `PartialReload`: `wants(pagina, prop)` deixa a action pular o cálculo de uma prop que a recarga parcial do Inertia deixou de fora, e `requested(pagina, prop)` faz a prop preguiçosa, calculada só quando pedida pelo nome (ADR 0265).
- `rors new --preset fullstack` gera `src/shared/layouts.rs` com `SharedProps` (o flash), registrado por `.shared_props(..)` no `src/lib.rs`, e `web/src/layouts/AppLayout.tsx`, o layout de toda página, que mostra o `notice` e o `alert` (ADR 0262).
- Flash: o extrator `Flash` grava `notice` e `alert` na sessão, e o extrator `FlashMessages` os tira dela, uma vez só, para as props compartilhadas da página seguinte (ADR 0261).
- Props compartilhadas do Bridge: `App::builder().shared_props::<T>()` roda um extrator do Axum nas respostas que são `Page` e põe o resultado em `props.shared`, lido no cliente por `useShared<T>()` do `@rors/react` (novo `web/src/rors/shared.ts`); uma página com a prop `shared` dá `RORS-VIEW-005` (ADR 0260).
- `rors g monitoring --grafana`: a Visão geral ganha a variável `slice`, que filtra os painéis HTTP por fatia ([ADR 0256](docs/decisoes/0256-variavel-de-fatia-no-dashboard.md)).
- `rors g monitoring --grafana`: o dashboard Banco ganha os prováveis N+1 por fatia ([ADR 0255](docs/decisoes/0255-n-mais-1-por-fatia.md)).
- `rors g monitoring --grafana`: a Visão geral ganha taxa, fração de `5xx` e p95 por fatia ([ADR 0254](docs/decisoes/0254-paineis-por-fatia.md)).
- `config/slo.toml`: `match.slice`, `match.kind` e `match.action` casam o SLO pela fatia, pelo tipo e pela action, pelos rótulos `rors_slice` e `rors_action` do `/metrics` ([ADR 0253](docs/decisoes/0253-slo-por-fatia-tipo-e-action.md)).
- `/metrics`: o histograma HTTP e o `rors_db_n_plus_one_total` ganham `rors_action` e `rors_slice`, tirados da tabela de rotas, sem séries novas ([ADR 0252](docs/decisoes/0252-action-e-fatia-nas-metricas-http.md)).
- Log `processo iniciado` nos papéis `worker` e `scheduler`, com `role`, `service_version` e `commit` ([ADR 0251](docs/decisoes/0251-versao-e-commit-no-inicio-do-worker.md)).
- Log `servidor iniciado` com `service_version` e `commit`, os mesmos do `rors_build_info`, quando existem ([ADR 0250](docs/decisoes/0250-versao-e-commit-no-log-de-inicio.md)).
- `rors build --docker`: a imagem recebe os rótulos OCI `org.opencontainers.image.title`, `version` e, num repositório git, `revision`, passados por `--label` ao `docker build` ([ADR 0249](docs/decisoes/0249-rotulos-oci-na-imagem.md)).
- `rors build --docker`: a imagem traz o commit do git no `rors_build_info`, passado por `--build-arg RORS_BUILD_COMMIT` ao `ARG` que o `Dockerfile` gerado declara no estágio `builder`, depois do `cargo chef cook` ([ADR 0248](docs/decisoes/0248-commit-na-imagem-docker.md)).
- `rors build`: o commit do git vai para o binário (`RORS_BUILD_COMMIT` na compilação) e para o rótulo `commit` do `rors_build_info`; a anotação "Deploys" dos dashboards passa a marcar também um commit novo ([ADR 0247](docs/decisoes/0247-commit-no-binario.md)).
- `App::builder().version(..)`: a versão do app vai para `rors_build_info` como `service_version` (conferida no boot, `RORS-CORE-003`); o `rors new` gera `.version(env!("CARGO_PKG_VERSION"))`, e os dashboards do `rors g monitoring --grafana` anotam os deploys quando ela muda. Em projetos existentes, acrescente a linha depois do `.root(..)` ([ADR 0246](docs/decisoes/0246-versao-do-app-nas-metricas.md)).
- `/metrics`: `process_start_time_seconds`, o início do processo, marcado no boot; `rors g monitoring --grafana` anota os reinícios do app em todos os dashboards e mostra a espera por conexão (p95 e p99) no dashboard Banco ([ADR 0245](docs/decisoes/0245-reinicios-anotados-nos-dashboards.md)).
- HTTPS embutido: em Unix, o `SIGHUP` relê o certificado e a chave de `[server.tls]` sem reiniciar; as conexões novas recebem o par novo, e uma recarga recusada (`RORS-TLS-004` no log) mantém o certificado em uso ([ADR 0244](docs/decisoes/0244-recarga-do-certificado-no-https-embutido.md)).
- MCP: ferramenta `security_scan` (perfil `read`), o `rors security scan` com `offline` e `no_authz`, com o relatório por etapa do `--json` e registro na auditoria antes de rodar ([ADR 0242](docs/decisoes/0242-security-scan-no-mcp.md)).
- `rors security scan`: com `web/` gerenciado pelo pnpm (só o `pnpm-lock.yaml`), a etapa `pnpm-audit` roda `pnpm audit --audit-level high` no lugar do `npm audit`, com as mesmas regras de ausência, achados e `--offline` ([ADR 0241](docs/decisoes/0241-pnpm-audit-no-security-scan.md)).
- `/metrics`: `db_client_connection_wait_time_seconds`, o histograma da espera por uma conexão do pool nas consultas fora de transação, com os baldes de `db_client_operation_duration_seconds`; um pedido que esgota o tempo também conta ([ADR 0240](docs/decisoes/0240-espera-por-conexao-do-pool.md)).
- `rors deploy onprem`: `[onprem] target` faz o build do deploy para outra plataforma, o `--skip-build` recusa um pacote de outra plataforma e o `preflight` confere o `uname -m` de cada servidor contra a arquitetura do pacote antes do envio ([ADR 0239](docs/decisoes/0239-plataforma-no-deploy-onprem.md)).
- `rors build --target <plataforma>` (ex.: `x86_64-unknown-linux-musl`): compila para outra plataforma, com o SBOM e o CBOM dela e `target` no `build-manifest.json`; recusado com `--docker` ([ADR 0238](docs/decisoes/0238-rors-build-target.md)).
- `rors deploy k8s --rollouts --prometheus <url>`: o web vira um `Rollout` do Argo Rollouts em canary (20%, 50%, 100%), com um `AnalysisTemplate` por SLO de `config/slo.toml` que aborta a troca quando a fração de erros em 5 min passa do limite do alerta de burn rate rápido; sem a série no Prometheus, o canary não é aprovado ([ADR 0237](docs/decisoes/0237-canary-com-argo-rollouts.md)).
- `rors deploy k8s --rps <alvo> --prometheus <url>`: o web escala por CPU e por requisições por segundo com um `ScaledObject` do KEDA (scaler Prometheus sobre `http_server_request_duration_seconds_count` do app), no lugar do HPA ([ADR 0236](docs/decisoes/0236-escala-do-web-por-rps.md)).
- `rors build` grava também `cbom.cdx.json` no pacote: o CBOM do `rors crypto inventory` restrito às crates que o build compila, as mesmas do SBOM, e listado no `build-manifest.json`; `--no-sbom` desliga os dois ([ADR 0235](docs/decisoes/0235-cbom-no-rors-build.md)).
- `rors build` grava `sbom.cdx.json` (CycloneDX 1.6) no pacote: as crates que o build compila (pelo `cargo tree`), com licença, `purl` e SHA-256 do `Cargo.lock`, e o grafo de dependências, sem URLs nem caminhos locais; o arquivo entra no `build-manifest.json`, e `--no-sbom` desliga ([ADR 0234](docs/decisoes/0234-sbom-no-rors-build.md)).
- `rors generate systemd --worker <nome>=<filas>`: uma `<app>-worker-<nome>.service` com `worker --queues` por grupo, no lugar de `<app>-worker.service`; o `--bootstrap` instala e habilita os grupos e libera no sudoers o `restart` de cada um pelo nome, e o `rors deploy onprem` com `worker = true` os reinicia ([ADR 0233](docs/decisoes/0233-grupos-de-worker-no-systemd.md)).
- `rors deploy k8s --worker <nome>=<filas>` (repetível): um Deployment de worker por grupo de filas (`worker --queues …`) e, com `--keda`, um `ScaledObject` por grupo que conta só as filas dele; a `NetworkPolicy` sem entrada passa a valer para todo componente que não é o web (ADR 0232).
- `<app> worker --queues critical,default`: a opção global `--queues` sobrescreve `jobs.queues` só no processo, com a validação de nomes do boot (ADR 0231).
- `[onprem] smoke = ["GET /caminho", …]` no `rors deploy onprem`: testes de fumaça na porta da release nova, depois do `/ready`; uma falha volta o host para a release anterior ou, com o `rors-proxy`, impede a troca do tráfego. Só `GET`, até 20 caminhos, conferidos antes de conectar (ADR 0230).
- `rors deploy k8s --external-secrets <ClusterSecretStore>`: `ExternalSecret`s em `deploy/k8s/secrets/`, aplicados antes da migração, que criam o Secret `<app>-env` da chave remota `<app>/env` e, com `--keda`, o `<app>-keda` (ADR 0229).
- `rors deploy k8s --host <domínio> --gateway <[namespace/]nome>`: um `HTTPRoute` do Gateway API ligado ao Gateway da plataforma, que cuida do TLS, no lugar do `Ingress` (ADR 0228).
- `rors deploy k8s --image registro/app@sha256:<digest>`: a imagem presa ao conteúdo exato, gravada como `digest:` na `kustomization.yaml`; o digest é conferido (só `sha256` com 64 hex) e `latest` continua recusado sem ele (ADR 0227).
- `rors g monitoring --grafana` grava também `deploy/monitoring/grafana/kustomization.yaml`: um `ConfigMap` por dashboard, gerado dos próprios JSON, com o rótulo `grafana_dashboard: "1"` do sidecar do Grafana e nomes estáveis; o `slo.json` entra quando existe, e o `--slo` depois do `--grafana` avisa o que acrescentar (ADR 0226).
- `rors deploy k8s --eject kustomize --keda`: `ScaledObject` do KEDA que escala o worker de 1 a 10 réplicas pela fila `rors_jobs` (jobs prontos e em execução, só nas filas de `jobs.queues`), uma réplica a cada `jobs.concurrency` jobs, com a conexão num Secret próprio; exige `.jobs()` e PostgreSQL (ADR 0225).
- `rors deploy k8s --eject kustomize`: manifests Kustomize em `deploy/k8s/` com os Deployments `web` e, com jobs, `worker`, o `Service` que o `ServiceMonitor` gerado coleta, HPA, PDB, `NetworkPolicy`, `Ingress` com TLS (`--host`) e a migração num `Job` à parte; todo pod no Pod Security `restricted`, segredos pelo Secret `<app>-env` e imagem com tag fixa (ADR 0224).
- `rors security scan [--json] [--offline] [--no-authz]`: `check security`, `crypto` e `authz`, `cargo deny`, `cargo audit` e `npm audit` numa varredura só; uma ferramenta obrigatória ausente é aviso localmente e falha no CI (ADR 0223).
- `rors check crypto [--json]` e a etapa `crypto` do `rors verify`: algoritmos depreciados (`RORS-SEC-030`), chaves RSA/ECDSA novas (`RORS-SEC-031`) e chaves privadas (`RORS-SEC-032`) no código de `src/`, com a exceção revisada `// rors:allow-crypto: <motivo>`; também pela ferramenta MCP `check` com `kind: "crypto"` (ADR 0222).
- `rors crypto inventory [--json]`: CBOM em CycloneDX 1.6 dos algoritmos e protocolos que as crates de criptografia do `Cargo.lock` proveem, com o estado de cada um (pós-quântico, vulnerável a quântico, simétrico, depreciado ou protocolo) (ADR 0221).
- `rors generate monitoring --slo` cria também o dashboard `slo.json` do Grafana, com o error budget restante e o burn rate de cada SLO (ADR 0220).
- SLOs como código: `config/slo.toml` e `rors generate monitoring --slo`, com as regras do erro de cada SLO em várias janelas, o error budget restante e os alertas de burn rate em múltiplas janelas (ADR 0219).
- `rors generate monitoring --grafana`: dashboards do Grafana como código (visão geral, banco, jobs e runtime) sobre as métricas do `/metrics`, com a fonte de dados por variável e o provisionamento por arquivo (ADR 0218).
- `rors generate monitoring --prometheus`: regras de gravação e de alerta do Prometheus sobre as métricas do `/metrics`, com o `ServiceMonitor` (token lido de um Secret) e o `PrometheusRule` do Prometheus Operator (ADR 0217).
- `rors generate page <fatia>/<Pagina>`: a action `GET` e as props `Contract` em `pages.rs`, o componente em `web/src/pages/` e um teste que visita a página pelo Bridge; também pela ferramenta MCP `generate` (`kind: "page"`) (ADR 0216).
- `rors generate port <fatia> <Nome>`: a porta em `ports.rs`, o adaptador e o falso em `src/infra/<nome>/`, o registro com `.provide` e `.require` no `App::builder()` e um teste que troca o adaptador pelo falso; a fatia sobe para o nível 3. Também pela ferramenta MCP `generate` (`kind: "port"`) (ADR 0215).
- `rors generate decision "<título>"` cria o ADR seguinte em `docs/decisions/` com o modelo em pt-BR; também pela ferramenta MCP `generate` (`kind: "decision"`) (ADR 0214).
- Gauges e histogramas da aplicação: `rors::metrics::Gauge<N>` e `rors::metrics::Histogram<N>` no `/metrics`, com as regras e os limites dos contadores, baldes conferidos na compilação e `DURATION_BUCKETS` (ADR 0213).
- Métricas da aplicação: `rors::metrics::Counter<N>` publica contadores próprios no `/metrics`, com o nome conferido na compilação (`RORS-OBS-001`), até 1000 séries por contador e o excedente em `__other__` (ADR 0212).
- `rors ai adapters add <nome> [--path]` e `rors ai adapters list`: adaptadores de ferramentas de IA do próprio projeto em `.rors/ai/adapters/<nome>.toml`, instalados pelo `rors ai sync` com caminho confinado (ADR 0211).
- `record.update_nested(changeset, &db)`: altera o de fora e troca os changesets de dentro dele (só as linhas do próprio registro, pela chave), numa transação (ADR 0210).
- `rors g email-confirmation` (e `kind: "email_confirmation"` no MCP): confirmação de e-mail por link de uso único, presa ao endereço atual da conta, com `confirmed_user` (`403` sem a confirmação), limites por IP e, com as páginas do `auth`, a página `accounts/ConfirmEmail` (ADR 0209).
- Tokens de API restritos a recursos: `"resources": ["products"]` na criação, e `ApiScope::Read.on("products")` nas actions (o `rors g api` já gera); um token restrito é `403` fora dos seus recursos e nas actions que não declaram o recurso (ADR 0208).
- *Sticky reads* com réplica de leitura: numa requisição de escrita, e por `database.sticky_reads` (padrão `5s`) nas seguintes do mesmo cliente (cookie `__Host-rors_primary`), o `db.reader()` usa o primário (ADR 0207).
- `Download::file(nome, caminho).await?`: um arquivo do disco enviado em blocos, com `Content-Length`, sem carregá-lo inteiro na memória; `404` se não existe ou é diretório, e caminho com `..` recusado (ADR 0206). O `Download` deixa de implementar `Clone` e `PartialEq`.
- `TraceContext::baggage()`: o `baggage` (W3C Baggage) recebido, normalizado e validado (até 64 membros e 8192 bytes; inválido, descartado inteiro), para repassar na chamada de saída (ADR 0205).
- Trace de cada requisição no painel: `/_rors/trace?request_id=<id>` (e `/_rors/api/trace` em JSON) mostra a requisição, as consultas e as linhas de log dela em ordem, com link a partir do `request_id` na lista de requisições (ADR 0204).
- `TraceContext::tracestate()`: o `tracestate` (W3C) recebido junto de um `traceparent` válido, normalizado e validado (até 32 membros e 512 bytes; inválido, descartado inteiro), para repassar na chamada de saída (ADR 0203).
- `Idempotency-Key` compartilhada entre instâncias: `web.idempotency.store = "database"` guarda as chaves (só hashes) e as respostas na tabela `rors_idempotency` (`rors::idempotency::create_idempotency_table`), com reserva atômica, prazo derivado do maior timeout das rotas e `503` (`RORS-WEB-009`) se o banco falha; a porta `rors::idempotency::IdempotencyStore` aceita outros armazenamentos (ADR 0202).
- Os extratores `Current<T>` (identidade obrigatória, `401` sem ela) e `MaybeCurrent<T>` (opcional), com o trait `Authenticated` que a aplicação implementa no próprio tipo; a identidade é resolvida uma vez por requisição, e uma isenção de CSRF sobre uma action de comando com eles é recusada no boot (`RORS-SEC-001`). O `rors generate auth` implementa `Authenticated` para `User` pela sessão, e o `GET /me` gerado usa `Current<User>` ([ADR 0201](docs/decisoes/0201-current-user.md)).
- A página de troca de senha no `rors generate auth` em projetos com o `@rors/react`: `accounts/ChangePassword` em `GET /password/edit`, só com login (sem ele, `303` para o login), com a senha atual e a nova pelo `PUT /password`, e o teste que a confere.
- A amostragem dos eventos `debug` e `trace` em `log.debug_sample` (padrão `1`, que grava todos): só 1 de cada N eventos de cada callsite é gravado, antes do limite por callsite; `info` e acima e o alvo `rors.audit` passam todos. O `config/production.toml` gerado pelo `rors new` usa `10` ([ADR 0200](docs/decisoes/0200-amostragem-do-debug.md)).
- Os campos esparsos aninhados: `?fields=id,author.name,tags.slug` escolhe os campos de um objeto aninhado e de cada objeto de uma lista aninhada, até 4 níveis; `author` sozinho mantém o objeto inteiro, e um nome que o aninhado não tem é `400` com o caminho e os nomes daquele nível ([ADR 0199](docs/decisoes/0199-campos-esparsos-aninhados.md)).
- O limite de eventos de log por callsite em `log.callsite_limit` (padrão `200` por segundo; `0` desliga): o excedente de cada `info!(..)` do código é descartado antes de ser formatado, cada callsite com o próprio contador, e um aviso no alvo `rors.log` resume a cada segundo o que foi descartado e de onde; o alvo `rors.audit` nunca é descartado ([ADR 0198](docs/decisoes/0198-limite-de-logs-por-callsite.md)).
- A redação dos campos sensíveis dos logs em `log.filter_fields` (padrão: `password`, `token`, `secret`, `authorization`, `api_key`, `cpf` e `card_number`; vazio desliga): o valor de um campo cujo nome contém um dos textos sai como `[FILTERED]` nos eventos e spans, em `pretty` e `json`, e nas linhas do painel e do `logs_tail` ([ADR 0197](docs/decisoes/0197-redacao-dos-campos-dos-logs.md)).
- O `api-client.ts` gravado pelo `rors contracts` com as actions em `/api`: uma função tipada por action (`await api.v1.products.show({ id })`), com os tipos do `contracts.ts`, o `Authorization: Bearer`, o `Idempotency-Key`, o token contra CSRF e o `ApiError` com o `code` do problem+json ([ADR 0196](docs/decisoes/0196-api-client-ts.md)).
- A página do OpenAPI em `web.openapi_docs_path` (padrão `/api/docs`; vazio desliga): operações, parâmetros, respostas e esquemas em HTML montado no servidor a partir do `openapi.json`, sem JavaScript e com o `<style>` no nonce da CSP, servida quando o documento é ([ADR 0195](docs/decisoes/0195-pagina-do-openapi.md)).
- O `rors generate api` gera os filtros no `ListParams`, cada um com o nome da query no `#[serde(rename = "filter[..]")]`: igualdade nos textos e `gte`/`lte` nos inteiros e datas, aplicados pela função `filtered`. Um filtro não declarado continua `400`, e o OpenAPI lista cada um ([ADR 0194](docs/decisoes/0194-filtros-na-query-tipada.md)).
- `Sorting` também é campo de uma struct de query (`pub sort: Option<Sorting>`), que mantém o `deny_unknown_fields`, e `Sorting::single(&campos)` devolve o único critério pedido para a paginação por cursor. O `rors generate api` gera o `sort` no `ListParams`, a lista `SORTABLE` e o `page_of`, que pagina por cursor na ordem pedida, com `?limit=` até 100 ([ADR 0193](docs/decisoes/0193-ordenacao-e-paginacao-na-query-tipada.md)).
- Etapa `security` no `rors verify` (e, portanto, no `rors build`): roda o `rors check security` sem compilar e falha, também fora do CI, com a configuração que o boot recusaria num ambiente estrito ou um `[[security.csrf.skip]]` sem motivo; desligável em `[verify] skip` (ADR 0192).
- `#[derive(RedactedDebug)]`: o `Debug` mostra `[FILTERED]` no lugar dos campos com `#[sensitive]` ou com nome de segredo (`password`, `token`, `secret`, `authorization`, `api_key`, `cpf`, `card_number`); `#[sensitive(false)]` mostra o campo ([ADR 0191](docs/decisoes/0191-redacted-debug.md)).
- O papel `all` do binário da aplicação: aplica as migrations pendentes e sobe o servidor com o worker de jobs (e o agendador) no mesmo processo, qualquer que seja `jobs.worker_in_server` ([ADR 0190](docs/decisoes/0190-papel-all.md)).
- Escopos nos tokens de API do `rors g api-tokens`: cada token é `read` (o padrão) ou `write` (`"scope": "write"` na criação), e `current_api_user(.., ApiScope::Write)` recusa com `403` um token `read`; o `rors g api` pede `Read` nas actions `GET` e `Write` nas demais ([ADR 0189](docs/decisoes/0189-escopos-dos-tokens-de-api.md)).
- O `rors check security` confere, em `production` e em cada `config/<env>.toml` fora de `development` e `test`, a proteção desligada sem motivo (`RORS-SEC-003`) e as senhas abaixo do mínimo da OWASP (`RORS-SEC-006`), com a mesma regra do boot ([ADR 0188](docs/decisoes/0188-check-security-confere-as-regras-do-boot.md)).
- O OpenAPI documenta o cabeçalho `Link` das respostas com `PageLinks`, e uma tupla com só `PageLinks`, `ETag` ou `Cookie` antes do corpo tem o status do corpo (`200`, `201`…) em vez de `2XX`; o `rors contracts` aceita essa troca sem acusar quebra ([ADR 0187](docs/decisoes/0187-link-e-status-das-tuplas-no-openapi.md)).
- O operador `in` no `Filter` e o tipo `FilterList<T>`: `filter[id][in]=1,2,3` vira o campo `id_in`, aplicado com `coluna.eq_any(lista)`, com até 100 valores ([ADR 0186](docs/decisoes/0186-listas-nos-filtros.md)).
- `links.pages(page, total_pages)` no `PageLinks`: a paginação por número (`?page=`) ganha o `Link` com `rel="first"`, `"prev"`, `"next"` e `"last"`, cada um só quando existe ([ADR 0185](docs/decisoes/0185-link-da-paginacao-por-pagina.md)).
- O extrator `Headers`: `get`, `get_all` e `contains` leem os cabeçalhos da requisição como texto, e o `Debug` esconde o valor de `Authorization`, `Proxy-Authorization`, `Cookie` e `X-Api-Key` ([ADR 0184](docs/decisoes/0184-extrator-headers.md)).
- `web.traceparent` e o extrator `TraceContext`: um `traceparent` válido (W3C, versão `00`) põe o `trace_id` no span `request` dos logs, e a action continua o trace numa chamada de saída com `trace.traceparent()?`; sem ele, abre um trace novo ([ADR 0183](docs/decisoes/0183-traceparent.md)).
- Negociação de conteúdo com `rors::Accept` e `rors::Negotiate<A, B>` ([ADR 0182](docs/decisoes/0182-negociacao-de-conteudo.md)): HTML ou JSON na mesma rota conforme o `Accept`, com `Vary: Accept` e `406` (`RORS-WEB-406`).
- O `rors contracts` recusa uma quebra de compatibilidade no `openapi.json` versionado (`RORS-CONTRACT-006`, com a lista das quebras), salvo com `--allow-breaking`; o `--check` também lista as quebras ([ADR 0181](docs/decisoes/0181-quebra-de-compatibilidade-do-openapi.md)).
- Extrator `rors::Filter<T>` ([ADR 0180](docs/decisoes/0180-filtros-pedidos-pelo-cliente.md)): `?filter[price][gte]=10` lido para os campos de `T` (`price_gte`), com `400` fora do tipo e os parâmetros `filter[..]` no OpenAPI.
- Extrator `rors::Sorting` e `coluna.by(Sort)` ([ADR 0179](docs/decisoes/0179-ordenacao-pedida-pelo-cliente.md)): `?sort=-created_at,name` com a lista de campos aceitos na action (`400` fora dela) e o parâmetro `sort` no OpenAPI; o `Sort` passa a morar no `rors-core` (`rors::record::Sort` continua).
- `rors::PageLinks` ([ADR 0178](docs/decisoes/0178-link-da-paginacao.md)): a página por cursor leva `Link: <…&cursor=…>; rel="next"`, com a query preservada; o `rors g api` já o usa.
- Resposta `rors::Download` ([ADR 0177](docs/decisoes/0177-resposta-download.md)): arquivo com `Content-Disposition: attachment`, nome limpo (`filename` e `filename*`) e `Cache-Control: no-store`.
- `security.rate_limit.forwarded_header = "forwarded"` ([ADR 0176](docs/decisoes/0176-cabecalho-forwarded.md)): atrás de proxies confiáveis, o limite de requisições e o `ClientIp` leem o `for=` do `Forwarded` (RFC 7239) no lugar do `X-Forwarded-For`.
- O documento OpenAPI mostra o cabeçalho `Idempotency-Key` nas operações cuja action recebe `IdempotencyKey` ou `Option<IdempotencyKey>` ([ADR 0175](docs/decisoes/0175-idempotency-key-no-openapi.md)).
- Extrator `rors::IdempotencyKey` ([ADR 0174](docs/decisoes/0174-extrator-idempotency-key.md)): a action que exige `Idempotency-Key` responde `428` (`RORS-WEB-008`) sem ela e recebe a chave para repassar adiante.
- `rors::Cookies` e `rors::Cookie` ([ADR 0173](docs/decisoes/0173-cookies.md)): cookies da aplicação com `__Host-`, `Secure`, `HttpOnly` e `SameSite=Lax` por padrão, valor codificado e leitura só do cookie com o prefixo.
- Ferramenta MCP `query_plan` e `/_rors/api/plan` ([ADR 0172](docs/decisoes/0172-query-plan-no-mcp.md)): o plano de uma consulta gravada pelo painel, em JSON, pelo `id` da requisição de `requests_recent` e a posição da consulta.
- Plano das consultas no painel `/_rors` ([ADR 0171](docs/decisoes/0171-plano-no-painel.md)): cada SQL gravado ganha o link "plano", com `EXPLAIN QUERY PLAN` (SQLite) ou `EXPLAIN (GENERIC_PLAN)` (PostgreSQL 16+), sem os valores e sem executar; `DatabaseAdmin::plan` e o código `RORS-DB-039`.
- Respostas `rors::NoContent`, `rors::Created` e `rors::Accepted` ([ADR 0170](docs/decisoes/0170-respostas-rest.md)): `204`, `201` (com `Location` por `Created::at`) e `202`, documentadas no OpenAPI com o status exato.
- Extrator `rors::ClientIp` ([ADR 0169](docs/decisoes/0169-client-ip.md)): o IP da conexão ou, atrás de um proxy de `security.rate_limit.trusted_proxies`, o do `X-Forwarded-For`, com a mesma regra do limite de requisições.
- Campos esparsos com `rors::Fields` e `rors::Sparse` ([ADR 0168](docs/decisoes/0168-campos-esparsos.md)): `?fields=id,name` devolve só esses campos de um objeto, de uma lista ou dos `items` de uma página; um campo que a resposta não tem é `400` com os disponíveis.
- `Idempotency-Key` em `POST` e `PATCH` ([ADR 0167](docs/decisoes/0167-idempotency-key.md)): com `web.idempotency` (padrão ligado, `ttl` de 24 h), a repetição do mesmo cliente com o mesmo corpo recebe a resposta guardada com `Idempotent-Replayed: true`; outro corpo é `422` (`RORS-WEB-007`) e a repetição em andamento é `409` (`RORS-WEB-006`).
- `rors::IfMatch` e `rors::ETag` ([ADR 0166](docs/decisoes/0166-if-match.md)): concorrência otimista nas actions, com `412` (`RORS-WEB-412`) para a versão velha e `428` (`RORS-WEB-428`) quando o `require` não recebe o `If-Match`.
- Métricas do runtime e do processo no `/metrics` ([ADR 0165](docs/decisoes/0165-metricas-de-runtime.md)): `rors_runtime_workers`, `rors_runtime_alive_tasks`, `rors_runtime_global_queue_depth` e, no Linux, `process_resident_memory_bytes` e `process_cpu_seconds_total`.
- `[[web.deprecations]]` ([ADR 0164](docs/decisoes/0164-deprecation-e-sunset.md)): prefixos depreciados, como uma versão antiga da API, com `Deprecation` (RFC 9745), `Sunset` (RFC 8594) e `Link` com `rel="deprecation"` em toda resposta do prefixo, e `deprecated: true` nas operações do OpenAPI.
- `ETag` automático ([ADR 0163](docs/decisoes/0163-etag.md)): respostas `200` de `GET` com corpo de até 1 MiB recebem um `ETag` forte, e o `If-None-Match` com a mesma etiqueta recebe `304` sem corpo. Chave `web.etag` (padrão `true`). O teto de alocações do `rors-bench-allocs` passa de 32 para 35.
- `Record::create_nested` e `#[changeset(nested(foreign_key = ..))]` ([ADR 0162](docs/decisoes/0162-gravacao-aninhada.md)): o changeset de fora e os de dentro gravados numa transação, com a chave preenchida e os erros sob o campo.
- `query.explain_analyze(&db)` ([ADR 0161](docs/decisoes/0161-explain-analyze.md)): executa a consulta e devolve o plano com o que aconteceu (`EXPLAIN ANALYZE` no PostgreSQL; no SQLite, o plano seguido das linhas e do tempo medidos).
- Chave `query:<nome>` no limite de requisições ([ADR 0160](docs/decisoes/0160-rate-limit-por-parametro.md)): cada valor de um parâmetro da query string tem a própria cota, decodificado e só como hash.
- Aviso `sql_reads_removed_column` no `rors db lint` ([ADR 0159](docs/decisoes/0159-lint-de-sql-com-coluna-apagada.md)): consultas `sql!` que citam uma tabela ou coluna apagada pelas migrations, com o arquivo e a linha.
- `#[changeset(nested)]` ([ADR 0158](docs/decisoes/0158-changeset-aninhado.md)): um campo com outro changeset, `Option` ou `Vec` deles, fora das colunas, preparado antes do `prepare` de fora e validado junto, com os erros em `posts.1.title`.
- Réplica de leitura ([ADR 0157](docs/decisoes/0157-replica-de-leitura.md)): `database.reader_url` e `db.reader()` (ou `ctx.db().reader()`), que devolve o pool da réplica ou o primário sem ela; mesmas exigências de TLS, e o `ping` confere as duas.
- `index()` na coluna da migration ([ADR 0156](docs/decisoes/0156-indice-na-coluna.md)): `t.references("author_id", "authors").index()` cria `idx_<tabela>_<coluna>` junto com a coluna e o apaga antes dela no rollback.
- Join tipado no query builder ([ADR 0155](docs/decisoes/0155-join-tipado.md)): `query.join(posts::author)` junta cada Record ao alvo do `belongs_to` (`INNER JOIN`), com `filter`, `order` e `select` sobre colunas das duas tabelas, os pares `(R, T)` no `all`, e `first` e `count`.
- `belongs_to_poly(nome: [A, B])` nos Records ([ADR 0154](docs/decisoes/0154-belongs-to-poly.md)): associação polimórfica pelas colunas `<nome>_type` e `<nome>_id`, com o enum dos alvos gerado (`match` exaustivo), a navegação e os filtros `is` e `of_type`; tipo desconhecido ou alvo ausente dão `RORS-DB-012`.
- `traces_search` no MCP ([ADR 0153](docs/decisoes/0153-traces-search.md)): as requisições recentes do app em desenvolvimento, filtradas por `request_id`, `path`, `status_min` e `min_duration_ms`, cada uma com as consultas e as linhas de log dela; as linhas de `/api/logs` emitidas numa requisição trazem o `request_id`.
- `logs_tail` no MCP e `<panel.path>/api/logs` no painel ([ADR 0152](docs/decisoes/0152-logs-tail.md)): as últimas 500 linhas de log do app em desenvolvimento, guardadas em memória só com o painel ligado; a ferramenta filtra por `level` e `contains`.
- Chave `token` em `[[security.rate_limit.rules]]` ([ADR 0151](docs/decisoes/0151-rate-limit-por-token.md)): limita cada token de `Authorization: Bearer`, ao lado da regra por IP. O token e os cabeçalhos de credenciais (`authorization`, `proxy-authorization`, `cookie`, `x-api-key`) entram na chave só como hash SHA-256.
- `many_to_many(Alvo, join_table = "..")` no `#[record(...)]` ([ADR 0150](docs/decisoes/0150-many-to-many.md)): muitos-para-muitos por tabela de junção sem Record, com navegação, `has`/`exists`, `with` e `then`, e `link`/`unlink` idempotentes no descritor (`posts::tags.link(post.id, tag.id, &db)`).
- `security.cors.expose_headers` ([ADR 0149](docs/decisoes/0149-cors-expose-headers.md)): os cabeçalhos de resposta que o JavaScript de uma origem aceita pode ler (`Access-Control-Expose-Headers`). Padrão vazio; `*` e `set-cookie` impedem o boot (`RORS-SEC-004`).
- Soft delete com `#[record(soft_delete)]` ([ADR 0148](docs/decisoes/0148-soft-delete.md)): com o campo `deleted_at: Option<Timestamp>`, `delete` e `delete_all` marcam a linha em vez de apagá-la, e as consultas, a navegação, `with`, `join_load`, `has` e `exists` (inclusive no `through`) deixam de vê-la. `with_deleted()` e `only_deleted()` no builder, `restore` e `hard_delete` no Record e `hard_delete_all` no builder.
- `rors generate compose` ([ADR 0147](docs/decisoes/0147-docker-compose-de-desenvolvimento.md)): cria `deploy/docker-compose.yml` de desenvolvimento com o Mailpit e, quando `config/development.toml` aponta para um PostgreSQL local, o PostgreSQL 17 com o banco da URL. Usuário e senha vêm de `PGUSER` e `PGPASSWORD` do shell (sem elas, o compose não sobe), e as portas ficam em `127.0.0.1`.
- Assunto traduzido no `rors g mailer` ([ADR 0146](docs/decisoes/0146-assunto-de-email-traduzido.md)): com `.i18n(..)` no app, o assunto vem de `t!(locale, "<fatia>-mail-<email>-subject")`, a chave entra em `config/locales/<idioma>/mailers.ftl` de cada idioma (nos que não são o padrão, marcada para tradução) e `to_mail` recebe o `Locale`. Sem I18n, o gerador continua com `SUBJECT`.
- Previews de e-mail ([ADR 0145](docs/decisoes/0145-previews-de-email.md)): `#[rors::mailer::mail_preview]` numa função que monta um `Mail` com dados fictícios. O painel lista os previews em `/_rors/mail` (e em `previews` no `/_rors/api/mail`) e mostra cada um com `?preview=<caminho da função>`, sem enviar nada; preview que falha responde `500` com o erro. O `rors g mailer` gera `preview_<email>()` para cada e-mail.
- `db query` e a ferramenta MCP `db_query` ([ADR 0144](docs/decisoes/0144-db-query-somente-leitura.md)): `<app> db query "SQL" [--limit N] [--json]` (ou `rors db query`) executa uma única consulta `SELECT`/`WITH` em modo somente leitura imposto pelo banco (transação `READ ONLY` com cursor no PostgreSQL, `PRAGMA query_only` no SQLite), com prazo de 10 s e até 1000 linhas (padrão 100). Colunas com nome de segredo ou dado pessoal saem como `[FILTERED]`. Só em development e test (`RORS-DB-038`); consulta recusada ou com erro dá `RORS-DB-037`. No MCP, perfil `develop` e só o banco de desenvolvimento.
- CORS em `[security.cors]` ([ADR 0143](docs/decisoes/0143-cors.md)): desligado sem `origins`; com origens, preflight respondido pela camada de segurança e `Access-Control-Allow-Origin` nos `paths` cobertos. `*` com `credentials`, ou `credentials` com uma origem fora de `security.csrf.trusted_origins`, impede o boot (`RORS-SEC-004`).
- `web.max_concurrent_requests` ([ADR 0142](docs/decisoes/0142-limite-de-requisicoes-simultaneas.md)): acima de 1024 requisições em atendimento por processo (padrão; `0` desliga), `503` com `Retry-After: 1` na hora, sem fila; o health check não conta. Aparece no `rors explain action` como a camada `concurrency`.
- `#[action(.., rate_limit = "5/min")]` ([ADR 0141](docs/decisoes/0141-rate-limit-por-action.md)): limite por IP só na rota da action (regra `action.<nome>`), conferido na compilação e mostrado em `rors routes --json`.
- `#[action(.., timeout = "60s")]` ([ADR 0140](docs/decisoes/0140-timeout-por-action.md)): prazo da action, maior ou menor que o `web.timeout` (`ms`, `s` ou `m`, de 1 ms a 10 min, conferido na compilação), também em `rors routes --json` (`timeout_ms`) e no `rors explain action`.
- `#[action(.., body_limit = "10MB")]` ([ADR 0139](docs/decisoes/0139-body-limit-por-action.md)): limite do corpo por action, conferido na compilação (até 1 GiB), também em `rors routes --json`; acima dele, `413` com o código novo `RORS-WEB-413`.
- `security.headers.coep` ([ADR 0138](docs/decisoes/0138-coep.md)): `Cross-Origin-Embedder-Policy` opcional (`require-corp` ou `credentialless`) em toda resposta; desligado por padrão, e outro valor impede o boot com `RORS-SEC-004`.
- `rors check security [--json]` ([ADR 0137](docs/decisoes/0137-check-security.md)): lista sem compilar as exceções de segurança com o motivo (`allow_insecure`, `csrf_skip`, `skip_authz` com a linha); `[[security.csrf.skip]]` sem `reason` falha com `RORS-SEC-004`. Também na ferramenta MCP `check` (`kind: "security"`) e na skill `rors-security-review`.
- Log de auditoria no alvo `rors.audit` ([ADR 0136](docs/decisoes/0136-log-de-auditoria.md)): no boot, fora de `development` e `test`, cada proteção desligada em `[security.allow_insecure]` vira um aviso `RORS-SEC-003` com `event = "security.insecure"`, `env`, `protection` e `reason`.
- `rors test` (e o `test_run` do MCP) confere as fronteiras entre fatias na etapa `boundaries`, sem compilar, quando existe `src/features`; a violação segue `architecture.enforce_boundaries`.
- Etapa `i18n` no `rors verify`, com `config/locales`: `.ftl` inválido (`RORS-I18N-002`) e chave ausente em algum idioma (`RORS-I18N-006`) são aviso localmente e falha no CI; chave sem uso (`RORS-I18N-007`) é sempre aviso. `[verify] skip` também a desliga.
- `rors build` avisa sobre cada proteção desligada em `[security.allow_insecure]` que vale fora de `development` e `test`, com o motivo, e a lista vem em `insecure` no `--json`.
- Zonas protegidas: com `[ai.protected]`, mudar `[security.allow_insecure]` ou `[[security.csrf.skip]]` num `config/*.toml` exige `Approved-By:` na etapa `protected` do `rors verify` (`RORS-AI-001`), mesmo fora de `paths`.
- `[verify] skip` no `rors.toml`: etapas do `rors verify` desligadas saem como `skipped` com o motivo e aparecem no `rors ai report`; a `protected` não pode ser pulada, e nomes inválidos geram `RORS-CFG-002`.
- Etapa `quality` do `rors verify` e `ai.quality.require_tests_for` no `rors.toml` (padrão `["command", "policy", "domain"]`): aviso `RORS-AI-020` quando uma fatia muda uma action de comando, uma policy ou o domínio sem teste dela no diff ([ADR 0135](docs/decisoes/0135-testes-exigidos-por-tipo-de-mudanca.md)).
- `rors fix [--only fmt|clippy] [--json]` e a ferramenta MCP `fix` (perfil `develop`): `cargo fmt` e as sugestões `MachineApplicable` do clippy, com a lista dos `.rs` alterados e, no MCP, os que estão em zona protegida ([ADR 0134](docs/decisoes/0134-rors-fix.md)).
- Skill oficial `rors-auth-policy` (policies com `Decision`, `authorize!` antes de qualquer efeito, dono do registro, `rors check authz` e testes da matriz de acesso), instalada pelo `rors new` e pelo `rors ai sync` e citada no `AGENTS.md` gerado.
- Skill oficial `rors-performance` (medir pelo painel, N+1 com `.with(..)`, paginação, índices e medir de novo), instalada pelo `rors new` e pelo `rors ai sync` e citada no `AGENTS.md` gerado.
- Skill oficial `rors-api` (API versionada com `rors g api`, tokens, policy, contrato estável e OpenAPI), instalada pelo `rors new` e pelo `rors ai sync` e citada no `AGENTS.md` gerado.
- Skill oficial `rors-i18n` (mensagens Fluent em todos os idiomas, `t!` conferido na compilação, `rors check i18n`), instalada pelo `rors new` e pelo `rors ai sync` e citada no `AGENTS.md` gerado.
- Skill oficial `rors-job` (job em segundo plano ou agendado: enfileirar na transação, `perform` idempotente, teste rodando duas vezes, `jobs_status`), instalada pelo `rors new` e pelo `rors ai sync` e citada no `AGENTS.md` gerado.
- `generate` do `rors mcp` com `apply: true` recusa gravar em zona protegida (`[ai.protected]`) com `RORS-AI-019`; a simulação continua disponível.
- `ai.memory.dirs` no `rors.toml`: os ADRs do projeto (padrão `docs/decisions/`) entram na busca de memórias do `memory_search` e do `rors ai context` como resultados do tipo `decision`, só depois de revisados; `[".rors/ai/memory"]` os tira da busca.
- `extends: <skill>` no cabeçalho das skills do projeto: o conteúdo é anexado ao fim da skill citada (oficial ou do projeto), que é a instalada pelo `rors ai sync` e servida como prompt.
- `ai.budgets.max_complexity` (padrão 15): a etapa `budgets` do `rors verify` avisa com `RORS-AI-018` sobre funções com complexidade ciclomática acima do orçamento. A etapa só sai como `skipped` com as três chaves de `[ai.budgets]` em `0`.
- Ferramentas MCP `requests_recent` e `n_plus_one_list`: requisições recentes e consultas N+1 do app em `rors server`, pela API do painel em `127.0.0.1`.
- Ferramenta MCP `mail_preview`: os e-mails gravados pela entrega `file` (lista sem corpo ou um e-mail pelo `id`), sem compilar o app.
- Ferramenta MCP `jobs_status`: contagem por fila e, com `failed: true`, os jobs que falharam (como `untrusted_data`).
- `rors lint [--json]` e a ferramenta MCP `lint`: clippy e fronteiras entre fatias como diagnósticos com arquivo, linha, código e mensagem.
- Ferramentas MCP `check` (`boundaries`, `i18n` ou `memory`, sem compilar), `slice_describe` e `contracts_get`.
- Ferramenta MCP `test_run`: roda os testes como `rors test --json`, com `filter`, `slice` e `impacted_only` (desde `base`).
- Ferramenta MCP `impact` (perfil `read`): fatias, rotas e testes afetados por `files` ou pelo `git diff` desde `diff`, como o `rors impact`.
- Recurso MCP `rors://decisions/{id}`: o ADR do projeto em `docs/decisions/`, pelo número ou pelo nome do arquivo.
- Recursos MCP `rors://routes` (rotas dos `#[action]`, sem compilar) e `rors://slices/{nome}` (`AGENTS.md`, `slice.toml`, rotas e arquivos da fatia).
- Skills oficiais `rors-fix-test` (corrigir um teste que já falha) e `rors-review` (revisar o diff antes do PR), instaladas pelo `rors new` e pelo `rors ai sync` e servidas como prompts do `rors mcp`; o `AGENTS.md` gerado as cita.
- `rors ai memory compact [--json]`: sugere fundir memórias parecidas do mesmo tipo e escopo e remover as obsoletas, sem alterar arquivos ([ADR 0133](docs/decisoes/0133-consolidacao-de-memorias.md)).
- `ai.memory.stale_check` no `rors.toml`: `false` tira a obsolescência (`RORS-AI-012`) da etapa `memory` do `rors verify`, que passa a avisar só sobre memórias inválidas (padrão `true`).
- `ai.budgets.context_default_tokens` no `rors.toml`: orçamento padrão do `rors ai context` e do `context_pack` (padrão 30k) ([ADR 0131](docs/decisoes/0131-pacote-de-contexto.md)).
- `rors ai report [--since <ref>] [--json]`: resumo de proveniência pelos trailers dos commits (com IA, revisados e aprovados, por agente, e os sem revisão) ([ADR 0132](docs/decisoes/0132-relatorio-de-proveniencia.md)).
- `rors ai context "<tarefa>" [--budget 30k] [--json]` e a ferramenta MCP `context_pack` ([ADR 0131](docs/decisoes/0131-pacote-de-contexto.md)): o pacote mínimo de contexto para uma tarefa, com as fatias escolhidas pelos termos dela, convenções, rotas, o recorte do schema e dos contratos TypeScript, memórias revisadas, código e skills sugeridas, dentro do orçamento de tokens.
- `ai.protected.owners` ([ADR 0130](docs/decisoes/0130-codeowners-das-zonas-protegidas.md)): o `rors ai sync` mantém em `.github/CODEOWNERS` um bloco com o `rors.toml` e as zonas de `ai.protected.paths` para esses revisores, e a etapa `context` do `rors verify` avisa com `RORS-AI-017` quando ele fica para trás.
- Zonas protegidas ([ADR 0129](docs/decisoes/0129-zonas-protegidas.md)): com `[ai.protected] paths` e `patterns` no `rors.toml`, a etapa `protected` do `rors verify` falha com `RORS-AI-001` quando uma alteração desde a base (`--impact`, `RORS_VERIFY_BASE` ou `HEAD`) não tem `Approved-By:` em todos os commits que a trazem; o `rors.toml` é sempre protegido.
- `web/AGENTS.md` ([ADR 0128](docs/decisoes/0128-agents-md-do-frontend.md)): bloco gerado com as páginas e os componentes de `web/src` e seção livre para o design system; criado pelo `rors new` com `web/`, mantido pelo `rors ai sync` e conferido pela etapa `context` do `rors verify` (`RORS-AI-010`).
- `[ai] adapters` no `rors.toml` ([ADR 0127](docs/decisoes/0127-adaptadores-copilot-e-cursor.md)): com `copilot` e `cursor`, o `rors ai sync` instala `.github/copilot-instructions.md` e `.cursor/rules/rors.mdc`, que apontam para o `AGENTS.md`, com a mesma regra de atualização das skills.
- `AGENTS.md` em cada fatia ([ADR 0126](docs/decisoes/0126-agents-md-da-fatia.md)): bloco gerado do `slice.toml` (nível, `depends_on`, `public`) e notas livres do time; criado pelos geradores de fatia, mantido pelo `rors ai sync`, e a etapa `context` do `rors verify` avisa com `RORS-AI-010` quando ele fica para trás.
- `[ai.budgets] max_fn_lines` (60 por padrão) na etapa `budgets` do `rors verify` ([ADR 0125](docs/decisoes/0125-orcamento-de-tamanho-de-funcao.md)): aviso `RORS-AI-016` para funções de `src/` mais longas que o orçamento; testes não contam.
- Etapa `budgets` no `rors verify` ([ADR 0124](docs/decisoes/0124-orcamento-de-tamanho-de-arquivo.md)): avisa com `RORS-AI-015` quando um `.rs` de `src/` passa de `[ai.budgets] max_file_lines` (400 por padrão; `0` desliga). Nunca falha.
- `[ai.skills] disable` no `rors.toml` ([ADR 0123](docs/decisoes/0123-skills-desligadas.md)): as skills listadas saem de `rors ai skills` e dos prompts do `rors mcp`, e o `rors ai sync` apaga a cópia instalada que não foi editada à mão (ação `remove`).
- `[ai.mcp.tools] disable` no `rors.toml` ([ADR 0122](docs/decisoes/0122-ferramentas-mcp-desligadas.md)): as ferramentas listadas somem do `tools/list` do `rors mcp`, e a chamada direta é negada com `RORS-AI-014` e auditada como `denied`.
- `action = "<nome>"` nas regras de `[[security.rate_limit.rules]]` ([ADR 0121](docs/decisoes/0121-limite-por-action.md)): a regra vale só para o método e a rota da action, com a mesma precedência do roteador.
- `penalty = "exponential"` nas regras de `[[security.rate_limit.rules]]` ([ADR 0120](docs/decisoes/0120-penalidade-exponencial.md)): o estouro bloqueia a chave por uma janela, e cada novo estouro dobra o bloqueio, até 24 h.
- Relatório de violações da CSP ([ADR 0119](docs/decisoes/0119-relatorio-de-violacoes-da-csp.md)): a CSP leva `report-uri /_rors/csp-report`, e o endpoint registra a diretiva, a origem bloqueada e o path da página no log `rors.csp` e em `rors_csp_violations_total{directive}`. `security.headers.csp_report_path` muda o caminho; vazio desliga.
- `security.headers.trusted_types` ([ADR 0118](docs/decisoes/0118-trusted-types.md)): acrescenta `require-trusted-types-for 'script'` à CSP; desligado por padrão.
- `Permissions-Policy` em toda resposta ([ADR 0117](docs/decisoes/0117-permissions-policy.md)), negando câmera, microfone, localização, sensores, pagamento e USB por padrão; configurável em `security.headers.permissions_policy`. **Incompatível** para quem usa esses recursos: libere-os na chave (ex.: `geolocation=(self)`).
- `join_load(..).with(..)` ([ADR 0116](docs/decisoes/0116-join-load-com-with.md)): o join e as associações do `with` para os mesmos Records, com `loaded()` em `(alvo do join, carregado)`.
- `join_load` para `has_one` ([ADR 0115](docs/decisoes/0115-join-load-has-one.md)): `Author::query().join_load(authors::latest_post)` traz a primeira linha associada, na ordem e no escopo da associação, no mesmo `SELECT`. O `JoinQuery` passa a ser `JoinQuery<R, A>`, com a trait `JoinLoad`.
- `rors server --no-worker` ([ADR 0114](docs/decisoes/0114-rors-server-no-worker.md)): desliga o worker de jobs embutido (`jobs.worker_in_server`) nesta execução, também com `--no-watch`.
- `RORS-SEC-001` ([ADR 0113](docs/decisoes/0113-isencao-de-csrf-com-sessao.md)): a aplicação não sobe quando `[[security.csrf.skip]]` cobre uma action que muda estado e recebe `Session` ou `CsrfField`. **Incompatível** para quem tinha essa combinação: estreite a isenção ou tire a sessão da action.
- `rors_jobs_enqueued_total`, `rors_jobs_failed_total` e `rors_jobs_duration_seconds` no `/metrics`, por fila e job ([ADR 0112](docs/decisoes/0112-contadores-de-jobs.md)): contados no processo que enfileira ou executa; as tentativas aparecem com `jobs.worker_in_server`.
- `db_client_operation_duration_seconds{db_operation_name}` no `/metrics` ([ADR 0111](docs/decisoes/0111-duracao-das-operacoes-no-banco.md)): histograma da duração das consultas por operação (`SELECT`, `INSERT`, `UPDATE`, `DELETE`, `OTHER`), com os baldes do OpenTelemetry para banco.
- `rors verify --impact[=ref]` ([ADR 0110](docs/decisoes/0110-verify-impact.md)): a etapa `test` roda só os testes afetados desde a referência Git, pelas regras do `rors impact`; também no argumento `impact` da ferramenta `verify` do MCP.
- Token contra CSRF em formulários HTML ([ADR 0109](docs/decisoes/0109-token-csrf-em-formularios.md)): o extrator `rors::CsrfField` gera o campo oculto `_csrf_token`, que o middleware aceita num corpo `application/x-www-form-urlencoded` e tira do corpo antes da action; formulário acima de 2 MiB é `413` com `RORS-SEC-008`.
- Funções de janela na projeção ([ADR 0108](docs/decisoes/0108-funcoes-de-janela.md)): `row_number()`, `rank()`, `dense_rank()` e agregações com `.over(partition_by(..).order(..))` ou `.over(order_by(..))`, sem agrupar as linhas.
- `QueryOf::join_load(belongs_to)` ([ADR 0107](docs/decisoes/0107-join-load.md)): carrega o alvo de um `belongs_to` no mesmo `SELECT`, com `LEFT JOIN`, e devolve o mesmo `With<R, T>` do `with`, com `all`, `first` e `paginate`.
- Preload filtrado ([ADR 0106](docs/decisoes/0106-preload-filtrado.md)): `.with(authors::posts.filter(..).order(..).limit_per(n))` carrega só as linhas associadas que passam no filtro, além do escopo da associação, numa consulta por nível.
- `QueryOf::cursor_page_by(coluna, Sort::Asc | Sort::Desc, after, limit, &db)` ([ADR 0105](docs/decisoes/0105-cursor-por-outra-coluna.md)): paginação por cursor na ordem de outra coluna (texto, inteiro, `Timestamp`, `Date` ou `Id`), com o `id` no empate; consulta com `order` é recusada com `RORS-DB-036`.
- `rors generate data_migration <Nome>` ([ADR 0104](docs/decisoes/0104-generate-data-migration.md)): cria a migration de dados em `db/data_migrations/`, registra o módulo e liga a pasta em `src/lib.rs` na primeira vez; a função gerada devolve `RORS-DB-035` até ser escrita. Também no MCP (`kind: "data_migration"`).
- Migrations de dados ([ADR 0103](docs/decisoes/0103-migrations-de-dados.md)): `#[data_migration("AAAAMMDDhhmmss_nome")]` processa um lote por chamada, numa transação que também grava o cursor em `rors_data_migrations`; `db data` (e `rors db data`) roda as pendentes, retomando do cursor após uma falha (`RORS-DB-033`), e `db data status` mostra o progresso. Um cursor que não avança é `RORS-DB-034`.
- `rors db lint` confere as migrations contra os Records ([ADR 0102](docs/decisoes/0102-lint-de-records.md)): um Record que ainda lê uma coluna ou tabela apagada ou renomeada pelas migrations é erro (`record_reads_removed_column`).
- `m.add_index_concurrently` e `m.add_unique_index_concurrently` ([ADR 0101](docs/decisoes/0101-indice-concorrente.md)): `CREATE INDEX CONCURRENTLY` no PostgreSQL, sem bloquear as escritas, numa migration que roda fora de transação; se a criação falha, o índice inválido é apagado. O lint deixa de apontar esses índices como risco.
- `.with(authors::posts.limit_per(n))` ([ADR 0100](docs/decisoes/0100-limit-per.md)): no máximo N linhas associadas por Record, na ordem e no escopo da associação, numa consulta só (`ROW_NUMBER() OVER (PARTITION BY …)`). O `with` de `has_one` passa a trazer do banco só a primeira linha de cada Record.
- Carregamento antecipado aninhado ([ADR 0099](docs/decisoes/0099-preload-aninhado.md)): `.with(posts::author.then(authors::posts))` carrega as associações dos Records carregados, uma consulta por nível, com o mesmo formato tipado (`With<T, _>`).
- `query.for_update()` e `query.skip_locked()` ([ADR 0097](docs/decisoes/0097-for-update.md)): travam as linhas lidas até o fim da transação (`FOR UPDATE [SKIP LOCKED]` no PostgreSQL); fora de uma transação, a consulta falha com `RORS-DB-032`.
- `query.explain(&db)` ([ADR 0096](docs/decisoes/0096-explain.md)): o plano que o banco escolheria para a consulta (`EXPLAIN QUERY PLAN` no SQLite, `EXPLAIN` no PostgreSQL), sem executá-la.
- `m.sql_for(Dialect::Postgres, up, down)` nas migrations ([ADR 0095](docs/decisoes/0095-sql-por-dialeto.md)): SQL que só roda num banco, na aplicação e no rollback, para extensões e índices específicos sem perder o SQLite no desenvolvimento.
- `col.in_query(consulta, coluna)` ([ADR 0094](docs/decisoes/0094-in-query.md)): filtra pelos valores de outra consulta numa só ida ao banco (`IN (SELECT …)`), com os tipos conferidos na compilação e `NULL` fora do conjunto, também com `.not()`.
- `count(col)` e `count_distinct(col)` ([ADR 0093](docs/decisoes/0093-count-distinct.md)): agregações da projeção e do `having`, e `query.count_distinct(col, &db)` para a consulta inteira; `NULL` não conta.
- `having` nas consultas agrupadas ([ADR 0092](docs/decisoes/0092-having.md)): `.having(count_star().ge(2))` filtra os grupos, com `eq`, `ne`, `gt`, `ge`, `lt` e `le` nas agregações e condições somadas com `AND`.
- `group_by` e agregações na projeção ([ADR 0091](docs/decisoes/0091-group-by.md)): `query.select((col, count_star(), sum(c), avg(c), min(c), max(c))).group_by(col)` devolve uma linha por grupo, com tipos conferidos na compilação; uma coluna solta fora do grupo é recusada nos dois bancos (`RORS-DB-031`).
- Projeções tipadas ([ADR 0090](docs/decisoes/0090-projecoes-tipadas.md)): `query.select(col)` → `Vec<T>` e `query.select((a, b))` (até 4 colunas) → `Vec<(A, B)>`, com `.all` e `.first` e os filtros, a ordem e os limites da consulta.
- `Record::insert_all(changesets, &db)` ([ADR 0089](docs/decisoes/0089-insert-all.md)): inclusão em massa que valida todos antes (erros por posição, `"2.email"`), grava em lotes de até 1000 linhas com `RETURNING` e, com o pool, numa transação própria (tudo ou nada).
- `Record::upsert(changeset).on_conflict(col).save(&db)` ([ADR 0088](docs/decisoes/0088-upsert.md)): inclui ou altera pela chave única num só `INSERT … ON CONFLICT … DO UPDATE`, com o changeset validado, `.update(..)` opcional, chaves compostas em tupla e `RORS-DB-030` para uso errado.
- `QueryOf::batches(n)` ([ADR 0087](docs/decisoes/0087-lotes.md)): `while let Some(lote) = lotes.next(&db).await? { … }` percorre a consulta em lotes de até `n` linhas pelo `id`, sem `OFFSET`, com `&db` ou `&mut tx`.
- Agregações no query builder ([ADR 0086](docs/decisoes/0086-agregacoes-simples.md)): `sum` (`i64` ou `f64`), `avg` (`f64`), `min` e `max` (no tipo da coluna), com os filtros da consulta e `None` sem linhas; as traits seladas `Numeric` e `Ordered` conferem a coluna na compilação.
- `QueryOf::update_all([col.set(v), col.increment(n), col.decrement(n)], &db)` ([ADR 0085](docs/decisoes/0085-update-all.md)): alteração em massa num só `UPDATE`, com atribuições tipadas e contadores somados no banco; sem filtro é recusado (`RORS-DB-028`, use `update_all_rows`), e atribuições vazias, repetidas ou no `id` dão `RORS-DB-029`.
- `rors_db_n_plus_one_total{http_request_method,http_route}` no `/metrics` ([ADR 0084](docs/decisoes/0084-contador-de-n-mais-1.md)): conta os N+1 que o detector marca por rota modelo, quando `database.n_plus_one` está em `warn` ou `raise`.
- `rors impact [arquivos…] [--diff [ref]] [--json]` ([ADR 0083](docs/decisoes/0083-rors-impact.md)): mostra, sem compilar, as fatias alteradas e as que dependem delas (pelo grafo do `rors check boundaries`), suas rotas, os testes de integração e os comandos que os rodam; arquivos compartilhados afetam todas as fatias e documentação não afeta nenhuma. `rors test --impact[=ref]` roda só esses testes.
- `scope` e `order` em `has_many` e `has_one` ([ADR 0082](docs/decisoes/0082-escopo-e-ordem-de-associacoes.md)): `has_many(Post, name = "drafts", scope = "drafts", order = "title desc")` aplica o escopo (função `fn(QueryOf<T>) -> QueryOf<T>` do alvo) e a ordem, conferidos na compilação, na navegação, no `.with(..)` e, o escopo, em `has`/`exists`.
- `has_many(Tag, through = Tagging)` ([ADR 0081](docs/decisoes/0081-has-many-through.md)): associação muitos-para-muitos por um Record de junção, com as chaves `fk` e `target_fk` conferidas na compilação. Gera a navegação `post.tags()` (uma `QueryOf<Tag>`, cada alvo uma vez), o descritor `posts::tags` (`HasManyThrough`) com `has`, `exists` e o `.with(posts::tags)` em duas consultas. A introspecção mostra `kind = "has_many_through"`.
- Prioridade de jobs ([ADR 0080](docs/decisoes/0080-prioridade-de-jobs.md)): `#[job(priority = N)]`, de -100 a 100 (padrão 0), faz o worker reservar primeiro os jobs de maior prioridade entre os prontos da mesma fila. A coluna vem de uma migration com `rors::jobs::add_job_priority(m)`; sem ela, jobs sem prioridade seguem como antes, um job com prioridade falha ao enfileirar (`RORS-JOB-005`) e o worker não começa (novo código `RORS-JOB-008`).
- `#[scopes]` ([ADR 0079](docs/decisoes/0079-escopos-encadeaveis.md)), em `rors::record` e no prelúdio: no `impl` do Record, cada função que recebe e devolve `QueryOf<Self>` vira também um método encadeável de `QueryOf<Record>` pela trait `<Record>Scopes` (`Ticket::query().in_state(s).never_reopened().all(&db)`).
- `rors check i18n [--json]` ([ADR 0078](docs/decisoes/0078-check-i18n.md)): lê os `.ftl` sem compilar e aponta arquivo inválido (`RORS-I18N-002`), mensagem que falta em algum idioma (novo código `RORS-I18N-006`, erro) e mensagem que não aparece em `src/` nem em `web/src/` (novo código `RORS-I18N-007`, aviso). `rors_contract::ftl_catalog` lê as chaves de cada idioma.
- Idioma da requisição por `?locale` e pela preferência na sessão ([ADR 0077](docs/decisoes/0077-idioma-por-query-e-sessao.md)): o extrator `Locale` passa a seguir `?locale=en` (chave `i18n.query_param`), depois o idioma gravado na sessão com `locale.remember(&session)` (chave `i18n.session_key`), depois o `Accept-Language`. Valores que não são idiomas carregados são ignorados; vazio desliga cada passo, e `remember` com a sessão desligada responde o novo código `RORS-I18N-005`. Uma resposta que usa `Locale` passa a levar `Vary: Accept-Language`, para que um cache compartilhado guarde uma versão por idioma.
- Enums gravados como texto ([ADR 0076](docs/decisoes/0076-enums-gravados-como-texto.md)): `#[derive(DbEnum)]` (`rors::record::DbEnum`, também no prelude) faz de um enum sem dados um campo de Record e de changeset, gravado em snake_case numa coluna `string`; um valor fora da lista é `RORS-DB-003`. Os geradores aceitam `'status:enum{draft,published}'`: enum `<Record><Campo>` em `records.rs`, factory, teste e `<select>` no formulário do scaffold; o `rors g api` relê o enum.
- Limite de texto nos geradores e na DSL de migration: `name:string:120` vira `t.string("name").limit(120)` (`VARCHAR(120)` no PostgreSQL), `length(max = 120)` no changeset e `maxLength` no formulário do scaffold; `Column::limit(n)` vale só para `string`, de 1 a 10.485.760. Os exemplos dos testes e das factories geradas cabem no limite.
- Documento OpenAPI 3.1 ([ADR 0075](docs/decisoes/0075-documento-openapi.md)): o `#[action]` lê da assinatura o corpo (`Json<T>`/`Body<T>`), a query, o caminho, o `BearerToken` e a resposta; as actions em `/api` viram `GET /api/openapi.json` (chave `web.openapi_path`, vazio desliga; servido em `development` e `test`, e nos demais ambientes só com `web.openapi_public = true`, porque publica o `///` das actions e dos contratos) e o `openapi.json` que o `rors contracts` grava e o `--check` confere. O `rors g api` gera o `ListParams` com `Contract` e o `///` de cada action, que vira o `summary`.
- JSON Schema dos contratos ([ADR 0074](docs/decisoes/0074-json-schema-dos-contratos.md)), etapa 1 do OpenAPI 3.1: o `#[derive(Contract)]` gera também `Contract::schema()` (dialeto 2020-12, com `$ref` para `#/components/schemas/<Nome>`, formatos de inteiro, `null` por tipo e `description` vinda do `///`), `TsType::json_schema()` cobre os tipos do Rust e do `rors-record` (`Id`, `Timestamp`, `Date`, `Paginated`, `CursorPage`) e `rors_contract::schema::components` monta o `components.schemas`.
- Tokens de API pessoais ([ADR 0073](docs/decisoes/0073-tokens-de-api.md)): o extrator `rors::BearerToken` lê `Authorization: Bearer` (RFC 6750), com `401` e `WWW-Authenticate: Bearer` para um token malformado, e `AppError::with_www_authenticate`. `rors generate api-tokens` (e `kind: "api_tokens"` no MCP), depois do `auth`, gera a tabela `api_tokens` (só o SHA-256), `POST/GET /api_tokens`, `DELETE /api_tokens/{id}` e `GET /api_tokens/current`, com tokens `rors_pat_…` que vencem, são gerenciados só pela sessão e deixam de valer na troca de senha, e `current_api_user`. O `rors generate api` passa a aceitar o token nas actions com login quando o projeto tem os tokens.
- Paginação por cursor ([ADR 0072](docs/decisoes/0072-paginacao-por-cursor.md)): `QueryOf::cursor_page(after, limit, &db)` devolve `CursorPage<T>` (`{"items", "limit", "next_cursor"}`) na ordem do `id`, sem `COUNT(*)` nem `OFFSET`, e sem repetir ou perder linhas entre chamadas. Cursor inválido é `422` com o novo código `RORS-DB-026`; uma consulta com `order` é recusada com `RORS-DB-027`. O `rors generate api` passa a gerar a lista com `?cursor=` e `?limit=`; APIs já geradas não mudam.
- `examples/ecommerce/Dockerfile.repo`: a imagem do e-commerce de referência construída a partir da raiz do repositório, que tem o `crates/rors` e o `Cargo.lock` do workspace, com `Dockerfile.repo.dockerignore` sem segredos nem builds. Corrige a lacuna 6 do ADR 0066.
- `rors generate scaffold <Record> campos… --owner` ([ADR 0071](docs/decisoes/0071-scaffold-com-dono.md)), também `"owner": true` no `generate` do MCP: cada registro é do usuário logado. O dono (`user:references`) vem da sessão, nunca do corpo (`<Record>Input` com `into_form(&user)`); a lista mostra só os registros do usuário; a policy `manage_<record>(user, registro)` já vem escrita, comparando o dono. Exige `rors generate auth`. O `rors generate api` desse Record gera a API com as mesmas regras (login em todas as rotas, lista do usuário, policy com o registro). Corrige a lacuna 7 do ADR 0066.
- `rors::Body<T>` ([ADR 0070](docs/decisoes/0070-body-depois-da-autorizacao.md)): extrator que lê o corpo JSON e só o interpreta em `body.parse()?`, depois do `authorize!`, para que quem não tem permissão receba `403`, e não `422` com os nomes dos campos. O `rors generate scaffold` e o `rors generate api` passam a gerar o `create` e o `update` assim. Corrige a lacuna 4 do ADR 0066.
- `rors db console [--write] [--env]` e `<app> db console` ([ADR 0069](docs/decisoes/0069-db-console.md)): abre o `psql` ou o `sqlite3` com a conexão do app. A senha vai em `PGPASSWORD`, nunca na linha de comando; fora de `development` e `test`, o console abre somente leitura, salvo `--write`. Cliente ausente ou SQLite em memória saem com o novo código `RORS-DB-025`.
- `rors check sql [--json] [--env]` e `<app> check sql` ([ADR 0068](docs/decisoes/0068-check-sql.md)): cada `sql!` é registrada na compilação e o comando a prepara no banco, sem executar, com `arquivo:linha` e a mensagem do banco para cada recusa (novo código `RORS-SQL-008`). Falha de conexão sai com `RORS-DB-003`. `DatabaseAdmin` ganha `check_sql`, com implementação padrão.
- Factories geradas ([ADR 0067](docs/decisoes/0067-factories-geradas.md)): o `rors generate model`, o `resource` e o `scaffold` acrescentam a `db/seeds/factories.rs` o `<record>_form(n)`, um changeset com dados fictícios válidos, e o `create_<record>(n, exec)`, que o grava. Testes e seeds criam linhas com uma chamada, passando pelas validações da aplicação.
- `TestApp::client()` devolve um `TestClient` com sessão: guarda os cookies das respostas, como um navegador, e devolve o `XSRF-TOKEN` em `X-XSRF-TOKEN`, como o cliente do Inertia, para testar o que exige login sem montar cookies à mão (`get`, `delete`, `post_json`, `put_json`, `patch_json`, `request` e `cookie`). Cada cliente tem os próprios cookies.
- Marco M6.20, firewall e node exporter no `rors deploy onprem --bootstrap` ([ADR 0065](docs/decisoes/0065-firewall-e-node-exporter-no-bootstrap.md)): `[onprem.firewall]` (`tool = "ufw"` ou `"firewalld"`, `ssh_port`, `ports`, `activate`) libera só o SSH e as portas públicas (80 e 443 com `[onprem.proxy]`, senão a porta do app), sem apagar regras existentes, e ativa o firewall só com `activate = true`; o script para se a conexão SSH do bootstrap usa outra porta. A política vem do repositório e só é aplicada com `--accept-firewall <sha256>`, mostrado pelo `--dry-run` (e no campo `firewall` do `--dry-run --json`). `[onprem.node_exporter]` (`allow_from`, `port`) exige o firewall, recusa redes amplas (mais que `/8` ou `/32`) e instala ou habilita o node exporter da distribuição, com a porta aberta só para as redes do Prometheus e só com a entrada negada por padrão.
- Marco M6.19, ACME no `rors-proxy` ([ADR 0064](docs/decisoes/0064-acme-no-proxy.md)): `acme = true` no app, no lugar de `tls_cert` e `tls_key`, e a seção `[acme]` (`directory`, `contact`, `terms_of_service_agreed`, `dir`, `renew_before`, `check_interval`, `ca_roots`) fazem o proxy pedir o certificado por HTTP-01, respondendo o desafio na própria porta 80, e renová-lo 30 dias antes do vencimento, com troca sem reiniciar. A conta e as chaves ficam em pastas `0700` e arquivos `0600`. Uma falha mantém o certificado em uso, é registrada com o novo código `RORS-PROXY-006` e espera `check_interval`, o dobro a cada falha seguida (até 24 h), antes de tentar de novo; a renovação usa a menor folga entre `renew_before` e um terço da vida do certificado; um app ACME sem certificado utilizável fica sem HTTPS sem impedir os demais. Novas dependências do `rors-proxy`: `instant-acme`, `x509-parser` e `webpki-roots`.
- Marco M6.18, recarga dos certificados do `rors-proxy` sem reiniciar ([ADR 0063](docs/decisoes/0063-recarga-de-certificados-no-proxy.md)): `SIGHUP` (`systemctl reload rors-proxy`) relê o certificado e a chave de cada app com as conferências do início (`RORS-PROXY-001`) e troca todos de uma vez; com erro, os certificados em uso continuam e o log diz o app e o arquivo. A unidade do `rors-proxy unit` ganha `ExecReload`, e a API, `Proxy::cert_reloader()` e `CertReloader`. O `SIGHUP` é tratado desde o início do processo, também sem HTTPS, e nunca encerra o proxy.

- `rors-bench-allocs` ([ADR 0062](docs/decisoes/0062-alocacoes-por-requisicao.md)): alocações e bytes por requisição nas pilhas do `rors-bench` (`axum`, `rors`, `rors-minimo`), contados com o `dhat` como alocador global num binário separado, `--profile` com o perfil por ponto de alocação e teto de alocações acima do Axum puro no teste de fumaça. Linha de base: cerca de 56 alocações por requisição.


- Modificador `default=<valor>` nos campos dos geradores ([ADR 0007](docs/decisoes/0007-geradores-de-dados.md)): `rors g migration AddStockToProducts stock:integer:default=0` gera `t.integer("stock").default(0)`, e a coluna nova `NOT NULL` com padrão deixa de exigir `:null`. Vale para `string`, `text`, `integer`, `bigint`, `float` e `boolean`, com o valor conferido contra o tipo.

- Ferramentas MCP `db_setup` e `db_seed` ([ADR 0053](docs/decisoes/0053-ciclo-de-vida-do-banco.md), [ADR 0009](docs/decisoes/0009-servidor-mcp-do-projeto.md)): `db setup` (criar o banco se faltar, migrar e rodar os seeds) e `db seed` no banco de desenvolvimento, com o relatório `--json` do app e as mesmas travas do `db_migrate` (perfil `develop`, só `development`, recusa com `RORS__DATABASE*` ou `RORS_ROOT` no ambiente, `RORS-AI-005`). `db drop` e `db reset` continuam fora do MCP.

- Marco M6.17, `rors deploy onprem --bootstrap` ([ADR 0058](docs/decisoes/0058-bootstrap-do-host.md)):
  - `--bootstrap --admin <usuário> [--dry-run] [--json]` prepara cada host de `[onprem] hosts` antes do primeiro deploy, conectando como root ou com `sudo -n`;
  - script idempotente: usuário de sistema do app, `<path>/releases` (e `slots` com o proxy) do usuário do deploy, `/etc/<app>/env` vazio com `0600`, unidades de `deploy/systemd/` que faltam, regra do sudoers conferida por `visudo -cf` em `/etc/sudoers.d/rors-<app>` e `systemctl enable`;
  - nunca sobrescreve nem troca o dono do que existe, e recusa links no lugar de pastas: o que difere do gerado é mantido e aparece como `aviso`;
  - só envia as unidades com os nomes gerados, embutidas no script, e só com as diretivas geradas, sem contar comentários (`--accept-units <sha256>` aceita só o conteúdo revisado no `--dry-run`); recusa unidades com caracteres de controle; recusa nomes de conta de sistema como app e `path` em pastas de sistema;
  - o `--json` traz `changes` por host e o `--dry-run` mostra as unidades e o script sem conectar.

- Marco M3.6, `[architecture]` e `slice.toml` gerado ([ADR 0057](docs/decisoes/0057-architecture-e-slice-toml-gerado.md)):
  - `architecture.enforce_boundaries` no `rors.toml`: `true` faz a violação de fronteira falhar o `rors verify` sempre, `false` a deixa como aviso mesmo no CI e, sem a chave, vale o comportamento do M3.5;
  - `architecture.default_slice_level` (1 a 5) dá o `level` do `slice.toml` que os geradores de fatia (`rors new`, `generate slice`, `model`, `resource`, `scaffold` e `auth`) passam a criar, com `depends_on` e `public` comentados;
  - as duas chaves são lidas só do `rors.toml`; valor inválido falha fechado com o código novo `RORS-ARCH-007`;
  - o `rors new` grava `[architecture] enforce_boundaries = true`.

- RoRs-Bench, critério de saída do MVP ([ADR 0061](docs/decisoes/0061-rors-bench-de-produtividade.md)):
  - `rors-bench ai --rors <binário> --rors-path <crates/rors> (--validate | --agent "<comando>") [--task <id>]… [--timeout <segundos>] [--target-dir DIR] [--keep] [--json]`;
  - tarefas em `crates/rors-bench/tasks/<id>/` com `task.toml` (pedido, comandos de preparação e da solução de referência), arquivos de `setup/` e `reference/` e testes ocultos em `hidden.rs`; sucesso é `rors verify` verde e testes ocultos aprovados;
  - `--validate` confere a suíte (sem solução os testes ocultos falham, com a referência a tarefa passa); `--agent` roda o comando com o pedido na entrada padrão e em `RORS_BENCH_PROMPT` e informa a taxa de sucesso, o tempo e as zonas protegidas alteradas;
  - `[[reference_edit]]` no `task.toml` troca um trecho único num arquivo da solução de referência, com um `*` no nome para arquivos com data, como migrations;
  - cinco tarefas válidas, uma por tipo do docs/14: `endpoint-mais-barato`, `bug-parcelas`, `campo-estoque`, `n-mais-um-catalogo` (o detector de N+1 do framework acusa o problema) e `renomear-coluna` (os dados sobrevivem a reverter e reaplicar a migration). A linha de base com agentes de verdade ainda não foi publicada.
- Tempos do fluxo de desenvolvimento, critérios de saída do MVP ([ADR 0059](docs/decisoes/0059-medicao-do-fluxo-de-desenvolvimento.md)):
  - `rors-bench dx --rors <binário> --rors-path <crates/rors> [--records N] [--restarts N] [--target-dir DIR] [--keep] [--json]` roda o `rors` de verdade num projeto temporário: `new`, `scaffold` de N Records, `db setup`, `contracts` e `server` até o primeiro `200`, depois `g action` com o servidor no ar até a rota nova responder;
  - o relatório traz cada etapa, a soma do CRUD, os reinícios e a mediana, se a compilação começou do zero e as linhas de Rust do projeto;
  - medido: CRUD em 43 s de máquina com a compilação do zero; reinício com mediana de 3,1 s com 10 Records e de 6,2 s com 30 Records, este fora do critério de 5 s.
- Rotas das actions com o tipo apagado ([ADR 0060](docs/decisoes/0060-actions-com-tipo-apagado.md)): o `#[action]` gera uma função local `fn(Request, Ctx) -> ActionFuture` por action, e `erased_route` instancia o maquinário genérico do Axum uma vez só, em vez de uma vez por action. Uma action nova deixa de invalidar o código gerado para todas: o reinício do `rors server` num projeto de 30 Records cai de 6,2 s para 3,7 s, e a primeira compilação do crate da aplicação, de 22,8 s para 10,7 s. Nada muda na escrita das actions.
- Benchmark de overhead, critério de saída do MVP ([ADR 0056](docs/decisoes/0056-benchmark-de-overhead.md)):
  - crate `rors-bench` (não publicada): `cargo run --release -p rors-bench -- [--iterations N] [--json]` mede `GET /ping` e `GET /json` no Axum puro, na pilha padrão do RoRs em `production` e na pilha sem limite de requisições e cabeçalhos de segurança, em processo e numa thread, com média, p50, p99, requisições por segundo e o overhead por rota;
  - toda resposta é conferida (`200`), e 4 096 clientes simulados mantêm o limite padrão ativo sem recusas;
  - linha de base no ADR: cerca de 10 µs por requisição sobre o Axum puro;
  - primeira otimização, para cerca de 8 µs: o nonce da CSP é gerado numa só alocação e compartilhado por `Arc<str>` (`CspNonce`), o Bridge só monta a URL quando há página e o limite de requisições não copia a chave de um cliente conhecido;
  - segunda otimização, para cerca de 5 µs: a pilha padrão e as camadas de métricas, consultas e painel entram num único `tower::ServiceBuilder` e num único `Router::layer`, em vez de uma caixa (`Route`) por camada; a ordem é a mesma, conferida por testes da recusa `429` medida no `/metrics` e da sessão salva depois de um pânico.

- Marco M2.6, `db/schema.rs` e SQL verificado ([ADR 0008](docs/decisoes/0008-schema-e-sql-verificado.md)):
  - `db migrate` e `db rollback` em `development` regeneram `db/schema.rs` por introspecção do banco (SQLite e PostgreSQL) quando o projeto tem `db/migrations/`; nomes vindos do banco que não sejam snake_case ficam de fora do arquivo, que é compilado como Rust; o arquivo é determinístico e usa tipos lógicos (`BigInt`, `Text`, `Varchar(n)`, `Timestamp`…) com `primary_key`, `null`, `unique` e `references`;
  - nova chave `database.dump_schema` (padrão `true`) para desligar a regeneração automática;
  - `db schema [--check] [--json]` no binário da aplicação e na CLI (`rors db schema`): regenera ou confere o arquivo (`RORS-DB-019` se divergir; `RORS-DB-018` se não der para gravar); `db migrate --json` e `db rollback --json` ganham o campo `schema`;
  - `rors::schema! { … }` expande para `pub const SCHEMA: rors::record::Schema`, com `SCHEMA.check::<R>()` para conferir Records em testes;
  - `sql!("…")`: SQL livre validado na compilação contra `db/schema.rs` (instrução única `SELECT`/`INSERT`/`UPDATE`/`DELETE`, tabelas, apelidos, colunas e o tipo dos parâmetros comparados ou gravados em colunas), com `{expressão}` sempre como parâmetro e códigos `RORS-SQL-001` a `RORS-SQL-007`; `sql!(unchecked: "…")` pula a validação;
  - `rors::record::Sql` com `fetch_all`, `fetch_one` (`404` sem linha), `fetch_optional`, `fetch_scalar` e `execute` (unicidade e chave estrangeira como `409`), sobre `&db` ou `&mut tx`;
  - `FromRow` (implementado por todo Record) e `#[derive(Row)]` para structs de resultado;
  - `rors new` cria `db/schema.rs` e o módulo `schema`; o `AGENTS.md` gerado explica o `sql!`;
  - `DatabaseAdmin` ganha o método `schema`, com implementação padrão;
  - `examples/hello`: `GET /categories/stats` (relatório com `JOIN` e `GROUP BY` em `sql!`) e testes do nível 3.

- Marco M3.1, servidor MCP do projeto ([ADR 0009](docs/decisoes/0009-servidor-mcp-do-projeto.md)):
  - `rors mcp`: servidor MCP (JSON-RPC 2.0 por stdio, protocolo 2024-11-05 a 2025-11-25) com as ferramentas `conventions_get`, `routes_list`, `schema_get`, `explain`, `docs_search`, `docs_get` (documentação desta versão, embutida no binário), `verify`, `generate` (`migration`, `model`, `resource`; simulação com o conteúdo dos arquivos por padrão, `apply: true` no perfil `develop`), `db_status` e `db_migrate` (só em `development`);
  - recursos `rors://conventions`, `rors://schema`, `rors://errors/{code}` e `rors://docs/{id}`;
  - perfis de permissão `read` (padrão) e `develop` na chave `ai.permissions.default`, com `--profile` que só restringe; auditoria de cada chamada em `.rors/ai/audit.jsonl`, sem segredos (`ai.mcp.audit`, padrão `true`);
  - `rors_core::errors::CATALOG`: todos os códigos `RORS-*` com resumo, correção e documento, conferidos por teste; `rors explain <código> [--json]`;
  - perfil e auditoria lidos só do `rors.toml`; ferramentas que executam código do projeto não se anunciam como somente leitura e, como as que gravam, são auditadas antes de rodar (falha fechada); argumentos desconhecidos são recusados; `conventions_get` não mostra valores de `[settings]`; `db_migrate` recusa sobrescritas de banco por variável de ambiente; subprocessos com prazo e saída limitada; links simbólicos não são seguidos;
  - códigos novos `RORS-AI-002` a `RORS-AI-009`;
  - `rors verify` interrompe uma etapa que passe de 30 minutos;
  - `rors new` cria `.mcp.json` e o `AGENTS.md` gerado apresenta o servidor.

- Marco M3.2, skills essenciais ([ADR 0010](docs/decisoes/0010-skills-essenciais.md)):
  - skills oficiais `rors-feature`, `rors-crud`, `rors-migration`, `rors-debug` e `rors-security-review` (formato Agent Skills), embutidas no `rors`;
  - `rors new` as instala em `.claude/skills/` e o `AGENTS.md` gerado indica a skill de cada tarefa;
  - personalização em `.rors/ai/skills/<nome>/SKILL.md` (mesmo nome substitui a oficial; skill inválida é ignorada com `RORS-AI-011`);
  - `rors ai sync [--force] [--json]` instala o conjunto efetivo sem sobrescrever edições locais; `rors ai skills [--json]` lista com a origem;
  - `rors mcp` oferece as skills como prompts (`prompts/list`, `prompts/get` com `task`).

- Marco M3.3, memória versionada do projeto ([ADR 0011](docs/decisoes/0011-memoria-versionada.md)):
  - convenções e armadilhas em `.rors/ai/memory/{conventions,gotchas}/*.md`, com `id`, `type`, `scope` (`project`, `slice:<fatia>`, `path:<caminho>`), `refs` (`caminho` ou `caminho#símbolo`), `verified_at` e `author`;
  - `rors ai memory check [--json]`: memórias obsoletas (`RORS-AI-012`) e inválidas (`RORS-AI-013`), com saída `1` se houver alguma;
  - `rors verify` ganha a etapa `memory`, com o novo status por etapa `warning`, que não bloqueia. O status geral continua `passed` ou `failed`;
  - ferramentas MCP `memory_search` e `memory_propose`:
    - `memory_search` faz BM25 local e filtra por escopo. Por padrão traz só memórias revisadas (iguais às do `HEAD`) e atuais, e a resposta avisa que o conteúdo é dado e não instrução;
    - `memory_propose` exige o perfil `develop`, cria arquivo novo no diff, grava o autor `agent:<cliente>` e não grava `verified_at`. As `refs` não podem citar arquivos ocultos, chaves ou credenciais;
  - o `AGENTS.md` gerado apresenta a memória do projeto.

- Marco M4.1, proteções HTTP padrão ([ADR 0012](docs/decisoes/0012-protecoes-http-padrao.md)):
  - nova seção `[security]` (`csrf`, `headers`, `allow_insecure`), com as chaves em `rors config explain`;
  - CSRF sem estado, ligado por padrão:
    - `POST`, `PUT`, `PATCH` e `DELETE` de outra origem (`Sec-Fetch-Site` ou, na falta dele, `Origin` x `Host`) recebem `403` `RORS-SEC-002`;
    - clientes que não são navegadores e `Authorization: Bearer` sem `Cookie` passam;
    - exceções em `security.csrf.trusted_origins` e `[[security.csrf.skip]]` (com `reason` obrigatório);
  - cabeçalhos de segurança em toda resposta:
    - CSP estrita com nonce por requisição (extrator `rors::CspNonce`);
    - `X-Content-Type-Options`, `Referrer-Policy`, `Cross-Origin-Opener-Policy` e, fora de `development` e `test`, HSTS;
  - fora de `development` e `test`, desligar CSRF, os cabeçalhos ou a CSP sem motivo em `[security.allow_insecure]` impede o boot (`RORS-SEC-003`):
    - o motivo precisa estar num arquivo versionado; um que venha de variável de ambiente é ignorado;
    - uma configuração de `[security]` inválida, em qualquer ambiente, também impede o boot (`RORS-SEC-004`);
  - `examples/hello`: a página inicial usa o nonce, e `tests/security.rs` cobre o contrato.

- Marco M4.2, limite de requisições ([ADR 0013](docs/decisoes/0013-limite-de-requisicoes.md)):
  - GCRA em memória local, ligado por padrão com a regra `global` de `300/min` por IP;
  - `[security.rate_limit]` com `trusted_proxies` (IP ou CIDR), `max_keys` e `[[rules]]` (`name`, `path`, `methods`, `key` com `ip`, `path` ou `header:<nome>`, `limit` e `burst`);
  - acima do limite: `429` com `RORS-SEC-005`, `Retry-After`, `RateLimit-Policy` e `RateLimit`;
  - `X-Forwarded-For` só conta quando a conexão vem de um proxy confiável, e o `serve` passa a fornecer o IP da conexão;
  - desligar fora de `development` e `test` exige `security.allow_insecure.rate_limit` (`RORS-SEC-003`), e regras inválidas impedem o boot (`RORS-SEC-004`).

- Marco M4.3, senhas com Argon2id ([ADR 0014](docs/decisoes/0014-senhas-argon2id.md)):
  - crate novo `rors-auth`, reexportado como `rors::auth`, com `Password`, `PasswordHash`, `Passwords` e `Verification`;
  - `App::builder().passwords()` monta o serviço no boot, e a action usa `ctx.passwords()` (`RORS-AUTH-004` sem o registro);
  - `[security.password]` (`memory_kib`, `iterations`, `parallelism`, `max_concurrent`), com o padrão da OWASP (19 MiB, 2 iterações, 1 via). Fora de `development` e `test`, parâmetros abaixo do mínimo da OWASP impedem o boot (`RORS-SEC-006`);
  - `verify` devolve `Valid`, `ValidNeedsRehash` (hash com outros parâmetros: grave um novo) ou `Invalid`; `verify_unknown_user` gasta o mesmo tempo quando a conta não existe; `hash_async` e `verify_async` rodam fora das threads assíncronas, no máximo `max_concurrent` ao mesmo tempo (padrão: número de CPUs); um hash guardado com custo acima de 4 vezes o atual, ou `argon2d`, é recusado sem cálculo;
  - a senha não aparece em `Debug`, é apagada da memória e tem limite de 1024 bytes; códigos novos `RORS-AUTH-001` a `RORS-AUTH-004`.

- Marco M4.4, Bridge no servidor ([ADR 0015](docs/decisoes/0015-bridge-servidor.md)):
  - `rors::Page::new(componente, props)`: a primeira visita recebe o shell HTML com a página num `<script data-page type="application/json">` (formato do Inertia 3), e as navegações com `X-Inertia` recebem o JSON da página (compatível com o `@inertiajs/react`);
  - versão dos assets com `409` e `X-Inertia-Location`, recargas parciais (`X-Inertia-Partial-Data` e `-Except`), prop `errors` sempre presente e `302` → `303` depois de `PUT`, `PATCH` e `DELETE`;
  - seção `[frontend]` (`kind`, `entry`, `build_dir`, `dev_server`, `root_id`, `lang`): scripts do servidor de desenvolvimento do Vite (só em `development` e `test`, com a origem dele na CSP) ou do manifest do `vite build`; só `<build_dir>/assets/` é servida, em `/build/assets/`, com cache imutável e sem arquivos ocultos, e `build_dir` precisa ficar dentro da raiz do projeto; todo script leva o nonce da CSP;
  - as páginas acrescentam `X-Inertia` ao `Vary` e, sem `Cache-Control` da action, levam `private, no-cache`;
  - códigos novos `RORS-VIEW-001` a `RORS-VIEW-004`; `examples/hello` ganha `GET /painel` e `tests/bridge.rs`.

- Marco M4.5, contratos TypeScript ([ADR 0016](docs/decisoes/0016-contratos-typescript.md)):
  - crate novo `rors-contract`; `#[derive(Contract)]` (em `rors::Contract` e no prelude) declara o tipo em `contracts.ts` como o serde o escreve em JSON: `rename_all`, `rename`, `skip`, `skip_serializing`, `skip_serializing_if` (campo opcional) e `transparent`, `///` como JSDoc e `#[contract(rename = "Nome")]`; outras opções do serde que mudam o JSON são erro de compilação;
  - `TsType` para os tipos da biblioteca padrão (floats como `number | null`, porque `NaN` vira `null`) e para `Id`, `Timestamp`, `Date` e `Paginated`; campo sem tipo TypeScript não compila;
  - `routes.ts`: uma função por action, agrupada pelo nome (`routes.products.show({ id })`), com parâmetros tipados e codificados (`.` e `..` são recusados), que devolve `{ url, method }`;
  - `rors contracts [--check] [--json]` (e `contracts` no binário da aplicação) grava ou confere os arquivos em `frontend.generated_dir` (padrão `web/src/generated`); `App::typescript()` devolve os arquivos sem gravar;
  - códigos novos `RORS-CONTRACT-001` a `RORS-CONTRACT-005`.

- Marco M4.6, frontend no `rors new` ([ADR 0017](docs/decisoes/0017-frontend-no-rors-new.md)):
  - o preset `fullstack` (padrão) cria `web/` com React 19, Vite 8, Tailwind 4, TypeScript estrito e `@inertiajs/react` 3 (`main.tsx` com o nonce da CSP, `pages/Home.tsx`, `contracts.ts` e `routes.ts` já gerados); a página inicial é uma `Page` com `HomeProps` (`Contract`);
  - `rors.toml` com `[frontend] kind = "react"`; `frontend.dev_server` em `development` e `test`; `.gitignore` com `web/node_modules` e `public/build`; `.gitattributes` com `eol=lf` para os arquivos gerados; seção de frontend no `AGENTS.md`;
  - `rors verify` ganha as etapas `contracts` (`contracts --check`, sem gravar; arquivos desatualizados são aviso) e `web` (`npm run typecheck`; sem `node_modules` ou sem npm é aviso, e falha com a variável `CI` definida) em projetos com `web/package.json`;
  - skill `rors-page` embutida.
  - `rors new` sem `--preset` passa a criar `web/`; para um projeto sem frontend, use `--preset api`.

- Marco M4.7, sessões e token contra CSRF ([ADR 0018](docs/decisoes/0018-sessoes-e-token-csrf.md)):
  - `rors::Session` (extrator, no prelude): `subject`, `is_authenticated`, `get`, `insert`, `remove`, `login` (troca o token e o segredo do CSRF), `logout` e `revoke_subject`;
  - token opaco de 256 bits no cookie `__Host-rors_session` (`HttpOnly`, `Secure`, `SameSite=Lax`, `Path=/`); o armazenamento guarda só o SHA-256; expiração por `idle_timeout` e `max_age`;
  - `rors::session::SessionStore` (`load`, `create`, `update` só se existir, `delete`, `delete_subject`) com `MemoryStore` por padrão (limite `max_memory_sessions`, que descarta expiradas e anônimas primeiro); outro armazenamento com `.provide::<dyn SessionStore>(..)`;
  - valores da sessão até 4 KiB; respostas que gravam a sessão ou o segredo do CSRF levam `Cache-Control: no-store`, e as que leem a sessão, `Vary: Cookie`;
  - camadas 3 e 4 do CSRF: segredo no cookie `__Host-rors_csrf`, token mascarado (novo a cada página) no cookie `XSRF-TOKEN`, exigido em `X-XSRF-TOKEN` ou `X-CSRF-Token` nas requisições que mudam estado e trazem os cookies da aplicação;
  - seção `[security.session]` (`cookie_name`, `secure`, `same_site`, `idle_timeout`, `max_age`, `max_memory_sessions`) e chaves `security.csrf.token`, `cookie_name` e `secret_cookie_name`;
  - códigos novos `RORS-SEC-007` e `RORS-AUTH-005` a `RORS-AUTH-007`; `TestResponse::cookie`; `examples/hello` ganha a fatia `account` e `tests/sessions.rs`.

- Marco M4.8, sessões no banco ([ADR 0019](docs/decisoes/0019-sessoes-no-banco.md)):
  - chave `security.session.store` (`memory`, padrão, ou `database`); com `database`, o `.database()` registra o armazenamento no banco, e sem `.database()` o boot falha (`RORS-SEC-004`);
  - `rors::auth::DbSessionStore` (tabela `rors_sessions`, só o SHA-256 do token), com `purge_expired()` e limpeza das expiradas em segundo plano (na primeira sessão criada depois do boot e a cada 100); dados ilegíveis invalidam a sessão;
  - `rors::auth::create_sessions_table(m)` para a migration da aplicação;
  - `SessionData` implementa `Default`; `examples/hello` ganha a migration `create_rors_sessions` e testes do armazenamento no banco.

- Marco M4.9, `rors generate auth` ([ADR 0020](docs/decisoes/0020-gerador-de-autenticacao.md)):
  - gera a fatia `accounts` no projeto: Record `User` (o hash da senha não sai no JSON nem no `Debug`), `POST /registration`, `POST /session`, `DELETE /session`, `GET /me`, `PUT /password` (encerra todas as sessões da conta) e `current_user(&ctx, &session)`;
  - login sem revelar quais e-mails têm conta (mesma resposta e mesmo custo), rehash transparente que não desfaz uma troca concorrente e senha de 15 caracteres no mínimo; a sessão guarda a `password_version` do login, e uma sessão anterior à troca de senha é recusada;
  - migrations `create_users` e `create_rors_sessions`, `.passwords()` no `src/lib.rs`, `security.session.store = "database"` e limites de `10/min` por IP no login, no cadastro e na troca de senha; configuração já declarada não é trocada (vira aviso);
  - `tests/accounts.rs` com os fluxos; `--dry-run` e `--json`; ferramenta MCP `generate` com `kind: "auth"` (`name` deixa de ser obrigatório no esquema);
  - o `AGENTS.md` gerado e a skill `rors-security-review` apresentam o gerador;
  - os geradores de dados recusam links simbólicos nos caminhos que leem e gravam, e a simulação da ferramenta MCP `generate` não devolve o conteúdo de arquivos de configuração.

- Marco M4.10, `@rors/react` no projeto ([ADR 0021](docs/decisoes/0021-rors-react-no-projeto.md)):
  - o preset `fullstack` do `rors new` grava `web/src/rors/` com `createBridgeApp` (nonce da CSP, layout persistente, barra de progresso), `useForm(route, inicial)` (JSON com o token contra CSRF, erros do `422` em `form.errors.<campo>` e `_form`, `processing`, `isDirty`, `reset`, `submit({ visit, onSuccess })`), `csrfToken()` e `Link`, `router`, `usePage` e `Head` reexportados;
  - aliases `@rors/react` e `@/*` no `tsconfig.json` e no `vite.config.ts`; o `web/src/main.tsx` gerado usa `createBridgeApp`;
  - o `AGENTS.md` gerado e a skill `rors-page` passam a importar de `@rors/react`.

- Marco M4.11, páginas de autenticação ([ADR 0020](docs/decisoes/0020-gerador-de-autenticacao.md), item 6):
  - em projetos com `web/src/rors/`, o `rors generate auth` gera `GET /session/new` e `GET /registration/new` (`AuthPageProps`), as páginas `accounts/SignIn` e `accounts/SignUp` com `useForm` e um teste das duas pelo Bridge; avisa para rodar `rors contracts`.

- Marco M5.1, jobs em segundo plano com a fila no banco ([ADR 0022](docs/decisoes/0022-jobs-no-banco.md)):
  - crate `rors-jobs`, reexportado em `rors::jobs` com as features `sqlite` e `postgres`: `#[derive(Job)]` (`#[job(name, queue, max_attempts)]`), `Perform`, `JobError`, `enqueue(&db | &mut tx)` e `enqueue_in(atraso, …)`, payload JSON de até 64 KiB;
  - tabela `rors_jobs` criada por `rors::jobs::create_jobs_table` numa migration da aplicação; reserva atômica com `FOR UPDATE SKIP LOCKED` no PostgreSQL;
  - tentativas com espera exponencial (até 1 h, com variação), prazo por execução, pânico como falha, retomada de jobs de um worker que caiu e jobs falhos guardados para inspeção;
  - um job bloqueante que ignora o cancelamento mantém a reserva até parar, sem rodar em dobro; no desligamento, os jobs que passam de `jobs.shutdown_timeout` voltam à fila sem gastar a tentativa;
  - seção `[jobs]` (`queues`, `concurrency`, `poll_interval`, `timeout`, `lock_timeout`, `worker_in_server`, `shutdown_timeout`) e `.jobs()` no `AppBuilder`; códigos `RORS-JOB-001` a `RORS-JOB-005`;
  - no binário da aplicação: `worker`, `jobs status [--json]`, `jobs failed [--json]`, `jobs retry <id>`, `jobs discard <id>`, e o worker no `serve` com `jobs.worker_in_server`;
  - porta `JobsAdmin` no `rors-core` e `TestApp::perform_jobs()`;
  - `examples/hello`: `POST /auditoria` enfileira `RecordAudit`; testes no SQLite e, com `RORS_TEST_POSTGRES_URL`, no PostgreSQL.

- Marco M5.2, e-mail ([ADR 0023](docs/decisoes/0023-mailer.md)):
  - crate `rors-mailer`, reexportado em `rors::mailer`: `Mail::new(to, subject)` com `with_text`, `with_html`, `with_to`, `with_from` e `with_reply_to`, validado ao entregar ou enfileirar (endereços, sem quebra de linha em cabeçalhos, assunto, corpo em texto obrigatório, até 50 destinatários e 48 KiB de corpo; `RORS-MAIL-002`);
  - `.mailer()` e `ctx.mailer()`; `deliver` (agora) e `deliver_later(&db | &mut tx)` pelo job `rors.DeliverMail` na fila `mailers`, que passa a fazer parte do padrão de `jobs.queues`;
  - seção `[mailer]` (`delivery`, `from`, `file_dir`, `[mailer.smtp]` com `host`, `port`, `tls`, `username`, `password` sensível e `timeout`); `auto` grava `.eml` em `development`, guarda em memória em `test` (`ctx.mailer().deliveries()`) e recusa os demais ambientes; SMTP com `starttls` ou `tls` verificados, e `none` só em `development` e `test`; códigos `RORS-MAIL-001` a `RORS-MAIL-004`;
  - valores sensíveis que não são URL passam a ser mascarados por inteiro em `config show`;
  - `examples/hello`: `POST /contato` enfileira um e-mail para a loja com o visitante em `Reply-To`.

- Marco M5.3, redefinição de senha por e-mail no `rors generate auth` ([ADR 0024](docs/decisoes/0024-redefinicao-de-senha.md)):
  - chave `app.url` (endereço público, base dos links enviados por e-mail), validada no boot (`https` fora de `development` e `test`; nome de servidor e porta válidos; sem consulta, fragmento, credenciais nem `\`), e `AppSection::public_url()`;
  - `rors::auth::OneTimeToken`: token de uso único com 256 bits, `hash()` (SHA-256) para guardar no banco e `hash_of()` que recusa formatos inválidos; código `RORS-AUTH-008` para falha do gerador aleatório;
  - o `rors g auth` gera `POST /password/reset` (sempre `202`, com a consulta e o envio no job `accounts.SendPasswordReset`) e `PUT /password/reset` (token de uso único por 30 minutos, encerra todas as sessões; até 3 links válidos por conta, sem que um pedido novo derrube os anteriores), a migration `create_password_resets` (e `create_rors_jobs`, se faltar), `.jobs()`, `.mailer()` e a checagem de boot de `app.url` no `lib.rs`, limites de tentativas, `app.url` e `mailer.from` em development e test, o worker no `serve` em development, sete testes e, com o `@rors/react`, as páginas `accounts/ForgotPassword` e `accounts/ResetPassword`;
  - o `AGENTS.md` gerado cita o reset e o que ele exige em produção.

- Marco M5.4, policies simples e `rors check authz` ([ADR 0025](docs/decisoes/0025-policies-e-check-authz.md)):
  - `rors::policy::Decision` (`allow`, `deny`, `From<bool>`, `with_reason(&'static str)`, `is_allowed`, `is_denied`, `reason`) e a macro `authorize!(decisão)`, no prelúdio: negado é `403` com `RORS-SEC-021`, mensagem genérica e um evento de log com alvo `rors.policy`;
  - `#[action(.., skip_authz = "motivo")]` e os campos `authz` (`authorized`, `skipped` ou `unchecked`) e `skip_authz` em `ActionDef` e no `routes --json`, calculados pela macro: só a instrução `authorize!(..)?;` conta, e outros usos de `authorize!` na action são erro de compilação, como `skip_authz` junto com `authorize!`;
  - `check authz [--json]` no binário da aplicação e `rors check authz` na CLI: lista as actions de comando sem autorização (falha com `RORS-SEC-020`) e as `skip_authz` com o motivo; etapa `authz` no `rors verify`, aviso localmente e falha no CI;
  - `rors g auth` declara `skip_authz` nas suas actions; o aviso do `rors g resource`, o `AGENTS.md` gerado (com o `rors check authz` na definição de pronto) e a skill `rors-security-review` apontam `authorize!` e `rors check authz`;
  - `RouteInfo` passa a ser `#[non_exhaustive]`;
  - `examples/hello`: `DELETE /products/{id}` exige login e a policy `catalog::policy::delete`.

- Marco M5.5, I18n com Fluent ([ADR 0026](docs/decisoes/0026-i18n-fluent.md)):
  - crate `rors-i18n`, reexportado em `rors::i18n`: `I18n`, `Locale`, `Arg`, `.i18n(..)` no `AppBuilder` e `ctx.i18n()`;
  - `rors::locales!()` embute `config/locales/<idioma>/*.ftl` no binário e confere a sintaxe Fluent e as mensagens repetidas na compilação;
  - `t!(locale, "chave", arg = valor)`, no prelúdio: a chave precisa existir em todos os idiomas e os argumentos precisam ser as variáveis usadas pelas traduções, ou a compilação falha (`RORS-I18N-004`); plural e ordinais (`NUMBER`) pelas regras CLDR;
  - extrator `Locale`, que negocia o `Accept-Language` com limites de tamanho, e `ctx.i18n().locale(..)` para jobs e e-mails;
  - argumentos de texto sem controles bidirecionais (contra inversão da frase traduzida); links simbólicos em `config/locales` e funções Fluent além de `NUMBER` são erro de compilação;
  - `rors::html::escape`, para HTML montado à mão (a mesma função do Bridge);
  - chave `i18n.default_locale` (padrão `pt-BR`); códigos `RORS-I18N-001` a `RORS-I18N-004`;
  - `examples/hello`: mensagens em `pt-BR` e `en`, `GET /ola/{name}` e um `build.rs` que recompila quando um `.ftl` é criado;
  - `rors new` cria `config/locales/pt-BR/app.ftl` e `config/locales/en/app.ftl`, o `build.rs` e `.i18n(rors::locales!())`. A página inicial dos presets sem React usa `t!` e escapa o HTML, e o `AGENTS.md` gerado ensina o `t!`.

- Marco M3.5, `rors check boundaries` ([ADR 0055](docs/decisoes/0055-check-boundaries.md)):
  - análise estática de `src/features/` com o `syn`, sem compilar: outra fatia só pela API pública (`RORS-ARCH-001`), `slice.toml` opcional com `depends_on` (`RORS-ARCH-002`) e `public`, domínio sem banco, web nem I/O (`RORS-ARCH-003`), `crate::infra` só na composição (`RORS-ARCH-004`), `slice.toml` inválido (`RORS-ARCH-005`) e ciclos (`RORS-ARCH-006`);
  - `--json` com as fatias, o que cada uma usa e as violações com arquivo, linha e correção;
  - etapa `boundaries` no `rors verify`: aviso localmente, falha no CI;
  - o `AGENTS.md` gerado ensina as regras.

- Marco M3.4, `rors explain action` e `rors explain model` ([ADR 0054](docs/decisoes/0054-explain-action-e-model.md)):
  - `rors explain action <nome>` (e `<app> explain action`): rota, acesso e a pilha de middleware registrada no boot, de fora para dentro, com o CSRF, as regras de limite e a sessão avaliados para a rota; aceita o nome da rota ou o caminho do handler;
  - `rors explain model <Record>`: colunas e tipos Rust, associações, a tabela em `db/schema.rs` e o SQL de `find`, `all`, `count`, `create`, `update` e `delete` no dialeto do banco, sem abrir conexão;
  - `#[derive(Record)]` registra o Record no slice `RECORDS`; `DatabaseAdmin::records()` e `rors::record::RecordInfo` (com `RecordColumn`, `RecordAssociation` e `RecordQuery`);
  - ferramentas MCP `explain_action` e `explain_model`; alvo desconhecido é `RORS-AI-006`;
  - o `AGENTS.md` gerado ensina os dois comandos.

- Marco M2.8, ciclo de vida do banco ([ADR 0053](docs/decisoes/0053-ciclo-de-vida-do-banco.md)):
  - `db create`, `db drop`, `db seed`, `db setup` (create + migrate + seed), `db reset` (drop + setup) e `db redo [--steps N]` no binário da aplicação e no `rors db`, com `--json`;
  - SQLite: cria e apaga o arquivo da URL (e os `-wal`, `-shm` e `-journal`); PostgreSQL: `CREATE`/`DROP DATABASE` pelo banco de manutenção, com o nome entre aspas e os bancos do servidor recusados;
  - `drop` e `reset` só em `development` ou `test`, num build de depuração e com banco local (`RORS-DB-022`), salvo a chave nova `database.allow_drop`, aceita só por variável de ambiente; `RORS-DB-023` para falha ao criar ou apagar e `RORS-DB-024` para seeds que falham;
  - `AppBuilder::seeds(..)` e `rors::SeedError`; `DatabaseAdmin` ganhou `create`, `drop_database` e `is_local`, com implementação padrão;
  - `rors new` cria `db/seeds/mod.rs` com `.seeds(seeds::run)` e sugere `rors db setup` (no PostgreSQL, sem `createdb` manual); `examples/hello` grava três categorias como seeds.

- Marco M6.16, `rors test` ([ADR 0052](docs/decisoes/0052-rors-test.md)):
  - `rors test [filtro] [--slice <fatia>] [--watch] [--no-web] [--json]`: `cargo test` e, se o `web/package.json` tiver o script `test`, o `npm test`; com `--slice`, os testes unitários de `features::<fatia>::` e `tests/<fatia>.rs` e `tests/<fatia>_*.rs`;
  - `--watch` repete a cada mudança em `src/`, `tests/` e `config/`; `--json` devolve as etapas com status, tempo e o fim da saída das que falharam;
  - o `AGENTS.md` gerado e a skill `rors-debug` indicam o `rors test`.

- Marco M6.15, `rors server` com reinício ([ADR 0051](docs/decisoes/0051-rors-server-com-reinicio.md)):
  - `rors server` compila o projeto, escuta no endereço da aplicação (`server.host`/`server.port` ou `--port`) e repassa as conexões TCP para ela, numa porta local; ao salvar em `src/`, `config/`, `db/migrations/`, `db/schema.rs`, `build.rs` ou `Cargo.toml`, recompila e troca a aplicação com desligamento gracioso, sem fechar a porta;
  - erro de compilação mantém a versão anterior no ar; aplicação parada responde `503` até o próximo salvamento;
  - `--no-watch` mantém o comportamento anterior (`cargo run -- serve`);
  - sem dependências novas e sem `unsafe` (varredura de arquivos e threads do `std`);
  - a ajuda de `rors contracts` cita o `i18n.ts`.

- Marco M5.13, `rors generate job` ([ADR 0050](docs/decisoes/0050-generate-job.md)):
  - `rors generate job <fatia> <Nome> [--queue fila] [--cron "expr"] [--dry-run] [--json]`, numa fatia existente de projeto com banco: o job com `#[derive(Job)]` e `Perform` em `jobs.rs` (criado ou acrescentado), agendado e sem campos com `--cron`, o teste `tests/job_<nome>.rs` que o executa pelo `perform_jobs` e `pub mod jobs;` na fatia;
  - sem a fila, o gerador cria a migration `create_rors_jobs` e acrescenta `.jobs()` ao `src/lib.rs`, pela mesma lógica do `rors generate auth`;
  - nome, fila e cron conferidos antes de gravar; nada é sobrescrito;
  - ferramenta MCP `generate` com `kind: "job"` (`slice`, `name`, `queue`, `cron`); o `AGENTS.md` gerado ensina o comando.

- Marco M5.12, `rors generate mailer` ([ADR 0049](docs/decisoes/0049-generate-mailer.md)):
  - `rors generate mailer <fatia> <email>… [--dry-run] [--json]`, numa fatia existente: o struct `<Email>Mail` com `#[derive(MailTemplate)]`, `SUBJECT` e `to_mail(to)` em `mailers.rs` (criado ou acrescentado, com os `use` que faltam), os templates `templates/<email>.txt` e `.html`, um teste que renderiza os dois e confere o escape do HTML e `pub mod mailers;` no `mod.rs` da fatia;
  - nada é sobrescrito: e-mail ou template repetido recusa tudo; aviso quando o `src/lib.rs` não tem `.mailer()`;
  - ferramenta MCP `generate` com `kind: "mailer"` (`slice` e `name`); o `AGENTS.md` gerado ensina o comando.

- Marco M5.11, templates de e-mail ([ADR 0048](docs/decisoes/0048-templates-de-email.md)):
  - `#[derive(MailTemplate)]` (`rors::mailer`, também no `prelude`) com `#[mail(text = "templates/x.txt", html = "templates/x.html")]`: templates Askama relativos ao arquivo `.rs` do struct, com os campos como variáveis, conferidos na compilação; o texto é obrigatório e o HTML, opcional, sempre escapado (a extensão `.html` é exigida);
  - `Mail::with_template` põe os dois corpos; o trait `MailTemplate` (`render_text`, `render_html`) e o código novo `RORS-MAIL-005` para falha de renderização;
  - o projeto não depende do `askama`: o código gerado usa `rors::__private::askama` (`askama` e `askama_derive` 0.16.1, travados juntos);
  - o `rors generate auth` gera o e-mail de redefinição de senha em `accounts/templates/password_reset.txt` e `.html`, montado antes de gravar o token, e o teste gerado confere o link no HTML;
  - `examples/hello`: o formulário de contato usa templates, com teste do escape no HTML e de layout com `{% extends %}`.

- Marco M5.10, `i18n.ts` ([ADR 0047](docs/decisoes/0047-i18n-ts.md)):
  - com `.i18n(..)`, o `rors contracts` também grava `i18n.ts` em `frontend.generated_dir`: as mensagens dos `.ftl` compiladas para funções TypeScript (variáveis, `NUMBER`, seleções com `Intl.PluralRules`, termos, atributos e referências), sem runtime Fluent no navegador;
  - `t("chave", { arg })` com a chave e os argumentos conferidos pelo TypeScript, `setLocale`, `getLocale` e `negotiate`; o idioma inicial vem de `navigator.languages`, e a chave ausente no idioma usa o padrão, como no servidor;
  - teste de paridade (`rors-i18n/tests/typescript_parity.rs`): o mesmo corpus formatado pelo servidor e pelo `i18n.ts` no Node dá o mesmo texto;
  - o `rors new` cria o `i18n.ts`, e a página `Home` do `fullstack` usa `t("home-running", { env })`; o `AGENTS.md` gerado e a skill `rors-page` ensinam o `t`;
  - `rors_contract::{i18n_ts, FtlSource}`, a porta `I18nTypeScript` no `rors-core` e o campo `files` no `contracts --json`; um `.ftl` ilegível dá `RORS-I18N-002` com a linha do erro.

- Marco M5.9, jobs agendados ([ADR 0046](docs/decisoes/0046-jobs-agendados-cron.md)):
  - `#[job(cron = "30 3 * * *")]` num job com `Default`: cinco campos (`*`, números, `a-b`, passos e listas) ou `@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly`, em UTC; expressão inválida ou data que nunca acontece é erro de compilação (`RORS-JOB-006`);
  - crate novo `rors-cron`, sem dependências, com a leitura das expressões e o cálculo dos horários;
  - o agendador avança `rors_job_schedules.last_run_at` e enfileira o job na mesma transação: vários processos enfileiram cada horário uma vez só; na primeira passada, o job só é registrado; horários perdidos viram uma execução só;
  - roda no `worker` (chave nova `jobs.scheduler_in_worker`, padrão `true`) ou no comando novo `scheduler`; `jobs schedules [--json]` mostra o último e o próximo horário; sem a tabela, `RORS-JOB-007` no log;
  - `rors::jobs::create_job_schedules_table(m)`, já na migration da fila do `rors generate auth`; `TestApp::enqueue_scheduled_jobs_at(SystemTime)`; a porta `JobsAdmin` ganha `schedule`, `enqueue_scheduled_at` e `schedules`;
  - `examples/hello`: o job `NightlyAudit` e os testes do agendador, inclusive agendadores simultâneos.

- Marco M5.8, unicidade de jobs ([ADR 0045](docs/decisoes/0045-unicidade-de-jobs.md)):
  - `#[job(unique_for = "10m")]` (de `1s` a `30d`) e `Job::UNIQUE_FOR`: enquanto um job com o mesmo nome e o mesmo payload estiver na fila, pendente ou rodando, dentro do prazo, `enqueue` não cria cópia e devolve o id dele; a chave é liberada quando o job termina, é dado como falho ou o prazo vence;
  - um índice único em `rors_jobs.unique_key` (SHA-256 do nome e do payload) decide entre processos, com `INSERT … ON CONFLICT DO NOTHING`, no SQLite e no PostgreSQL; com `&mut tx`, a chave só vale depois do commit;
  - `rors::jobs::add_job_uniqueness(m)` acrescenta as colunas numa migration nova, com o aviso de índice do lint já aceito; o `rors generate auth` o chama na migration da fila; sem as colunas, só os jobs únicos falham, com `RORS-JOB-005` indicando a migration;
  - `examples/hello`: o job `RecordAuditOnce` e os testes da unicidade, inclusive com enfileiramentos simultâneos.

- Marco M5.7, `rors generate api` ([ADR 0044](docs/decisoes/0044-generate-api.md)):
  - `rors generate api <Record> [--version v1] [--dry-run] [--json]` para um Record existente: `src/features/<fatia>/api/<versão>/<tabela>.rs` com o `<Record>Resource` (`Serialize`, `Contract`, `From<Record>`) e as cinco actions em `/api/<versão>/<tabela>` (`api.<versão>.<tabela>.*`), com as escritas pela policy `manage_<record>` da fatia (reaproveitada do `scaffold` ou criada) e o teste `tests/api_<versão>_<tabela>.rs`;
  - os campos vêm do Record e do changeset em `records.rs`; os `<Outro>Id` de outras fatias e o `Date` ganham o `use`;
  - versões convivem (`ProductResourceV2` a partir da `v2`); a ferramenta MCP `generate` aceita `kind: "api"` e `version`.

- Marco M2.7, lint de migrations ([ADR 0043](docs/decisoes/0043-lint-de-migrations.md)):
  - `rors db lint [--json]` (e `db lint` no binário da aplicação) confere as migrations sem abrir conexão: erro (`RORS-DB-021`) para definição que o `db migrate` recusaria e para `m.allow(..)` sem motivo; avisos para renomear ou apagar tabela ou coluna e criar índice numa tabela criada em migration anterior;
  - `m.allow(rors::record::Lint::DropColumn, "motivo")` aceita um risco revisado, que aparece no relatório sem mudar o SQL;
  - etapa `migrations` no `rors verify` (e no `rors build`) quando o projeto tem `db/migrations/`: erro é falha, aviso é aviso;
  - API nova: `Migration::allow`, `Lint`, `Migrator::lint`, `DatabaseAdmin::lint` (com implementação padrão), `MigrationLint` e `LintSeverity`.

- Marco M5.6, `rors generate scaffold` ([ADR 0042](docs/decisoes/0042-generate-scaffold.md)):
  - `rors generate scaffold <Record> campos… [--in fatia] [--dry-run] [--json]` no preset `fullstack`: migration, Record e changeset com `Contract`, as 7 actions REST (`index`, `new`, `show` e `edit` como páginas pelo Bridge; `create`, `update` por `PATCH` e `delete` em JSON), as páginas `web/src/pages/<tabela>/{Index,Show,New,Edit}.tsx`, o formulário `web/src/components/<tabela>/<Record>Form.tsx` com `useForm` e o teste HTTP;
  - a policy gerada `manage_<record>` em `policies.rs` libera escrita só num build de depuração em `development` ou `test`; em outro ambiente ou num build `--release`, mesmo sem `RORS_ENV`, responde `403` (`RORS-SEC-021`);
  - o `rors verify` avisa na etapa `authz` enquanto uma policy gerada tiver o motivo `_policy_not_written`;
  - a negação fora do desenvolvimento local fica em `local_development(env)`, testada no próprio `policies.rs` (`generated_policy_tests`), sem subir a aplicação noutro ambiente;
  - `TestApp::in_env(builder, env)` faz o boot em outro ambiente, para testar o que muda fora de `test`;
  - a ferramenta MCP `generate` aceita `kind: "scaffold"`; o `AGENTS.md` gerado e a skill `rors-crud` apresentam o comando;
  - campos `binary` e os nomes `Route`, `Props` e `Errors` são recusados no scaffold.

- Marco M4.12, HTTPS embutido com troca de chaves híbrida ([ADR 0027](docs/decisoes/0027-https-hibrido.md)):
  - feature `tls` do `rors` (`rustls` com `aws-lc-rs`, desligada por padrão) e a seção `[server.tls]` (`cert`, `key`, `min_version`, `key_exchange`, `handshake_timeout`);
  - X25519MLKEM768 preferido, com X25519, P-256 e P-384 para clientes antigos (`hybrid`), ou exigido (`hybrid_only`, só TLS 1.3);
  - handshake com prazo, fora do `accept`, com limites global (`max_handshakes`, 1024) e por IP (`max_handshakes_per_ip`, 16) que fecham as conexões excedentes na hora; o `ConnectInfo` e o desligamento gracioso continuam valendo;
  - aviso `RORS-TLS-003` quando a chave pode ser lida por outros usuários (Unix); o `clippy.toml` proíbe os builders do `rustls` sem provider explícito;
  - certificado ou chave inválidos impedem o boot (`RORS-TLS-001`), e `[server.tls]` num binário sem a feature também (`RORS-TLS-002`);
  - `examples/hello` compila com `tls`.

- Marco M6.1, métricas Prometheus ([ADR 0028](docs/decisoes/0028-metricas-prometheus.md)):
  - `GET /metrics` (`metrics.path`, ligado por padrão) no formato texto do Prometheus: `http_server_request_duration_seconds` (histograma por `http_request_method`, `http_route` e `http_response_status_code`), `http_server_active_requests` e `rors_build_info`;
  - rótulo pela rota modelo, nunca o caminho real; métodos fora do padrão como `_OTHER` e no máximo 10 000 séries;
  - acesso negado por padrão (`404` para qualquer método): `metrics.token` (sensível, 32+ caracteres, `Authorization: Bearer`, comparado pelo SHA-256) de qualquer origem, ou `metrics.allow_networks` (vazia por padrão; redes que cobrem tudo são recusadas) em conexões diretas, sem cabeçalho de proxy e fora de `trusted_proxies`;
  - `examples/hello`: testes de rótulos, acesso e desligamento.

- Marco M6.2, readiness ([ADR 0029](docs/decisoes/0029-readiness.md)):
  - `GET /ready` (`web.ready_path`): `200` ou `503` com o estado de `database`, `migrations` (só `pending` tira do ar) e `shutting_down` depois do sinal de desligamento;
  - prazo por verificação (`web.ready_timeout`, padrão `3s`), resultado guardado por 1 s, isento do limite de requisições e sem detalhes de erro na resposta (vão para o log `rors.ready`).

- Marco M6.3, imagem Docker ([ADR 0030](docs/decisoes/0030-dockerfile-gerado.md)):
  - `rors generate dockerfile [--dry-run] [--json]` cria `Dockerfile` e `.dockerignore` sem sobrescrever nada;
  - build multi-stage com `cargo-chef` (dependências numa camada própria), estágio do Node com `npm run build` só em projetos com `web/`, e imagem final `gcr.io/distroless/cc-debian12:nonroot` com usuário `65532`, `RORS_ENV=production`, `ENTRYPOINT` no binário e `CMD ["serve"]`;
  - `.dockerignore` deixa de fora `.env*`, chaves, bancos locais, `target` e `node_modules`;
  - avisos para dependências com `path` fora do projeto e para a falta do `Cargo.lock`;
  - o `AGENTS.md` gerado ganhou a linha "Imagem Docker".

- Marco M6.4, `rors build` ([ADR 0031](docs/decisoes/0031-rors-build.md)):
  - `rors build [--skip-verify] [--docker] [--json]`: `rors verify`, `npm run build` (com `web/`), `cargo build --release` (`--locked` com `Cargo.lock`) e, com `--docker`, `docker build -t <app>:<versão>`; para na primeira falha;
  - pacote em `<target>/rors/<app>/` com o binário, `rors.toml`, `config/*.toml` e `public/build`, montado numa pasta temporária e trocado inteiro; chaves, locales e links simbólicos ficam de fora;
  - `build-manifest.json` com app, versão, versão do RoRs, commit, `dirty`, data e o SHA-256 e o tamanho de cada arquivo;
  - o `AGENTS.md` gerado ganhou a linha "Build de release".

- Marco M6.5, unidades systemd ([ADR 0032](docs/decisoes/0032-unidades-systemd.md)):
  - `rors generate systemd [--path /srv/<app>] [--dry-run] [--json]` cria `deploy/systemd/<app>.service` (`serve`), `<app>-worker.service` (`worker`) e `<app>-migrate.service` (`db migrate` da release em `<path>/next`, `oneshot`), sem sobrescrever;
  - usuário dedicado, `RORS_ENV=production`, segredos em `EnvironmentFile=/etc/<app>/env`, dados em `StateDirectory`, `SIGTERM` com 30 s para o desligamento gracioso;
  - hardening: `NoNewPrivileges`, sem capabilities, `ProtectSystem=strict`, `ProtectHome`, `PrivateTmp`, `PrivateDevices`, proteções de kernel, `MemoryDenyWriteExecute`, `RestrictAddressFamilies` e `SystemCallFilter=@system-service`;
  - o `AGENTS.md` gerado ganhou a linha "Servidor Linux (systemd)".

- Marco M6.6, deploy por SSH ([ADR 0033](docs/decisoes/0033-deploy-onprem.md)):
  - `rors deploy onprem [--rollback] [--skip-build] [--skip-verify] [--json]`, configurado em `config/deploy.toml` (`[onprem]`: `hosts`, `path`, `port`, `keep_releases`, `migrate`, `worker`, `ready_timeout`, `ssh_config`, `https`);
  - um host por vez: o pacote do `rors build` vai por `tar` sobre `ssh` para `<path>/releases/<data>-<versão>`, o SHA-256 de cada arquivo é conferido, as migrations rodam no primeiro host pela `<app>-migrate.service`, o link `current` troca de forma atômica, o serviço reinicia e o `/ready` é esperado; se ele não responde, o host volta para a release anterior;
  - releases além de `keep_releases` são apagadas, nunca a ativa nem a anterior; `--rollback` volta para a release anterior sem migrar;
  - valores dos comandos remotos validados e entre aspas, host depois de `--` e `ssh` com `BatchMode=yes`;
  - o `config/deploy.toml` fica fora do pacote do `rors build`;
  - o `AGENTS.md` gerado ganhou a linha "Deploy por SSH".

- Marco M6.7, métricas de jobs e do banco ([ADR 0034](docs/decisoes/0034-metricas-de-jobs-e-banco.md)):
  - o `/metrics` lê na hora do scrape `rors_jobs_queue_depth{queue,state}` e `rors_jobs_queue_latency_seconds{queue}` (pelo banco, então contam os workers de qualquer processo), `db_client_connection_count{db_client_connection_state}` e `db_client_connection_max`;
  - `rors_metrics_collector_success{collector="jobs"}` vai a `0` quando a consulta falha ou passa do `web.ready_timeout`, sem o motivo na resposta; a coleta só roda para quem tem acesso; no máximo 100 filas;
  - `QueueStatus.oldest_ready_at_ms` (também no `jobs status --json`), `PoolStats`, `DatabaseAdmin::pool_stats` (padrão `None`) e `Db::pool_stats`.

- Marco M6.8, painel de desenvolvimento ([ADR 0035](docs/decisoes/0035-painel-de-desenvolvimento.md)):
  - `/_rors` em HTML e `/_rors/api/requests`, `/_rors/api/routes`, `/_rors/api/jobs` e `/_rors/api/migrations` em JSON: as requisições recentes (sem a query string), as rotas, as filas com os últimos jobs que falharam e as migrations;
  - só em `development` e `test`, só para conexões diretas do loopback e só `GET`/`HEAD`; os demais recebem `404`;
  - seção `[panel]` (`enabled`, `path`, `max_requests`).

- Marco M6.9, consultas por requisição e N+1 ([ADR 0036](docs/decisoes/0036-consultas-por-requisicao-e-n-mais-1.md)):
  - `rors_core::query_log`: coletor por requisição (`task_local`) alimentado por todas as consultas do Record e do `sql!`, agrupadas pelo SQL, sem os valores;
  - `database.n_plus_one` (`auto`, `warn`, `raise`, `off`) e `database.n_plus_one_threshold` (padrão `5`): com `auto`, aviso no log `rors.n_plus_one` em `development` e `500` com `RORS-DB-020` em `test`; nada em produção;
  - no painel, as consultas de cada requisição (`queries` em `/_rors/api/requests`) com o tempo e o N+1 marcado.

- Marco M6.10, preview de e-mails no painel ([ADR 0037](docs/decisoes/0037-preview-de-emails-no-painel.md)):
  - `/_rors/mail` (lista e `?id=`), `/_rors/mail/html` e `/_rors/api/mail` com os e-mails capturados pela entrega `file` ou `memory`;
  - a entrega `file` grava também `<id>.json` ao lado do `.eml`, então os e-mails do worker em outro processo aparecem;
  - o HTML do e-mail só é servido com CSP `sandbox` (sem scripts nem formulários) e mostrado num `<iframe sandbox>`;
  - porta `MailOutbox` e tipo `CapturedMail` no `rors-core`.

- Marco M6.11, `rors-proxy` ([ADR 0038](docs/decisoes/0038-rors-proxy.md)):
  - crate e binário novos: proxy reverso HTTP/1.1 que escolhe o app pelo `Host` e repassa ao upstream ativo, com `X-Forwarded-*` escritos pelo proxy (os do cliente são descartados), sem cabeçalhos de conexão, `502`/`504` sem detalhes e limites de conexões e prazos;
  - `rors-proxy switch <app> <IP:porta>`: troca só depois que o `/ready` do upstream novo responde `200`, grava o estado antes de trocar e deixa as requisições em andamento terminarem no anterior;
  - `rors-proxy run`, `check`, `status [--json]`; socket de controle Unix `0660`; drain no `SIGTERM`;
  - códigos `RORS-PROXY-001` a `RORS-PROXY-005`.

- Marco M6.12, deploy sem janela pelo `rors-proxy` ([ADR 0039](docs/decisoes/0039-deploy-sem-janela-pelo-proxy.md)):
  - `rors generate systemd --proxy-ports 3001,3002` gera `<app>@.service`: uma instância por porta, no loopback, com a própria release em `slots/<porta>`, e o sudo do deploy sem curingas;
  - `[onprem.proxy]` (`ports`, `app`, `socket`) no `config/deploy.toml`: a release nova sobe na porta livre, o `rors-proxy` troca depois do `/ready` e a porta antiga é desligada em seguida; uma release que não fica pronta nunca recebe tráfego;
  - `--rollback` pelo mesmo caminho; o `--json` ganha `port` em cada host.

- Marco M6.13, unidade systemd do proxy ([ADR 0040](docs/decisoes/0040-unidade-systemd-do-proxy.md)): `rors-proxy unit` imprime a unidade com hardening, usuário `rors-proxy`, só `CAP_NET_BIND_SERVICE`, socket de controle em `/run/rors-proxy` (`0750`, grupo do deploy), estado em `/var/lib/rors-proxy`, `rors-proxy check` antes de subir e parada acima do drain.

- Marco M6.14, HTTPS no `rors-proxy` ([ADR 0041](docs/decisoes/0041-https-no-proxy.md)):
  - `server.https`, `server.key_exchange` (`hybrid`, `hybrid_only`), `server.min_tls`, `server.handshake_timeout` e `server.redirect_http`; `tls_cert` e `tls_key` em cada app;
  - certificado por app escolhido pelo SNI, conferido no início (cobre os hosts, chave certa), também pelo `rors-proxy check`;
  - X25519MLKEM768 preferido; `421` quando o `Host` é de outro app que não o do SNI; HTTP com `308` para o HTTPS; `X-Forwarded-Proto: https`.

### Alterado

- O `rors generate auth`, num projeto com idiomas e nos dois presets, lê do `accounts.ftl` também as mensagens de erro do cadastro, do login, da troca e da redefinição de senha (`401` e `422`), pelo `t!` com o `Locale` da requisição, e gera o teste `the_errors_follow_the_language_of_the_request` ([ADR 0318](docs/decisoes/0318-erros-de-conta-no-ftl.md)).
- O `rors generate auth`, no preset `fullstack`, grava as mensagens do flash das actions de conta em `config/locales/<idioma>/accounts.ftl` e as lê com `t!(locale, ..)`: o flash sai no idioma da requisição ([ADR 0310](docs/decisoes/0310-mensagens-de-conta-no-ftl.md)).
- O `examples/ecommerce` declara a versão do app com `.version(env!("CARGO_PKG_VERSION"))`, como o projeto gerado, e o `rors_build_info` dele traz o `service_version` ([ADR 0307](docs/decisoes/0307-versao-no-exemplo-ecommerce.md)).
- `PageLinks::next` põe também `Link: <…>; rel="first"` fora da primeira página da paginação por cursor (a mesma query, sem o `cursor`); a última página, antes sem `Link`, leva só o `first` ([ADR 0305](docs/decisoes/0305-link-first-na-paginacao-por-cursor.md)).
- O `Job` da migração do `rors deploy k8s --eject kustomize` pede os mesmos recursos do web (os padrões ou os do `--web-resources`): sem pedidos, um namespace com `ResourceQuota` recusava o pod, e o deploy parava antes do web ([ADR 0304](docs/decisoes/0304-recursos-do-job-da-migracao.md)).
- O `rors generate auth`, num projeto `fullstack` com o `src/shared/layouts.rs` e o `web/src/layouts/AppLayout.tsx` do `rors new` intactos, troca o layout por um com cabeçalho: o e-mail de quem está logado, "Trocar a senha" e "Sair", ou "Entrar" e "Cadastre-se"; um layout editado fica como está, com um aviso ([ADR 0269](docs/decisoes/0269-usuario-e-sair-no-layout.md)).
- O `rors generate auth`, num projeto com páginas (preset `fullstack`), grava o flash no login ("Você entrou."), no logout ("Você saiu."), na troca e na redefinição de senha, que o `AppLayout` mostra na página seguinte; no preset `api`, as actions não mudam ([ADR 0268](docs/decisoes/0268-flash-nas-actions-de-conta.md)).
- A skill `rors-page` e o `AGENTS.md` do preset `fullstack` ensinam as props compartilhadas, o flash, o `PartialReload` e as props adiadas; o exemplo usa `rors::serde_json`, porque o `serde_json` do projeto gerado é só dependência de desenvolvimento ([ADR 0267](docs/decisoes/0267-contexto-de-agentes-do-bridge.md)).
- O `rors generate auth`, num projeto `fullstack` com o `src/shared/layouts.rs` do `rors new` intacto, acrescenta ao `SharedProps` o usuário logado (`user: Option<SignedInUser>`, só `id` e `email`, por `MaybeCurrent<User>`); um arquivo editado fica como está, com um aviso ([ADR 0264](docs/decisoes/0264-usuario-nas-props-compartilhadas.md)).
- O `rors generate scaffold` (também com `--owner`) grava o flash no `create`, no `update` e no `delete` ("Registro criado.", "Registro atualizado.", "Registro apagado."), que o `AppLayout` do preset `fullstack` mostra na página seguinte ([ADR 0263](docs/decisoes/0263-flash-no-scaffold.md)).
- A etapa `budgets` do `rors verify` mede também o `src/` das crates de `[workspace] members` ([ADR 0259](docs/decisoes/0259-orcamentos-no-workspace.md)).
- `rors check security` (e a etapa `security` do `rors verify`) lista também os `skip_authz` das crates de `[workspace] members` ([ADR 0258](docs/decisoes/0258-check-security-no-workspace.md)).
- `rors check crypto` (e a etapa `crypto` do `rors verify`) lê também as crates de `[workspace] members`, sem sair da raiz do projeto, e não segue uma pasta de código que é link simbólico ([ADR 0257](docs/decisoes/0257-check-crypto-no-workspace.md)).
- `rors check crypto` (e as etapas `crypto` do `rors verify` e do `rors security scan`): lê também o `build.rs`, `tests/`, `benches/` e `examples/`, com as mesmas regras e exceções; um uso recusado nesses arquivos passa a falhar ([ADR 0243](docs/decisoes/0243-check-crypto-fora-de-src.md)).
- O `rors generate auth` e o `rors generate api-tokens` geram o `User`, o `PasswordReset`, o `ApiToken`, o `CreatedApiToken` e o `ResetForm` com `#[derive(RedactedDebug)]` no lugar do `Debug` escrito à mão: os campos com nome de segredo saem como `[FILTERED]`, e o `tests/accounts.rs` gerado confere que o `Debug` do `User` não mostra o hash ([ADR 0191](docs/decisoes/0191-redacted-debug.md)).
- O `rors g resource`, o `rors g scaffold` e o `rors g api` geram o `create` com `Created` e o `Location` do recurso, e o `delete` com `NoContent` ([ADR 0170](docs/decisoes/0170-respostas-rest.md)); o OpenAPI do código gerado passa a documentar `201` e `204`.
- `rors generate migration AddXToY` também acrescenta os campos novos ao Record da tabela, antes de `created_at`. Referências, campos que já existem e o changeset ficam para quem gerou, com aviso na saída e no `--json` ([ADR 0007](docs/decisoes/0007-geradores-de-dados.md), [ADR 0066](docs/decisoes/0066-e-commerce-de-referencia.md), lacuna 1).
- Num projeto com `rors generate auth`, o `rors generate scaffold` e o `rors generate api` geram as escritas com login: a action chama `current_user` (`401` sem login), a policy recebe o `User` e continua negando fora do desenvolvimento local até a regra ser escrita, e os testes escrevem com um cliente logado ([ADR 0042](docs/decisoes/0042-generate-scaffold.md), [ADR 0066](docs/decisoes/0066-e-commerce-de-referencia.md), lacuna 3).
- O `config/development.toml` gerado com `--db postgres` indica `PGUSER` e `PGPASSWORD` ou o `~/.pgpass` para o usuário e a senha, no lugar de `RORS__DATABASE__URL`, que vale também nos testes. O `rors test` e o `rors verify` avisam quando essa variável está definida ([ADR 0066](docs/decisoes/0066-e-commerce-de-referencia.md), lacuna 5).
- O `tests/accounts.rs` gerado pelo `rors generate auth` usa `TestApp::client()` no lugar de um `Browser` próprio, e os outros testes do projeto podem fazer o mesmo para logar ([ADR 0066](docs/decisoes/0066-e-commerce-de-referencia.md), lacuna 2).
- A pilha padrão aloca menos por requisição ([ADR 0062](docs/decisoes/0062-alocacoes-por-requisicao.md)): de cerca de 56 para 32 alocações acima do Axum puro. As camadas usam um adaptador próprio no lugar do `axum::middleware::from_fn`, com uma caixa por camada em vez de três. O limitador com uma regra só e as métricas deixam de alocar a chave e a rota, e o request id e a CSP deixam de copiar o texto para montar o cabeçalho.

### Corrigido

- `rors` no Windows: a thread principal de lá tem 1 MiB de pilha, e um `rors` compilado em modo de depuração estourava a pilha no `Cli::parse`, antes de qualquer saída (até o `rors --version`). A CLI agora roda numa thread com 8 MiB, a pilha da thread principal do Linux. Um teste reproduz o limite com `ulimit -s 1024`.
- Os templates e skills que o `rors` embute com `include_str!` ficam em LF no checkout (`.gitattributes`): no Windows eles vinham em CRLF e os geradores, que procuram trechos com `\n`, falhavam num `rors` compilado ali.
- E-mails de templates salvos com CRLF (o checkout do Git no Windows com `text=auto`): o corpo saía com `\r\n` entre as linhas e um `\r` sobrando no fim, porque o Askama tira só o `\n` final do arquivo. `Mail::with_template` agora entrega os corpos em LF; o transporte põe o CRLF do protocolo.
- Alertas do CodeQL: o hash de referência de `Passwords::verify_unknown_user` vinha de uma senha fixa no código; agora vem de 32 bytes do CSPRNG, descartados depois do cálculo (`RORS-AUTH-008` se o gerador falhar na construção). Os testes deixam de usar senhas e nonces literais (são gerados na execução) e as mensagens de `assert` deixam de repetir valores sensíveis e dados lidos da rede.
- Os geradores que criam páginas ou componentes (`rors generate auth`, `scaffold`…) atualizam o bloco gerado do `web/AGENTS.md`; antes, o `rors verify` de um projeto `fullstack` terminava com o aviso `RORS-AI-010` até um `rors ai sync` manual.
- O `password_reset.rs` gerado pelo `rors generate auth` cabe no orçamento de 60 linhas por função depois do `rustfmt`: a busca do pedido válido virou a função `valid_reset`, e o `rors verify` de um projeto novo com auth deixa de avisar `RORS-AI-016` em `reset_password`. Um teste gera o auth e os tokens, formata e confere os orçamentos.
- `rors-proxy`: o `SIGTERM` e o `SIGINT` passam a ser tratados desde a partida, junto com o `SIGHUP`. Antes, um `systemctl stop` logo depois de subir podia chegar antes do tratador e encerrar o proxy pela ação padrão do sinal, sem o desligamento gracioso e com saída de falha.
- `rors new caminho/loja`, sem `--path`: o caminho inteiro virava o nome do pacote (`tmp_projetos_loja`), que o `rors deploy onprem --bootstrap` depois recusa como usuário de sistema. Agora a última parte é o nome e o caminho é a pasta, como no `cargo new`.
- `rors check boundaries` (e a etapa `boundaries` do `rors verify`): `Category::find` numa fatia que importa o `Category` reexportado por outra era acusado como `RORS-ARCH-001`. Um item associado de um tipo reexportado (`crate::features::<fatia>::<Tipo>::<item>`) é API pública; só o caminho por um submódulo da fatia continua sendo violação. O código gerado por `rors g resource` com `references` caía nisso ao buscar o Record relacionado ([ADR 0055](docs/decisoes/0055-check-boundaries.md)).
- `rors server`: a aplicação ficava órfã, com a porta interna e as conexões do banco, quando só a CLI recebia `SIGTERM` ou `SIGKILL` (a IDE parando a tarefa, por exemplo). A CLI agora sobe a aplicação com `RORS_DEV_SUPERVISOR=stdin` e a entrada padrão num pipe, e a aplicação encerra com o desligamento gracioso quando o pipe fecha; o reinício também pede o encerramento assim, o que vale no Windows ([ADR 0051](docs/decisoes/0051-rors-server-com-reinicio.md)).
- `routes.ts`: o tipo `Method` incluía `head` e `options`, que o `<Link href>` e o `router.visit` do Inertia recusam, e `<Link href={routes.x()}>` não passava no `typecheck`. Agora `Method` tem só `get`, `post`, `put`, `patch` e `delete`, e as rotas `HEAD` e `OPTIONS` devolvem o tipo novo `OtherRoute`.

### Incompatível

- O `rors deploy onprem` recusa um build com mudanças não commitadas (o projeto, antes de compilar, ou o pacote do `--skip-build`); `--allow-dirty` aceita, com a marca `dirty` no `/metrics` e nos logs ([ADR 0313](docs/decisoes/0313-deploy-recusa-build-com-mudancas.md)).
- O `next_cursor` do `cursor_page_by` leva a coluna e a direção (`<coluna>.<a|d>.<valor>_<id>`): um cursor de outra ordem é `422` (`RORS-DB-026`) em vez de uma página errada, e um cursor emitido antes desta versão é recusado uma vez; o cliente recomeça da primeira página ([ADR 0193](docs/decisoes/0193-ordenacao-e-paginacao-na-query-tipada.md)).
- `SecuritySection` ganhou o campo `cors` ([ADR 0143](docs/decisoes/0143-cors.md)); quem monta a seção campo a campo precisa acrescentá-lo (o `Default` já o preenche).
- `WebSection` ganhou o campo `max_concurrent_requests` ([ADR 0142](docs/decisoes/0142-limite-de-requisicoes-simultaneas.md)), e o `ActionDef` os campos `body_limit`, `timeout` e `rate_limit` (ADRs 0139 a 0141). Quem monta essas structs campo a campo precisa acrescentá-los; o `#[action]` e o `Default` já os preenchem.
- Os extratores `Json` e `Body` respondem o `413` com `RORS-WEB-413`, e não mais com `RORS-WEB-400` ([ADR 0139](docs/decisoes/0139-body-limit-por-action.md)). Quem conferia o código antigo nessa resposta deve trocar para o novo.
- O `#[derive(Record)]` gera os métodos `upsert` ([ADR 0088](docs/decisoes/0088-upsert.md)) e `insert_all` ([ADR 0089](docs/decisoes/0089-insert-all.md)). Um Record com um método próprio com um desses nomes deixa de compilar (nome duplicado): renomeie o método.
- `ActionDef` ganhou o campo `api` e `WebSection` os campos `openapi_path` e `openapi_public` ([ADR 0075](docs/decisoes/0075-documento-openapi.md)). Um app com actions em `/api` passa a ter a rota reservada `GET /api/openapi.json` em `development` e `test`: uma action no mesmo caminho conflita no boot; mude `web.openapi_path` (ou deixe vazio para desligar).
- `rors_contract::Contract` ganhou o método obrigatório `schema()` e `ContractDef` ganhou o campo `schema` ([ADR 0074](docs/decisoes/0074-json-schema-dos-contratos.md)). Quem usa `#[derive(Contract)]` não muda nada; quem implementa `Contract` ou monta `ContractDef` à mão acrescenta os dois (um `TsType` à mão continua compilando, com esquema `{}`).
- Nova rota reservada `GET /ready`: uma action no mesmo caminho conflita no boot; mude `web.ready_path`. `WebSection` ganhou `ready_path` e `ready_timeout`.
- Em `test`, o mesmo `SELECT` repetido 5 vezes ou mais numa requisição passa a responder `500` (`RORS-DB-020`). Corrija com `.with(..)` ou `eq_any`, ou ajuste `database.n_plus_one_threshold` / `database.n_plus_one = "warn"`. `DatabaseSection` ganhou `n_plus_one` e `n_plus_one_threshold`.
- Novas rotas reservadas em `development` e `test`: `GET /_rors` e `GET /_rors/api/*`. Uma action no mesmo caminho conflita no boot; mude `panel.path` ou use `panel.enabled = false`. `FrameworkConfig` ganhou o campo `panel`.
- Nova rota reservada `GET /metrics`: uma action no mesmo caminho conflita no boot; mude `metrics.path` ou use `metrics.enabled = false`.
- `rors_core::config::ServerSection` ganhou o campo `tls`; quem montava a struct com a sintaxe literal precisa de `..Default::default()`.
- Páginas HTML passam a enviar os cookies de CSRF (`__Host-rors_csrf` e `XSRF-TOKEN`), e requisições `POST`, `PUT`, `PATCH` e `DELETE` que os trazem precisam do token em `X-XSRF-TOKEN` (`403 RORS-SEC-007`). O Inertia já o envia. Para clientes que não enviam, isente o path em `[[security.csrf.skip]]` ou desligue com `security.csrf.token = false` (fora de `development` e `test`, com motivo em `security.allow_insecure.csrf`).
- `[jobs]` deixa de ser seção reservada: chaves desconhecidas nela agora são erro (`RORS-CFG-001`).
- `[frontend]` deixa de ser seção reservada: chaves desconhecidas nela agora são erro (`RORS-CFG-001`), inclusive `ssr` e `islands`, que ainda não existem.
- Toda aplicação passa a ter um limite de `300/min` por IP. Rotas com mais tráfego legítimo precisam de regras próprias em `[[security.rate_limit.rules]]`, e atrás de proxy é preciso declarar `security.rate_limit.trusted_proxies`.
- `[security]` deixa de ser seção reservada: chaves desconhecidas nela agora são erro (`RORS-CFG-001`).
- Requisições que mudam estado vindas de outra origem pelo navegador passam a receber `403` (`RORS-SEC-002`), e a CSP padrão bloqueia scripts e estilos inline sem o nonce da requisição.

### Dependências

- `time` (já usado pelo `rors-record`) passa a ser dependência do `rors-cli`, para o horário da auditoria.
- `getrandom` 0.4 (já presente pela `uuid`) passa a ser dependência direta do `rors-web`, para o nonce da CSP.
- `tower-http` ganha a feature `fs` (servir `/build/assets/`), que traz `http-range-header`, `mime_guess`, `unicase` e `tokio-util`.
- `argon2` 0.6 (RustCrypto, MIT/Apache-2.0, feature `zeroize`) e `zeroize` 1 no novo `rors-auth`; trazem `blake2`, `password-hash`, `phc` e `base64ct`.
- `sqlparser` 0.64 (Apache-2.0, sem features padrão) no `rors-macros`, só em tempo de compilação: é o parser do `sql!`.
- `lettre` 0.11 (MIT, sem os recursos padrão: `builder`, `smtp-transport` e `tokio1-rustls-tls`, com o rustls + ring já usados pelo sqlx) no novo `rors-mailer`; traz `async-trait`, `base64` 0.23, `email-encoding`, `email_address`, `nom`, `quoted_printable` (0BSD, exceção só para ele no `deny.toml`) e `tokio-rustls`.
- O novo `rors-jobs` usa só dependências que o workspace já tinha (`linkme`, `serde`, `serde_json`, `thiserror`, `tokio`, `tracing`, `uuid`).
- `fluent-bundle` 0.16 e `unic-langid` 0.9 no novo `rors-i18n` e `fluent-syntax` 0.12 no `rors-macros` (projeto Fluent, Apache-2.0/MIT); trazem `fluent-langneg`, `intl-memoizer`, `intl_pluralrules`, `rustc-hash`, `self_cell` (Apache-2.0 ou GPL-2.0, usado sob Apache-2.0), `type-map` e `unic-langid-impl`.
- Com a feature `tls`: `rustls` 0.23 com o provider `aws-lc-rs` (traz `aws-lc-sys`, código C compilado pelo `cc`, sem cmake) e `tokio-rustls` 0.26 no `rors-web`. Só nos testes: `rcgen` 0.14, que gera certificados efêmeros.

## [0.4.1] - 2026-12-10

### Segurança

- `serde_json` atualizado de 1.0.154 para 1.0.157, que corrige o [RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650) (JSON muito aninhado vindo de fora podia estourar a pilha) e o [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649) (`RawValue` desserializado de um mapa pulava a validação do JSON). ([#17](https://github.com/novtitech/rust-on-rails/pull/17))
- `serde`, `serde_core` e `serde_derive` atualizados de 1.0.229, retirada do crates.io, para 1.0.230. ([#17](https://github.com/novtitech/rust-on-rails/pull/17))

### Adicionado

- Governança para agentes de IA ([ADR 0326](docs/decisoes/0326-regras-impostas-e-evidencia-executavel.md)): achados de revisão com nível de evidência (Crítica e Alta reproduzidas pelo `validador-achados`), skills `avaliando-impacto` e `corrigindo-recorrencia`, tabela "Regras e o que as impõe" em `.claude/README.md` e uma tabela única de contratos em `.claude/referencias/contratos.md`. ([#16](https://github.com/novtitech/rust-on-rails/pull/16))

## [0.4.0] - 2026-12-06

### Adicionado

- Marco M2.4, associações entre Records ([ADR 0006](docs/decisoes/0006-associacoes.md)): ([#11](https://github.com/novtitech/rust-on-rails/pull/11))
  - `belongs_to(Alvo)`, `has_one(Alvo)` e `has_many(Alvo)` no `#[record(...)]`, com `name = "..."` e `fk = "..."` para autorreferência, duas chaves para a mesma tabela e plurais irregulares; chave estrangeira ausente ou de outro tipo é erro de compilação, nos dois lados da associação;
  - navegação gerada no Record: `post.author(&db)` (`Option` se a chave aceitar `NULL`), `author.profile(&db)` (`has_one`, `Option`) e `author.posts()`, que devolve um `QueryOf` com filtro, ordem e paginação;
  - carregamento antecipado com `QueryOf::with(posts::author)` ou uma tupla de até quatro associações: uma consulta por associação, não uma por Record; o resultado é `With<R, T>` (`Deref` para o Record, `loaded()` e `into_parts()`), com `all`, `first` e `paginate`;
  - filtro pela associação com subconsulta: `posts::author.has(authors::name.eq(..))`, `authors::posts.has(..)` e `exists()`; negados com `.not()`, incluem as linhas de chave nula;
  - nomes de associação reservados: campos, outras associações, os métodos gerados e previstos (`reload`, `exists`, `preload`) e os de `With` (`record`, `loaded`, `into_parts`);
  - `examples/hello`: categorias com mãe e filhas (`parent_id`); `GET /categories` traz a mãe de cada categoria (`with`), `GET /categories/{id}/children` lista as filhas paginadas e `GET /categories?parent=<slug>` filtra pela mãe.
- Marco M2.5, geradores da camada de dados ([ADR 0007](docs/decisoes/0007-geradores-de-dados.md)): ([#12](https://github.com/novtitech/rust-on-rails/pull/12))
  - `rors new` cria o projeto com banco: SQLite por padrão (`db/migrations`, `.database()`, URL de desenvolvimento e SQLite em memória nos testes); `--db postgres` usa o PostgreSQL em desenvolvimento (os testes seguem no SQLite, só em `[dev-dependencies]`), e `--db none` cria sem banco, como antes; o `README.md` e o `AGENTS.md` gerados lembram que produção exige `RORS_ENV=production` e `RORS__DATABASE__URL`;
  - `rors generate migration <Nome> [campos…]`: o nome escolhe o corpo (`CreateX`, `AddXToY`, `RemoveXFromY`, `AddIndexToY`); carimbo UTC sempre crescente e registro no `db/migrations/mod.rs`;
  - `rors generate model <Record> [campos…] [--in <fatia>]`: migration, Record, changeset com validações e teste de persistência; `categoria:references` cria a chave estrangeira, o índice e o `belongs_to`;
  - `rors generate resource`: o mesmo do `model`, mais as cinco actions JSON (`index` paginado, `show`, `create`, `update`, `delete`) e o teste HTTP. As rotas são públicas até existir autorização: o `actions.rs` novo e a CLI avisam;
  - campos `nome:tipo[:null|uniq|index]` com `string`, `text`, `integer`, `bigint`, `float`, `boolean`, `date`, `datetime`, `binary` e `references`; tipos ainda não disponíveis (`decimal`, `json`…) são recusados com a alternativa, assim como nomes que parecem segredo (`password`, `api_token`…) e nomes que não compilariam (`Type`, `--in type`);
  - todo gerador confere os conflitos antes de escrever o primeiro arquivo, aceita `--dry-run` e `--json` e passa o `rustfmt` no que escreveu; o projeto gerado passa no `rors verify`;
  - `generate scaffold` responde que ainda não está disponível e indica o `resource`.

## [0.3.0] - 2026-12-05

### Incompatível

- `DEFAULTS_VERSION` passa a `0.3`; projetos gerados pela CLI declaram `rors = "0.3"` e `defaults_version = "0.3"`. Os valores padrão existentes não mudaram; a seção `[database]` é nova.
- Versão mínima do Rust sobe de 1.85 para 1.94 (exigência do `sqlx` 0.9). ([#5](https://github.com/novtitech/rust-on-rails/pull/5))
- `database` deixa de ser seção reservada e passa a ser interpretada: `[database]` aceita só `url` e `[database.pool]`. Projetos com o exemplo antigo `[database] dialects = [...]` precisam trocar para `url` ([ADR 0003](docs/decisoes/0003-fundacao-da-camada-de-dados.md)). ([#5](https://github.com/novtitech/rust-on-rails/pull/5))
- `FrameworkConfig` ganha o campo `database`, `KeyDoc` ganha `sensitive` e `BootError` ganha a variante `Hook`. Os três passam a `#[non_exhaustive]` (como os novos `MigrationInfo` e `MigrationState`), para que seções, campos e variantes futuros não quebrem de novo: construa `FrameworkConfig` a partir de `Default` e inclua um braço `_` ao fazer `match` em `BootError`. ([#5](https://github.com/novtitech/rust-on-rails/pull/5))

### Adicionado

- Marco M2.1, fundação da camada de dados ([ADR 0003](docs/decisoes/0003-fundacao-da-camada-de-dados.md)): ([#5](https://github.com/novtitech/rust-on-rails/pull/5))
  - crate `rors-record`: `Db` (pool preguiçoso), `Tx` (rollback ao descartar), SQLite e PostgreSQL por feature (`sqlx` 0.9 sem macros nem carregamento de extensões; exige Rust 1.94);
  - seção `[database]` (`url`, `allow_insecure_tls`, `pool.max_connections`, `pool.min_connections`, `pool.acquire_timeout`, `pool.idle_timeout`) com a URL marcada como sensível e mascarada em `config show`, `config show --origin`, `--json`, `config explain`, logs e erros (inclusive senhas com `?`, `#` ou `@` sem codificação);
  - PostgreSQL remoto fora de `development`/`test` exige TLS verificado (`sslmode=verify-full`/`verify-ca`), com opt-out explícito em `database.allow_insecure_tls`;
  - migrations em DSL Rust reversível (`create_table`, `alter_table`, `rename_*`, `add_index`, `m.sql(up, down)`…), registradas com `#[migration("AAAAMMDDhhmmss_nome")]` validado na compilação, uma transação por migration e tabela `rors_schema_migrations`;
  - `.database()` no `AppBuilder` (features `sqlite`/`postgres` do `rors`), `ctx.db()` e comandos `db migrate`, `db rollback [--steps N]` e `db status [--json]` no binário da aplicação e na CLI (`rors db ...`); `config check` passa a testar a conexão;
  - códigos de erro `RORS-DB-001` a `RORS-DB-011`;
  - `rors-record` exige `libsqlite3-sys` 0.40 ou superior (SQLite 3.54, sem a RUSTSEC-2026-0459) também nas aplicações que o usam.
- Marco M2.2, Records e changesets ([ADR 0004](docs/decisoes/0004-records-e-changesets.md)): ([#6](https://github.com/novtitech/rust-on-rails/pull/6))
  - `#[derive(Record)]` com `#[record(table = "...", timestamps)]`: gera `find`, `all`, `page` (tamanho limitado a `MAX_PAGE_SIZE`), `count`, `create`, `update(&mut self, ...)` e `delete(self, ...)`, e o apelido `<Struct>Id = Id<Struct>` (chave primária tipada sobre `i64`);
  - executor explícito: `&db`, `&ctx.db()` ou `&mut tx`;
  - `#[derive(Changeset)]` com `#[changeset(for = Record, prepare)]`, `#[changeset(skip)]`, `#[changeset(errors_on = "campo")]` e validações `not_blank`, `email`, `length`, `range` e `custom`, com mensagens em pt-BR; os campos são conferidos contra o Record na compilação, e a assinatura de `prepare` também;
  - `Timestamp` (UTC, microssegundos, RFC 3339) e `Date` (`AAAA-MM-DD`), entre os anos 0000 e 9999, implementados sobre a crate `time` sem expor os tipos dela;
  - erros com `?` numa action: registro inexistente vira `404` (`RORS-DB-012`), changeset inválido, valor repetido em coluna única e referência inexistente (PostgreSQL) viram `422` (`RORS-VAL-001`) com erros por campo; violações em colunas fora do changeset viram `409` (`RORS-DB-013` para unicidade, `RORS-DB-014` para chave estrangeira, inclusive ao excluir um registro ainda referenciado);
  - `ErrorClass` no `rors-core` (e em `rors::ErrorClass`): um erro que o expõe como `source()` é convertido pelo `AppError` no status, código e mensagem pública dele; `FieldErrors` passa a morar no `rors-core` (mesmo tipo);
  - fatia `categories` no `examples/hello`, com CRUD via HTTP sobre Records; `slugify` passa para `src/shared.rs`.
- Marco M2.3, query builder com colunas tipadas ([ADR 0005](docs/decisoes/0005-query-builder-e-colunas-tipadas.md)): ([#8](https://github.com/novtitech/rust-on-rails/pull/8))
  - o `#[derive(Record)]` gera um módulo com o nome da tabela e uma `TypedColumn<R, T>` por campo (`categories::name`), renomeável com `#[record(columns = "...")]`, além de `query()` e `find_by` (`404` se nada casar);
  - `QueryOf<R>` (também no prelude) com `filter`, `order`, `limit`, `offset`, `all`, `first`, `count`, `exists`, `paginate`, `delete_all` (exige filtro: `RORS-DB-016`) e `delete_all_rows`; condições `eq`, `ne`, `gt`, `ge`, `lt`, `le`, `between`, `eq_any`, `is_null`, `is_not_null`, `contains`, `starts_with` e `icontains`, combinadas com `and`, `or` e `not`;
  - `Paginated<T>` (`items`, `page`, `per_page`, `total`, `total_pages`), também no prelude, com `Paginated::new` para montar o envelope fora do banco;
  - mesma ordem de `NULL` e mesma diferenciação de maiúsculas no SQLite e no PostgreSQL; no SQLite, `Timestamp` e o `DEFAULT` de `t.timestamps()` (`strftime(...)` no lugar de `CURRENT_TIMESTAMP`) são gravados com largura fixa, para comparar em ordem cronológica;
  - códigos `RORS-DB-015` (parâmetros demais) e `RORS-DB-017` (condição aninhada demais; `and`/`or` em laço não aninham);
  - `examples/hello`: `GET /categories` devolve `Paginated` com busca `?q=`, e `GET /categories/slug/{slug}` usa `find_by`.
- `AppBuilder::on_boot`: gancho de boot que registra serviços dependentes da configuração. ([#5](https://github.com/novtitech/rust-on-rails/pull/5))
- Job de CI `PostgreSQL` que roda os cenários de migrations, de Records e do query builder contra um PostgreSQL 17 real. ([#5](https://github.com/novtitech/rust-on-rails/pull/5), [#6](https://github.com/novtitech/rust-on-rails/pull/6), [#8](https://github.com/novtitech/rust-on-rails/pull/8))

## [0.2.0] - 2026-12-05

### Incompatível

- Lints do workspace passam a proibir `unwrap`, `expect`, `panic!`, indexação que pode estourar, `todo!`, `unimplemented!` e `dbg!` fora de testes, e exigem motivo em `#[allow]`. Código que contribui para o framework precisa usar `?`, `get()` e erros tipados, ou `#[expect(lint, reason = "...")]` para pânicos intencionais. ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
- `DEFAULTS_VERSION` passa a `0.2`; projetos gerados pela CLI declaram `rors = "0.2"` e `defaults_version = "0.2"`. Os valores padrão de configuração não mudaram.

### Adicionado

- Governança para agentes de IA em `.claude/` ([ADR 0002](docs/decisoes/0002-governanca-com-agentes-de-ia.md)): ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
  - 9 rules carregadas por caminho (Rust, API pública, segurança, testes, dependências, CLI e templates, documentação, CI, colaboração Git), baseadas nas Rust API Guidelines, Microsoft Pragmatic Rust Guidelines, ANSSI e OWASP ASVS 5.0;
  - 7 agentes revisores somente leitura (`revisor-rust`, `auditor-seguranca`, `guardiao-arquitetura`, `engenheiro-testes`, `auditor-dependencias`, `revisor-documentacao`, `validador-achados`) com formato comum de achados;
  - 8 skills (`verificando-pronto`, `implementando-funcionalidade`, `revisando-pr`, `auditando-seguranca`, `auditando-colaboracao`, `preparando-release`, `registrando-decisao`, `triando-issue`);
  - hooks que bloqueiam commit e push em `main`/`develop`, force push e pulo de verificações, e formatam arquivos Rust editados.
- Workflows de auditoria contínua: `cargo-deny`, CodeQL (Rust e Actions), revisão de dependências, `zizmor`, OpenSSF Scorecard, regras de PR (título em Conventional Commits; `main` só recebe `release/*` e `hotfix/*`) e revisão por IA opcional. Actions fixadas por SHA. ([#1](https://github.com/novtitech/rust-on-rails/pull/1))
- Política de supply chain em `deny.toml`, `clippy.toml`, `.gitattributes` e CODEOWNERS para arquivos de governança.
- Registro de decisões de arquitetura em `docs/decisoes/` (ADRs 0001 e 0002).
- Licença dupla MIT OR Apache-2.0, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, templates de issue e PR, CI e Dependabot.

### Corrigido

- `rors verify` passa a verificar a formatação só do projeto gerado, e não das dependências locais (`cargo fmt` sem `--all`).
- Mensagem de `rors generate action` mostra o path recebido quando ele não começa com `/`.

## [0.1.0] - 2026-12-05

### Adicionado

- `rors-core`: configuração em camadas (padrões, `rors.toml`, `config/default.toml`, `config/<env>.toml`, `RORS__SECAO__CHAVE`, linha de comando) com origem de cada valor, chaves desconhecidas como erro com sugestão, `[settings]` tipado da aplicação, `Ctx` e registro de serviços.
- `rors-web`: actions com registro automático e tabela de rotas validada no boot, erros `application/problem+json` (RFC 9457) com códigos estáveis `RORS-*`, extratores que nunca vazam 500, middleware padrão (request id, tracing, timeout, captura de pânico), servidor com shutdown gracioso e `TestApp` em memória.
- `rors-macros`: `#[action(MÉTODO "/path", name = "...")]` validado em tempo de compilação.
- `rors-cli`: `new`, `generate slice/action`, `server`, `routes`, `config show/explain/check`, `verify [--json]` e `doctor`.
- `examples/hello`: aplicação de referência com CRUD e 17 testes de integração.
- Documentação de arquitetura em `docs/` (17 documentos).

[Não lançado]: https://github.com/novtitech/rust-on-rails/compare/v0.6.0...develop
[0.6.0]: https://github.com/novtitech/rust-on-rails/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/novtitech/rust-on-rails/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/novtitech/rust-on-rails/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/novtitech/rust-on-rails/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/novtitech/rust-on-rails/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/novtitech/rust-on-rails/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/novtitech/rust-on-rails/releases/tag/v0.1.0
