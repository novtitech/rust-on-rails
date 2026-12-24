# 10. Observabilidade

## 10.1 Princípios

1. **Instrumentação zero-config.** Toda action, query, job, e-mail, evento, mensagem de canal, chamada HTTP de saída e chamada a LLM gera um span, métricas e logs correlacionados, **sem código do usuário**.
2. **OpenTelemetry como padrão único.** O framework não tem formato proprietário: traces, métricas e logs saem via OTLP para qualquer backend.
3. **Correlação total.** `trace_id` presente em logs, exemplars de métricas, páginas de erro, e-mails de alerta, jobs e eventos (propagado pelo outbox).
4. **Custo controlado.** Amostragem, limites de cardinalidade e filtros de dados sensíveis vêm configurados.

```mermaid
flowchart LR
    APP[App RoRs<br/>tracing + opentelemetry] -- OTLP --> COL[OpenTelemetry Collector]
    APP -- /metrics --> PROM[(Prometheus)]
    COL --> TEMPO[(Tempo / Jaeger)]
    COL --> LOKI[(Loki / Elastic)]
    COL --> PROM
    COL --> VENDOR[(Datadog · New Relic · Honeycomb · Azure Monitor · Cloud Trace · X-Ray)]
    PROM & TEMPO & LOKI --> GRAF[Grafana<br/>dashboards + alertas gerados]
```

## 10.2 Logging estruturado

**Base:** `tracing` + `tracing-subscriber`. Os logs são **eventos dentro de spans**, então herdam o contexto (request, usuário, tenant, trace) automaticamente.

| Ambiente | Formato | Exemplo |
|----------|---------|---------|
| development | Legível, colorido, com árvore de spans | `GET /products 200 4.1ms · db=2q/1.3ms` |
| production | **JSON** (uma linha por evento), compatível com o modelo de dados de logs do OTel | ver abaixo |

```json
{"ts":"2026-12-05T12:01:03.412Z","level":"INFO","msg":"request completed",
 "service":"ecommerce","version":"1.4.2","env":"production","role":"web",
 "trace_id":"4bf92f3577b34da6a3ce929d0e0e4736","span_id":"00f067aa0ba902b7",
 "http.method":"POST","http.route":"/products","http.status":303,"duration_ms":12.4,
 "action":"catalog::create_product","user.id":"u_01J…","tenant.id":"t_01J…",
 "db.queries":3,"db.duration_ms":4.2}
```

> **Estado ([ADR 0250](decisoes/0250-versao-e-commit-no-log-de-inicio.md)):** no formato `json`, toda linha leva `service_version` e `commit` na raiz, ao lado de `timestamp` e `level`, quando existem ([ADR 0283](decisoes/0283-versao-e-commit-em-todo-evento.md)), mais `"dirty": true` quando o binário do `rors build` veio de uma árvore com mudanças não commitadas, a mesma regra do rótulo `dirty` do `rors_build_info` ([ADR 0303](decisoes/0303-build-com-mudancas-nos-logs.md)), e também `service` (`app.name`), `env` e `role`, o papel com o nome do comando (`serve`, `all`, `worker` ou `scheduler`, e não `web` como no exemplo acima; [ADR 0285](decisoes/0285-servico-ambiente-e-papel-em-todo-evento.md)); o `trace_id` e o `request_id` do span mais interno também sobem para a raiz, sem o `-` de quando faltam ([ADR 0286](decisoes/0286-trace-e-request-id-na-raiz-do-log.md)); a linha emitida no escopo de um tenant (a action de um app com `.tenant::<T>()` ou um job com tenant) leva `tenant`, o id ([ADR 0424](decisoes/0424-tenant-no-log-json.md)); o `pretty` não traz nenhum deles, e o `span_id` depende do OpenTelemetry. O evento `servidor iniciado` traz `service_version` (de `App::builder().version(..)`) e `commit` (do binário do `rors build`), com os mesmos nomes e valores do `rors_build_info`; um campo sem valor fica de fora. Num build com mudanças não commitadas, o evento ganha `dirty=true` depois do `commit`, também no `pretty`; o build limpo não ganha campo ([ADR 0320](decisoes/0320-build-com-mudancas-no-inicio.md)). Os papéis `worker` e `scheduler` registram `processo iniciado`, com `role` e os mesmos campos ([ADR 0251](decisoes/0251-versao-e-commit-no-inicio-do-worker.md)):
> ```json
> {"fields":{"addr":"127.0.0.1:38611","commit":"81bcb940f4ea48881bffc1d63822656d68a710db","env":"development","message":"servidor iniciado","scheme":"http","service_version":"0.1.0"},"level":"INFO","target":"rors_web::app","timestamp":"2026-12-10T01:07:59.726532Z"}
> ```

```rust
// logs de domínio: campos tipados, sem interpolação de string
info!(order_id = %order.id, total = %order.total, "order placed");
```

**Proteções:**
- **Redação:** campos configurados (`password`, `token`, `authorization`, `cpf`, `card_number`…) e tipos marcados com `#[sensitive]` são substituídos por `[FILTERED]` **no tipo**: o `Debug` gerado já omite o valor.

  > **Estado ([ADR 0191](decisoes/0191-redacted-debug.md)):** existe o `#[derive(RedactedDebug)]`, no lugar do `#[derive(Debug)]`. Ele filtra os campos com `#[sensitive]` e os cujo nome contém `password`, `token`, `secret`, `authorization`, `api_key`, `cpf` ou `card_number`, e `#[sensitive(false)]` mostra o campo. Um tipo sensível é uma tupla com o campo marcado (`struct Cpf(#[sensitive] String)`). Os Records e corpos sensíveis do `rors generate auth` e do `rors generate api-tokens` (`User`, `PasswordReset`, `ApiToken`, `CreatedApiToken`, `ResetForm`) já usam o derive. Os campos dos logs estruturados também são filtrados ([ADR 0197](decisoes/0197-redacao-dos-campos-dos-logs.md)): o valor de um campo cujo nome contém um dos textos de `log.filter_fields` (padrão: a mesma lista do derive, sem diferenciar maiúsculas) sai como `[FILTERED]` nos eventos e spans, em `pretty` e `json`, e nas linhas que o painel e o `logs_tail` guardam; `tracing::info!(password = %senha, "..")` grava `password=[FILTERED]`. A lista configurada substitui a padrão, e vazia desliga. O valor escrito dentro da mensagem não é filtrado, e a lista do derive é fixa na compilação.
- **Amostragem de logs** de alto volume (`debug` amostrado em produção) e limite de taxa por callsite para evitar tempestades de logs.

  > **Estado ([ADR 0198](decisoes/0198-limite-de-logs-por-callsite.md)):** o limite por callsite existe. `log.callsite_limit` (padrão `200`; `0` desliga) é o máximo de eventos por segundo de cada `tracing::info!(..)` do código; o excedente é descartado antes de ser formatado, no terminal e no painel, e cada callsite tem o próprio contador, então uma fonte em laço não cala as outras. O alvo `rors.audit` nunca é descartado. A cada segundo com descarte, um `warn` no alvo `rors.log` traz o total (`suppressed`), quantos callsites descartaram (`callsites`) e os cinco que mais descartaram, com alvo, arquivo e linha (`top`). A amostragem do `debug` também existe ([ADR 0200](decisoes/0200-amostragem-do-debug.md)): com `log.debug_sample = N` (padrão `1`, que grava todos), só 1 de cada N eventos `debug` e `trace` de cada callsite é gravado (o 1º, o N+1º…), antes do limite e sem entrar no resumo; `info` e acima e o alvo `rors.audit` passam todos. O `config/production.toml` gerado pelo `rors new` usa `debug_sample = 10`.
- **Log de auditoria:** eventos com o alvo `rors.audit` e o campo `event` com o tipo ([ADR 0136](decisoes/0136-log-de-auditoria.md)). Hoje existe `security.insecure`: no boot, fora de `development` e `test`, cada proteção desligada em `[security.allow_insecure]`, com `env`, `protection` e `reason`. O coletor o separa filtrando pelo alvo.
- **Nível dinâmico:** `rors ops log-level catalog=debug --for 10m` altera o filtro em tempo de execução, sem restart, com expiração automática.

## 10.3 Métricas

**Base:** `opentelemetry` metrics com exportação OTLP **e** endpoint Prometheus (`/metrics`, protegido por token ou rede interna). As métricas seguem as **convenções semânticas do OpenTelemetry** (HTTP, DB, messaging, GenAI) e, quando o tipo existe, as de runtime.

| Grupo | Métricas padrão (exemplos) | Método |
|-------|----------------------------|--------|
| HTTP | `http.server.request.duration` (histograma), `http.server.active_requests` | RED |
| Banco | `db.client.operation.duration`, `db.client.connection.count{state}`, `db.client.connection.wait_time`, `rors_db_n_plus_one_total` | RED + USE |
| Jobs | `rors_jobs_enqueued_total`, `rors_jobs_duration`, `rors_jobs_failed_total`, `rors_jobs_queue_latency` (tempo na fila), `rors_jobs_queue_depth` | RED + saturação |
| Outbox / eventos | `rors_outbox_pending`, `rors_outbox_dispatch_lag`, `rors_events_handled_total` | Saturação |
| Cable / SSE | `rors_cable_connections`, `rors_cable_messages_total`, `rors_cable_dropped_slow_clients_total` | USE |
| Runtime | Tarefas Tokio ativas, latência do scheduler (`tokio-metrics`), memória do alocador, uso de CPU | USE |
| Cache | `rors_cache_hits_total`, `rors_cache_misses_total` | Eficiência |
| IA | `gen_ai.client.token.usage`, `gen_ai.client.operation.duration`, custo estimado por modelo | Custo |
| Negócio | `#[metric]` em eventos de domínio: `orders_placed_total{payment_method}` | Personalizado |

> **Estado (M6.1, [ADR 0028](decisoes/0028-metricas-prometheus.md)):**
> - `GET /metrics` (`[metrics]`) publica no formato texto do Prometheus:
>   - `http_server_request_duration_seconds` (histograma por método, rota modelo e status), com a action em `rors_action` e a fatia em `rors_slice`, tirados da tabela de rotas no boot, sem séries novas; sem rota (`404`) ou sem action para o método, os dois ficam de fora ([ADR 0252](decisoes/0252-action-e-fatia-nas-metricas-http.md)): `http_server_request_duration_seconds_count{http_request_method="GET",http_route="/products/{id}",http_response_status_code="200",rors_action="products.show",rors_slice="catalog"} 2`;
>   - `http_server_active_requests`;
>   - `rors_build_info`, com a versão do app em `service_version` quando o app a informa com `App::builder().version(env!("CARGO_PKG_VERSION"))`, que o `rors new` gera e os dois exemplos declaram ([ADR 0246](decisoes/0246-versao-do-app-nas-metricas.md), [ADR 0307](decisoes/0307-versao-no-exemplo-ecommerce.md)): `rors_build_info{version="0.4.0",app="hello",env="test",service_version="0.4.0"} 1`. Uma versão vazia, com mais de 64 caracteres ou com caracteres fora de letras, dígitos, `.`, `-`, `+` e `_` impede o boot (`RORS-CORE-003`). O binário do `rors build` também traz o `commit` do git, passado ao compilador ([ADR 0247](decisoes/0247-commit-no-binario.md)): `rors_build_info{version="0.4.0",app="genver2",env="development",service_version="0.1.0",commit="81bcb940f4ea48881bffc1d63822656d68a710db"} 1`. Um build com mudanças não commitadas ganha `dirty="true"` ao lado do commit ([ADR 0299](decisoes/0299-build-com-mudancas-nas-metricas.md)). A imagem do `rors build --docker` também o traz, pelo `--build-arg RORS_BUILD_COMMIT` que o `Dockerfile` gerado declara ([ADR 0248](decisoes/0248-commit-na-imagem-docker.md)). Um `cargo build` direto sai sem ele.
> - O acesso é negado por padrão, com `404` para qualquer método. Libera o token de `metrics.token` (`Authorization: Bearer`), de qualquer origem, ou uma rede de `metrics.allow_networks` (vazia por padrão), mas só em conexões diretas: sem cabeçalho de proxy e fora de `security.rate_limit.trusted_proxies`.
>
> **Estado (M6.7, [ADR 0034](decisoes/0034-metricas-de-jobs-e-banco.md)):** o `/metrics` também lê, na hora do scrape:
> - as filas de jobs, pelo banco e, portanto, de todos os workers: `rors_jobs_queue_depth{queue,state}`, com `ready`, `scheduled`, `running` e `failed`, e `rors_jobs_queue_latency_seconds{queue}`, a espera do job pronto mais antigo;
> - o pool de conexões deste processo: `db_client_connection_count{db_client_connection_state}`, com `idle` e `used`, e `db_client_connection_max`;
> - `rors_metrics_collector_success{collector="jobs"}`, que vai a `0` se a consulta falha ou passa do `web.ready_timeout`. O motivo vai só para o log `rors.metrics`.
>
> ```text
> rors_jobs_queue_depth{queue="audit",state="ready"} 1
> rors_jobs_queue_depth{queue="audit",state="scheduled"} 0
> rors_jobs_queue_depth{queue="audit",state="running"} 0
> rors_jobs_queue_depth{queue="audit",state="failed"} 0
> rors_jobs_queue_latency_seconds{queue="audit"} 1.037
> rors_metrics_collector_success{collector="jobs"} 1
> db_client_connection_count{db_client_connection_state="idle"} 1
> db_client_connection_count{db_client_connection_state="used"} 0
> db_client_connection_max 10
> ```
>
> **Estado ([ADR 0084](decisoes/0084-contador-de-n-mais-1.md)):** `rors_db_n_plus_one_total{http_request_method,http_route}` conta os N+1 que o detector marca ([§10.10](#1010-painel-de-desenvolvimento-_rors)), por rota modelo, com `rors_action` e `rors_slice` como o histograma HTTP ([ADR 0252](decisoes/0252-action-e-fatia-nas-metricas-http.md)). Só conta com `database.n_plus_one` em `warn` ou `raise`; em produção, o `auto` desliga o detector, e é preciso escolher `warn` para ter o contador.
>
> ```text
> # TYPE rors_db_n_plus_one_total counter
> rors_db_n_plus_one_total{http_request_method="GET",http_route="/demo/uma-a-uma/{n}"} 2
> ```
>
> **Estado ([ADR 0111](decisoes/0111-duracao-das-operacoes-no-banco.md)):** com banco, o `/metrics` publica `db_client_operation_duration_seconds{db_operation_name}`, o histograma de duração das consultas, com os baldes do OpenTelemetry para banco (1 ms a 10 s).
> - A operação vem do primeiro comando do SQL: `SELECT`, `INSERT`, `UPDATE`, `DELETE` ou `OTHER` (`WITH`, DDL, transações). Tabela e valores ficam de fora, e a cardinalidade é fixa.
> - Conta toda consulta do processo, de requisições, jobs e comandos. Uma operação aparece depois da primeira execução.
> - O registro usa contadores atômicos, sem alocar: fica ligado sempre que o `/metrics` está.
>
> ```text
> db_client_operation_duration_seconds_bucket{db_operation_name="INSERT",le="0.001"} 2
> db_client_operation_duration_seconds_bucket{db_operation_name="INSERT",le="+Inf"} 2
> db_client_operation_duration_seconds_sum{db_operation_name="INSERT"} 0.000412
> db_client_operation_duration_seconds_count{db_operation_name="INSERT"} 2
> ```
>
> **Estado ([ADR 0240](decisoes/0240-espera-por-conexao-do-pool.md)):** com banco, o `/metrics` também publica `db_client_connection_wait_time_seconds`, o histograma da espera por uma conexão do pool, com os mesmos baldes (1 ms a 10 s) e sem rótulos.
> - Conta as consultas fora de transação (`&db`), que pedem uma conexão ao pool cada uma. Um pedido que esgota o `database.pool.acquire_timeout` também conta.
> - A espera ao abrir uma transação (`db.begin()`) ainda não entra, e a duração das operações continua incluindo a espera.
> - Espera alta com duração baixa é pool pequeno, não banco lento.
>
> ```text
> db_client_connection_wait_time_seconds_bucket{le="0.001"} 3
> db_client_connection_wait_time_seconds_bucket{le="+Inf"} 3
> db_client_connection_wait_time_seconds_sum 0.000213
> db_client_connection_wait_time_seconds_count 3
> ```
>
> **Estado ([ADR 0112](decisoes/0112-contadores-de-jobs.md)):** com `.jobs()`, o `/metrics` também publica os contadores de jobs deste processo, por `queue` e `job` (a fila e o nome do `#[derive(Job)]`; um nome desconhecido vira `__other__`):
> - `rors_jobs_enqueued_total`, os enfileirados (uma cópia evitada por `unique_for` não conta, e um enfileiramento numa transação desfeita conta);
> - `rors_jobs_failed_total`, as tentativas que falharam;
> - `rors_jobs_duration_seconds`, o histograma da duração das tentativas, de 10 ms a 5 min.
>
> Cada valor conta no processo que fez o trabalho. As tentativas só aparecem quando o worker roda no servidor (`jobs.worker_in_server`): um `worker` em processo próprio não tem `/metrics`.
>
> ```text
> rors_jobs_enqueued_total{queue="audit",job="RecordAudit"} 2
> rors_jobs_failed_total{queue="audit",job="RecordAudit"} 1
> rors_jobs_duration_seconds_bucket{queue="audit",job="RecordAudit",le="0.01"} 2
> rors_jobs_duration_seconds_bucket{queue="audit",job="RecordAudit",le="+Inf"} 2
> rors_jobs_duration_seconds_sum{queue="audit",job="RecordAudit"} 0.000358171
> rors_jobs_duration_seconds_count{queue="audit",job="RecordAudit"} 2
> ```
>
> **Estado ([ADR 0165](decisoes/0165-metricas-de-runtime.md)):** o `/metrics` também publica o runtime Tokio e o processo, calculados na leitura:
> - `rors_runtime_workers`, `rors_runtime_alive_tasks` e `rors_runtime_global_queue_depth` (gauges da API estável do Tokio; a fila global crescendo é o runtime saturado);
> - no Linux, `process_resident_memory_bytes` (do `VmRSS`) e `process_cpu_seconds_total` (de `utime + stime`), com os nomes padrão dos clientes Prometheus. Nos demais sistemas, essas duas séries são omitidas.
> - em todo sistema, `process_start_time_seconds`, o início do processo em segundos desde a época Unix, marcado no boot ([ADR 0245](decisoes/0245-reinicios-anotados-nos-dashboards.md)): `process_start_time_seconds 1796860938.9322424`. Os dashboards gerados usam essa série para anotar os reinícios.
>
> As demais métricas da tabela (latência do scheduler, memória por alocador, cache), o OTLP e os exemplars são planejados. O painel `/_rors` já existe ([§10.10](#1010-painel-de-desenvolvimento-_rors)).
>
> **Estado ([ADR 0212](decisoes/0212-metricas-da-aplicacao.md)):** a aplicação publica os próprios contadores no mesmo `/metrics`, com o mesmo controle de acesso. Um `rors::metrics::Counter<N>` é declarado como `static` e entra no scrape no primeiro uso (de `examples/hello`):
> ```rust
> pub static CATEGORIES_CREATED: rors::metrics::Counter<0> =
>     rors::metrics::Counter::new("hello_categories_created_total", "Categorias criadas.", []);
>
> CATEGORIES_CREATED.inc([]);
> ```
> O nome precisa estar em snake_case, terminar em `_total` e ficar fora dos prefixos do framework (`rors_`, `http_`, `db_`, `tokio_`, `process_`, `jobs_`). Também valem até 5 rótulos e uma ajuda de uma linha; fora disso, a declaração não compila (`RORS-OBS-001`). Cada contador tem até 1000 séries e valores de até 128 bytes; o excedente soma em `__other__` (`RORS-OBS-003`). Um nome repetido gera o aviso `RORS-OBS-002`, e só o primeiro contador usado aparece. Gauges e histogramas chegaram depois ([ADR 0213](decisoes/0213-gauges-e-histogramas-da-aplicacao.md)): `rors::metrics::Gauge<N>` (`set`, `add`, `inc`, `dec`) e `rors::metrics::Histogram<N>` (`observe`), este com os baldes na declaração, de 1 a 20, finitos e crescentes (`DURATION_BUCKETS` traz os de duração do OpenTelemetry). Só um contador termina em `_total`, e um histograma ignora valores que não são finitos. Do `examples/hello`:
> ```rust
> pub static CATEGORY_NAME_BYTES: rors::metrics::Histogram<0> = rors::metrics::Histogram::new(
>     "hello_category_name_bytes",
>     "Tamanho dos nomes das categorias criadas.",
>     [],
>     &[8.0, 32.0, 128.0],
> );
> ```
> Os eventos de domínio ([ADR 0346](decisoes/0346-eventos-de-dominio-pela-fila-de-jobs.md)) têm contadores do processo, com `.jobs()` ([ADR 0356](decisoes/0356-metricas-dos-eventos-de-dominio.md)): `rors_events_emitted_total{event}` (as publicações, também numa transação desfeita depois), `rors_events_delivered_total{event,subscriber}` e `rors_events_failed_total{event,subscriber}` (as entregas concluídas e as tentativas que falharam, no worker que as executou). Os rótulos são o `Event::NAME` e o nome do assinante, nunca os dados do evento. O `#[metric]` com rótulos tirados dos campos do evento é planejado; até lá, um `rors::metrics::Counter` chamado num assinante cobre esses rótulos.
>
> Os webhooks enviados ([ADR 0426](decisoes/0426-webhooks-enviados.md)) também têm contadores do processo, com `.jobs()` ([ADR 0427](decisoes/0427-metricas-dos-webhooks-enviados.md)), contados no worker que fez a tentativa:
> - `rors_webhooks_delivered_total{destination}` conta as respostas 2xx;
> - `rors_webhooks_failed_total{destination,reason}` conta as tentativas que falharam, com `reason` entre `private_address`, `dns`, `connect`, `tls`, `http`, `timeout`, `status` e `invalid`.
>
> O `destination` é o nome em `[outgoing_webhooks.<nome>]`, e a URL, o evento e o corpo nunca viram rótulo. O destino que sumiu da configuração conta só no `rors_jobs_failed_total` do `rors.DeliverWebhook`. O teto é de 1024 séries. O `rors g monitoring` gera o painel no `jobs.json` e o alerta `RorsWebhooksFailing` ([ADR 0428](decisoes/0428-painel-e-alerta-dos-webhooks-enviados.md)).
>
> O cache ([ADR 0462](decisoes/0462-cache-em-memoria.md)) tem contadores do processo ([ADR 0480](decisoes/0480-metricas-do-cache.md)), que aparecem depois da primeira leitura ou gravação:
> - `rors_cache_reads_total{result}` conta as leituras do `get` e do `fetch`, com `result` entre `hit`, `miss`, `error` e `timeout` (o `cache.timeout` estourado, [ADR 0479](decisoes/0479-prazo-do-cache.md));
> - `rors_cache_writes_total{result}` conta as gravações que chegam ao serviço, com `result` entre `stored`, `error` e `timeout`.
>
> A chave nunca vira rótulo. O `null` conta só faltas, e o `delete` não conta. A taxa de acerto é `rate(rors_cache_reads_total{result="hit"}[5m]) / rate(rors_cache_reads_total[5m])`. O `rors g monitoring` gera os painéis no `database.json` e o alerta `RorsCacheFailing` ([ADR 0481](decisoes/0481-painel-e-alerta-do-cache.md)).

**Cardinalidade:** labels usam o **template** da rota (`/products/{id}`), nunca o path real. O framework rejeita labels com IDs de usuário e aplica um limite por métrica (overflow vai para o valor `__other__`).

**Exemplars:** histogramas carregam `trace_id`, e no Grafana o clique em um pico de latência leva direto ao trace.

## 10.4 Tracing

| Span automático | Atributos principais |
|-----------------|----------------------|
| Requisição HTTP | `http.route`, `http.request.method`, `http.response.status_code`, `user.id`, `tenant.id` |
| Action | `rors.action`, `rors.slice`, `rors.kind` (command/query) |
| Policy | `rors.policy`, `rors.decision`, `rors.reason` |
| Query SQL | `db.system`, `db.operation.name`, `db.query.text` (**parametrizada**, sem valores), `db.collection.name`, linhas retornadas |
| Transação | duração, eventos emitidos, jobs enfileirados |
| Job | `messaging.*` com **link** para o trace que o enfileirou (via metadados do outbox) |
| Evento de domínio | Assinante, latência entre emissão e processamento |
| HTTP de saída | Propagação de `traceparent` para serviços externos |
| Render SSR | Tempo do isolate, tamanho do HTML |
| LLM e ferramentas | `gen_ai.*` (modelo, tokens, ferramentas chamadas) |

- **Propagação:** W3C Trace Context e Baggage na entrada e na saída (HTTP, brokers de mensagens, jobs).

> **Estado:** existe a leitura do `traceparent` na entrada: o `trace_id` vai para o span `request` dos logs, e o extrator `TraceContext` monta o `traceparent` que a action passa a uma chamada HTTP de saída (`web.traceparent`, [ADR 0183](decisoes/0183-traceparent.md)). O `tracestate` também existe ([ADR 0203](decisoes/0203-tracestate.md)): com um `traceparent` válido, `trace.tracestate()` dá o `tracestate` recebido, com os cabeçalhos repetidos juntados numa lista e sem espaços nem membros vazios, para repassar sem mudança na chamada de saída. Um `tracestate` inválido (chave fora do formato, chave repetida, valor com `,` ou `=`) ou acima de 32 membros ou 512 bytes é descartado inteiro, e um trace aberto aqui não tem `tracestate`. O Baggage também existe ([ADR 0205](decisoes/0205-baggage.md)): `trace.baggage()` dá o `baggage` recebido, com ou sem `traceparent`, normalizado (cabeçalhos repetidos numa lista, sem espaços em volta de `=`, `;` e `,`) e com os valores ainda em percent-encoding, para repassar na chamada de saída. Um `baggage` inválido (chave que não é `token`, valor com espaço, `"`, `,`, `;` ou `\`) ou acima de 64 membros ou 8192 bytes é descartado inteiro; com `web.traceparent = false`, é ignorado. O conteúdo vem do cliente: não serve para autorização. Os spans OpenTelemetry e a propagação para jobs e brokers são planejados.
- **Amostragem:** *parent-based* + taxa configurável, com **tail sampling** recomendado no Collector (manter 100% dos erros e das requisições lentas).
- **Spans manuais:** `#[instrument]` (do `tracing`) funciona normalmente. `rors::span!("pricing.calculate")` é um atalho.

## 10.5 OpenTelemetry

```toml
# config/telemetry.toml
[otel]
enabled = true
endpoint = "${OTEL_EXPORTER_OTLP_ENDPOINT}"   # padrão: http://localhost:4317
protocol = "grpc"                              # ou "http/protobuf"
service_name = "ecommerce"
resource = { "deployment.environment" = "production", "service.version" = "${RORS_VERSION}" }

[otel.traces]
sampler = "parentbased_traceidratio"
ratio = 0.1

[otel.logs]
export = true          # logs também via OTLP, além do stdout

[otel.metrics]
interval = "15s"
prometheus = { enabled = true, path = "/metrics" }
```

- As variáveis padrão `OTEL_*` são respeitadas e têm precedência, o que facilita a integração com operadores Kubernetes e agentes de nuvem.
- `rors deploy` injeta `service.version`, `service.instance.id`, `k8s.*` e `cloud.*` automaticamente.
- `rors g otel-collector` gera um `otel-collector.yaml` com tail sampling, redação e exportadores para os backends escolhidos.

## 10.6 Prometheus

- Endpoint `/metrics` em formato texto Prometheus/OpenMetrics, com exemplars.
- `rors g monitoring --prometheus` gera:
  - `ServiceMonitor`/`PodMonitor` (Prometheus Operator) para Kubernetes;
  - **regras de gravação** (taxas e percentis pré-calculados);
  - **regras de alerta** derivadas dos SLOs (§10.8).

> **Estado ([ADR 0217](decisoes/0217-generate-monitoring-prometheus.md)):** `rors g monitoring --prometheus` cria `deploy/monitoring/prometheus/rules.yml` e, para o Prometheus Operator, `deploy/monitoring/kubernetes/service-monitor.yaml` (o token do `/metrics` vem do Secret `<app>-metrics`) e `prometheus-rule.yaml`, com as mesmas regras. As regras de gravação calculam a taxa, a fração de `5xx` e a latência p50, p95 e p99 por rota modelo. Os alertas cobrem o alvo fora do ar, mais de 5% de `5xx`, p99 acima de 1 s, falhas de jobs, fila parada, pool do banco acima de 90% e o `/metrics` sem conseguir ler as filas. Todos usam só métricas que o `/metrics` publica, e os limites são um ponto de partida. Os alertas dos SLOs saem do `--slo` (§10.8).

## 10.7 Grafana

`rors g monitoring --grafana` gera dashboards **como código** (JSON provisionável) específicos da aplicação, porque conhecem as fatias, as actions e as filas:

| Dashboard | Conteúdo |
|-----------|----------|
| **Visão geral** | Taxa, erros e latência (p50/p95/p99) por fatia, SLOs e error budget, deploys anotados |
| **Actions** | Top actions por latência e por erro, com link para os traces de exemplo |
| **Banco** | Pool (uso, espera), queries mais lentas por template, N+1 detectados, réplica vs. primário |
| **Jobs e outbox** | Profundidade e latência por fila, falhas, retries, lag do outbox |
| **Tempo real** | Conexões Cable/SSE, mensagens por segundo, clientes lentos desconectados |
| **Runtime** | Tokio (tarefas, latência do scheduler), memória, CPU, por instância |
| **Segurança** | Logins falhos, rate limits acionados, negações de autorização, violações de CSP |
| **IA** | Tokens e custo por modelo e por feature, latência de LLM, ferramentas mais chamadas, taxa de erro |

> **Estado ([ADR 0218](decisoes/0218-generate-monitoring-grafana.md)):** `rors g monitoring --grafana` cria em `deploy/monitoring/grafana/dashboards/` quatro dashboards sobre as métricas que o `/metrics` publica: **Visão geral** (taxa, fração de `5xx` e latência p50/p95/p99, por rota modelo e do app, e taxa, fração de `5xx` e p95 por fatia, pelo `rors_slice` ([ADR 0254](decisoes/0254-paineis-por-fatia.md)), com a variável `slice`, que filtra os painéis HTTP por uma ou mais fatias e, em "All", mostra também as séries sem fatia ([ADR 0256](decisoes/0256-variavel-de-fatia-no-dashboard.md))), **Banco** (pool, operações e N+1, por rota e por fatia ([ADR 0255](decisoes/0255-n-mais-1-por-fatia.md)), com a mesma variável `slice`, que filtra os dois painéis de N+1 ([ADR 0322](decisoes/0322-variavel-de-fatia-no-banco.md))), **Jobs** (profundidade, espera, falhas e duração por fila e job, e os eventos de domínio publicados e entregues por assinante, [ADR 0357](decisoes/0357-eventos-no-dashboard-de-jobs.md)) e **Runtime** (processo e Tokio). Também cria `deploy/monitoring/grafana/provisioning/dashboards.yaml`, com edição pela interface desligada, e, para o Kubernetes, `deploy/monitoring/grafana/kustomization.yaml`, com um `ConfigMap` por dashboard para o sidecar do Grafana ([ADR 0226](decisoes/0226-dashboards-como-configmap.md)). A fonte de dados vem da variável `datasource`. O error budget e o burn rate dos SLOs ficam num dashboard à parte, `slo.json`, gerado pelo `--slo` ([ADR 0220](decisoes/0220-dashboard-de-slos.md)). Todos os dashboards marcam os reinícios do app, com a anotação "Reinícios" sobre `process_start_time_seconds{job="<app>"} > time() - 120`. Cada deploy reinicia o processo, e uma queda também aparece. A anotação "Deploys" marca uma `service_version` ou um `commit` novos, que não existiam dois minutos antes ([ADR 0247](decisoes/0247-commit-no-binario.md)); um reinício sem deploy é queda ou reinício manual ([ADR 0246](decisoes/0246-versao-do-app-nas-metricas.md)). O Banco mostra a espera por conexão (p95 e p99) ([ADR 0245](decisoes/0245-reinicios-anotados-nos-dashboards.md)). Ainda são planejados: os links para traces e os dashboards de tempo real, segurança e IA, que dependem de métricas que ainda não existem. O `rors observability up` também é planejado.

**Ambiente local:** `rors observability up` sobe Grafana + Prometheus + Tempo + Loki (stack LGTM) via Docker Compose com os dashboards provisionados. Isso permite ver a telemetria real no desenvolvimento, além do painel `/_rors`.

## 10.8 SLOs como código

```toml
# config/slo.toml
[[slo]]
name = "checkout-availability"
match = { slice = "orders", kind = "command" }
objective = 99.9          # % de requisições sem 5xx
window = "30d"

[[slo]]
name = "catalog-latency"
match = { action = "products.index" }   # coluna NOME de `rors routes`
latency = { threshold = "250ms", objective = 99.0 }
```

> **Estado ([ADR 0219](decisoes/0219-slos-como-codigo.md)):** um SLO casa as requisições por rota modelo e método (`match = { routes = ["/orders", "/orders/{id}"], method = "POST" }`), pela fatia (`slice`), pelo tipo (`kind = "query"` ou `"command"`, os métodos de cada um) e pela action (`action`, o nome de `rors routes`), que o `/metrics` publica em `rors_slice` e `rors_action` (ADRs [0252](decisoes/0252-action-e-fatia-nas-metricas-http.md) e [0253](decisoes/0253-slo-por-fatia-tipo-e-action.md)); sem `match`, vale o app inteiro. `kind` e `method` não andam juntos, e uma fatia ou action com caracteres fora de letras, dígitos, `_`, `.` e `-` é recusada. O limite de latência precisa ser um dos limites do histograma do `/metrics` (5 ms, 10 ms, 25 ms, 50 ms, 75 ms, 100 ms, 250 ms, 500 ms, 750 ms, 1 s, 2,5 s, 5 s, 7,5 s ou 10 s; `200ms` seria recusado). A janela vai de 7 a 90 dias inteiros, com 30 por padrão. `rors g monitoring --slo` gera as regras do erro em cada janela, `slo:error_budget:remaining` e os alertas `RorsSloBurnRateFast` (pares 1h/5m e 6h/30m) e `RorsSloBurnRateSlow` (1d/2h e 3d/6h), com fatores 14,4, 6, 3 e 1 numa janela de 30 dias. O `--slo` também cria o dashboard `slo.json`, com o error budget restante e o burn rate de cada SLO ([ADR 0220](decisoes/0220-dashboard-de-slos.md)). Ainda é planejado o `deploy.guard = "slo"`.

A partir disso, o RoRs gera alertas Prometheus de **burn rate em múltiplas janelas** (padrão do Google SRE Workbook) e painéis de error budget. O `rors deploy` pode **bloquear deploys** quando o error budget estiver esgotado (`deploy.guard = "slo"`).

## 10.9 Saúde, erros e profiling

> **Estado (M6.2, [ADR 0029](decisoes/0029-readiness.md)):**
> - `/up` (liveness) e `/ready` (readiness, `web.ready_path`) existem.
> - O `/ready` responde `200` ou `503` com o estado de `database` (consulta trivial) e `migrations` (nenhuma `pending`), e `shutting_down` depois do sinal de desligamento.
> - Cada verificação tem o prazo `web.ready_timeout`. O resultado vale por 1 s, e a resposta não traz detalhes do erro, que vão para o log.
> - Cache e broker, rastreamento de erros e profiling são planejados.

| Recurso | Detalhe |
|---------|---------|
| `/up` (liveness) | Processo vivo. Não depende do banco |
| `/ready` (readiness) | Banco, migrations aplicadas, cache e broker acessíveis, e não está em shutdown |
| Rastreamento de erros | Integração Sentry (ou compatível) com `trace_id`, usuário, release e source maps do frontend |
| Profiling contínuo | `pprof` opcional + exportação para Pyroscope/Grafana Profiles. `rors ops profile --cpu 30s` em produção |
| Painel `/_rors` (dev) | Visão local dos mesmos dados: requisições, queries, N+1, jobs, e-mails, eventos, traces ([§10.10](#1010-painel-de-desenvolvimento-_rors)) |
| Acesso para agentes | Os mesmos dados ficam expostos via ferramentas MCP somente leitura (`rors.traces.search`, `rors.logs.tail`), para que agentes de IA depurem com evidência real, ver [IA nativa](14-ia-nativa.md) |

## 10.10 Painel de desenvolvimento (`/_rors`)

> **Estado (M6.8 e M6.9, ADRs [0035](decisoes/0035-painel-de-desenvolvimento.md) e [0036](decisoes/0036-consultas-por-requisicao-e-n-mais-1.md)):** existem as requisições recentes com as consultas de cada uma e o N+1 marcado, as rotas, as filas de jobs, as migrations e os e-mails capturados (M6.10, [ADR 0037](decisoes/0037-preview-de-emails-no-painel.md)), em HTML e em JSON, e o plano de cada consulta gravada ([ADR 0171](decisoes/0171-plano-no-painel.md)). O trace de cada requisição também existe ([ADR 0204](decisoes/0204-trace-no-painel.md)): na tabela, o `request_id` leva a `/_rors/trace?request_id=<id>`, com a requisição, as consultas dela e as linhas de log emitidas durante ela, da mais antiga à mais nova; `/_rors/api/trace?request_id=<id>` dá o mesmo em JSON. Um id que nada tem é `404`, e um fora do formato (até 128 letras, dígitos, `.`, `_`, `:` ou `-`) é `400` e fica sem link. Os eventos são planejados.

O painel só existe em `development` e `test`. Em outro ambiente não há rota nem gravação, e o caminho responde `404`. Ele só atende conexões diretas do loopback (`127.0.0.1`, `::1`): de outra rede, com um cabeçalho de proxy ou com método diferente de `GET`/`HEAD`, a resposta também é `404`.

| Caminho | Conteúdo |
|---------|----------|
| `/_rors` | Página HTML, sem JavaScript, com as seções abaixo e as 100 linhas de log mais recentes (seção "Logs") |
| `/_rors/api/requests` | As `panel.max_requests` requisições mais recentes, da mais nova à mais antiga: método, caminho sem a query string, modelo da rota, status, duração, id da requisição e as consultas ao banco (`queries`), agrupadas pelo SQL, com o tempo e a marca de N+1 ([docs/04 §4.7](04-camada-de-dados.md#47-relacionamentos)). Só o SQL com os marcadores, nunca os valores. As do próprio painel não entram. Com `.tenant::<T>()`, o campo `tenant` diz em que tenant a action rodou, e `?tenant=<id>`, aqui e em `/_rors?tenant=<id>` (junto com os jobs), mostra só as requisições dele; um valor que não é inteiro positivo dá `error`, nunca a lista de todas ([ADR 0410](decisoes/0410-requisicoes-do-painel-por-tenant.md)) |
| `/_rors/plan?request=<id>&query=<n>` | O plano da consulta `n` da requisição `id`, pelo link "plano" de cada SQL ([ADR 0171](decisoes/0171-plano-no-painel.md)): `EXPLAIN QUERY PLAN` no SQLite e `EXPLAIN (GENERIC_PLAN)` no PostgreSQL 16 ou mais novo, sem os valores dos parâmetros e sem executar o comando. Só o SQL que o painel gravou; `404` se a requisição já saiu do painel, `500` com a mensagem do banco (`RORS-DB-039`) se o plano não sai |
| `/_rors/api/plan?request=<id>&query=<n>` | O mesmo plano em JSON (`request`, `query`, `sql`, `plan`, `error`), lido pela ferramenta MCP `query_plan` ([ADR 0172](decisoes/0172-query-plan-no-mcp.md)); um plano que o banco recusou vem com `plan: null` e o `error` |
| `/_rors/api/routes` | As rotas, no formato do `rors routes --json`, com `deprecated` nas de um prefixo de `[[web.deprecations]]`; no HTML, o aviso fica ao lado do caminho ([ADR 0329](decisoes/0329-depreciacao-no-painel.md)) |
| `/_rors/api/jobs` | As filas (`ready`, `scheduled`, `running`, `failed`) e os 20 últimos jobs que falharam; `enabled: false` sem `.jobs()`. Com `?tenant=<id>`, aqui e em `/_rors?tenant=<id>`, só os jobs do tenant, com o campo `tenant`; um valor que não é inteiro positivo dá `error`, nunca a lista de todos. Na página, o tenant de cada job falho leva a esse filtro ([ADR 0401](decisoes/0401-painel-de-jobs-por-tenant.md)) |
| `/_rors/api/migrations` | O estado das migrations, como no `db status`; `enabled: false` sem banco |
| `/_rors/mail` | Os 50 e-mails capturados mais recentes (`mailer.delivery` = `file` ou `memory`), inclusive os enviados por um worker em outro processo; `?id=<id>` mostra um deles, com o texto e o HTML num `<iframe sandbox>`. A seção "Previews" lista as funções `#[mail_preview]`, e `?preview=<nome>` renderiza uma sem enviar nada ([ADR 0145](decisoes/0145-previews-de-email.md)); preview que falha responde `500` com o erro |
| `/_rors/mail/html?id=<id>` ou `?preview=<nome>` | O HTML do e-mail, com CSP própria: nenhum script, nenhum formulário, origem opaca |
| `/_rors/api/mail` | Os mesmos e-mails em JSON, com os corpos, e os `previews` (nome, arquivo e linha); `enabled: false` sem `.mailer()` |
| `/_rors/api/logs` | As 500 linhas de log mais recentes, da mais nova à mais antiga (instante em ms, nível, alvo, mensagem e campos), já filtradas por `log.level`, guardadas desde o boot do app ([ADR 0152](decisoes/0152-logs-tail.md)). As emitidas durante uma requisição trazem o `request_id` dela ([ADR 0153](decisoes/0153-traces-search.md)), e as emitidas no escopo de um tenant trazem o `tenant`; `?tenant=<id>` mostra só as dele, também na seção Logs de `/_rors?tenant=<id>` ([ADR 0423](decisoes/0423-logs-do-painel-por-tenant.md)) |

```toml
[panel]
enabled = true          # mesmo ligado, só em development e test
path = "/_rors"
max_requests = 200      # de 1 a 10000, em memória
```

Saída real do `examples/hello` em desenvolvimento:

```text
$ RORS__SERVER__PORT=3917 ./hello serve &
$ curl -s localhost:3917/products/1 > /dev/null
$ curl -s localhost:3917/_rors/api/requests
{"max":200,"requests":[{"at_ms":1796650305971,"duration_ms":0.36,"id":2,"method":"GET","path":"/products/1","request_id":"01a250b4-09b3-768f-85e1-7d6707bae333","route":"/products/{id}","status":200},{"at_ms":1796650305964,"duration_ms":0.303,"id":1,"method":"GET","path":"/up","request_id":"01a250b4-09ac-7660-aebc-9209c60153b8","route":"/up","status":200}]}
$ curl -s -o /dev/null -w "%{http_code}\n" -H "X-Forwarded-For: 203.0.113.9" localhost:3917/_rors
404
```

As consultas de uma requisição, na mesma execução (`GET /categories`, a entrada mais nova):

```json
{"at_ms": 1796650991420, "duration_ms": 11.645, "id": 2, "method": "GET", "path": "/categories", "queries": {"count": 2, "templates": [{"count": 1, "errors": 0, "n_plus_one": false, "sql": "SELECT COUNT(*) AS \"count\" FROM \"categories\"", "total_ms": 5.002}, {"count": 1, "errors": 0, "n_plus_one": false, "sql": "SELECT \"id\", \"name\", \"slug\", \"description\", \"parent_id\", \"created_at\", \"updated_at\" FROM \"categories\" ORDER BY \"name\" ASC NULLS LAST, \"id\" ASC LIMIT 20 OFFSET 0", "total_ms": 4.763}], "total_ms": 9.764, "untracked": 0}, "request_id": "01a250be-7f3c-75b8-a76c-00692a20d88f", "route": "/categories", "status": 200}
```

Um e-mail enviado pelo worker em outro processo (`./hello worker`, entrega `file`), visto pelo painel do servidor:

```text
$ curl -s -H 'Content-Type: application/json' -d '{"email":"ana@exemplo.com","message":"O pedido 42 chegou?"}' localhost:3917/contato
$ curl -s localhost:3917/_rors/api/mail
{
    "enabled": true,
    "transport": "file",
    "mails": [
        {
            "id": "<id>",
            "at_ms": 1796652052719,
            "from": "Loja Exemplo <nao-responda@loja.exemplo>",
            "to": [
                "Atendimento <contato@loja.exemplo>"
            ],
            "reply_to": "ana@exemplo.com",
            "subject": "Contato pelo site",
            "text": "Mensagem de ana@exemplo.com:\n\nO pedido 42 chegou?"
        }
    ]
}
```

(Formatado com `python3 -m json.tool`; o id real, um UUID v7, foi trocado por `<id>`.)

Num contêiner com a porta publicada, o acesso de fora chega por outra interface e recebe `404`: abra o painel de dentro do contêiner ou por um túnel até o loopback.

