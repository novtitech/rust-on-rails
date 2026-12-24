//! `rors generate monitoring --grafana` (ADR 0218): dashboards do Grafana como código (JSON
//! provisionável) sobre as métricas que o `/metrics` publica, e o arquivo de provisionamento.

use std::borrow::Cow;

use serde_json::{Value, json};

use super::slo::Slo;

/// Pasta dos dashboards gerados.
pub const DASHBOARDS: &str = "deploy/monitoring/grafana/dashboards";
/// Provisionamento dos dashboards por arquivo.
pub const PROVISIONING: &str = "deploy/monitoring/grafana/provisioning/dashboards.yaml";
/// O dashboard dos SLOs, gerado com `--slo` (ADR 0220).
pub const SLO_DASHBOARD: &str = "deploy/monitoring/grafana/dashboards/slo.json";
/// Os dashboards como `ConfigMap`s para o sidecar do Grafana (ADR 0226).
pub const KUSTOMIZATION: &str = "deploy/monitoring/grafana/kustomization.yaml";

/// Limite do `uid` de um dashboard no Grafana.
const MAX_UID: usize = 40;
/// Prefixo do nome do app no `uid` (o sufixo mais longo, `-database`, tem 9 bytes).
const UID_PREFIX: usize = MAX_UID - 9;

/// Um painel: título, descrição, unidade do Grafana, tipo e consultas (`expr`, legenda).
struct Panel {
    title: &'static str,
    description: &'static str,
    unit: &'static str,
    kind: Kind,
    targets: Vec<(String, Cow<'static, str>)>,
}

#[derive(Clone, Copy)]
enum Kind {
    TimeSeries,
    Stat,
}

/// Seletor de uma métrica sempre com o `job` da aplicação (o mesmo das regras do Prometheus).
struct Sel<'a>(&'a str);

impl Sel<'_> {
    fn of(&self, metric: &str) -> String {
        format!("{metric}{{job=\"{}\"}}", self.0)
    }

    fn with(&self, metric: &str, extra: &str) -> String {
        format!("{metric}{{job=\"{}\",{extra}}}", self.0)
    }
}

/// Os dashboards: nome do arquivo (sem `.json`) e conteúdo.
pub fn dashboards(app: &str) -> Vec<(String, String)> {
    let sel = Sel(app);
    [
        ("overview", "Visão geral", overview(&sel), vec![slice_variable(&sel)]),
        ("database", "Banco", database(&sel), vec![slice_variable(&sel)]),
        ("jobs", "Jobs", jobs(&sel), vec![]),
        ("runtime", "Runtime", runtime(&sel), vec![]),
    ]
    .into_iter()
    .map(|(file, title, panels, vars)| {
        (format!("{DASHBOARDS}/{file}.json"), pretty(&dashboard(app, file, title, &panels, vars)))
    })
    .collect()
}

fn pretty(dashboard: &Value) -> String {
    // `to_string_pretty` de um `Value` não falha: as chaves são sempre strings.
    serde_json::to_string_pretty(dashboard).unwrap_or_default() + "\n"
}

/// O dashboard dos SLOs (ADR 0220): error budget restante e burn rate de cada SLO, sobre as
/// regras de `slo-rules.yml`. O burn rate é o erro dividido pelo budget: 1 gasta o budget
/// exatamente na janela do SLO.
pub fn slo_dashboard(app: &str, slos: &[Slo]) -> String {
    let each = |record: &dyn Fn(&Slo) -> String| -> Vec<(String, Cow<'static, str>)> {
        slos.iter().map(|slo| (record(slo), Cow::Owned(slo.name().to_owned()))).collect()
    };
    let sel = |slo: &Slo| format!("{{job=\"{app}\",slo=\"{}\"}}", slo.name());
    let burn = |window: &'static str| {
        move |slo: &Slo| format!("slo:sli_error:ratio_rate{window}{} / {}", sel(slo), slo.budget_text())
    };
    let remaining = |slo: &Slo| format!("slo:error_budget:remaining{}", sel(slo));
    let panels = vec![
        Panel {
            title: "Error budget restante",
            description: "Fração do error budget que resta na janela de cada SLO (negativa: estourou).",
            unit: "percentunit",
            kind: Kind::Stat,
            targets: each(&remaining),
        },
        Panel {
            title: "Error budget restante ao longo do tempo",
            description: "A mesma fração, para ver quando o budget começou a cair.",
            unit: "percentunit",
            kind: Kind::TimeSeries,
            targets: each(&remaining),
        },
        Panel {
            title: "Burn rate em 1h",
            description: "Erro em 1h dividido pelo budget; RorsSloBurnRateFast dispara acima de 14,4 numa janela de 30 dias.",
            unit: "short",
            kind: Kind::TimeSeries,
            targets: each(&burn("1h")),
        },
        Panel {
            title: "Burn rate em 6h",
            description: "Erro em 6h dividido pelo budget; RorsSloBurnRateFast dispara acima de 6 numa janela de 30 dias.",
            unit: "short",
            kind: Kind::TimeSeries,
            targets: each(&burn("6h")),
        },
        Panel {
            title: "Burn rate em 3d",
            description: "Erro em 3 dias dividido pelo budget; acima de 1, o budget acaba antes do fim da janela.",
            unit: "short",
            kind: Kind::TimeSeries,
            targets: each(&burn("3d")),
        },
        Panel {
            title: "Requisições ruins na janela do SLO",
            description: "Fração de requisições ruins (5xx ou acima do limite de latência) na janela de cada SLO.",
            unit: "percentunit",
            kind: Kind::TimeSeries,
            targets: each(&|slo: &Slo| format!("slo:sli_error:ratio_rate{}d{}", slo.days(), sel(slo))),
        },
    ];
    pretty(&dashboard(app, "slo", "SLOs", &panels, vec![]))
}

/// O `uid` estável do dashboard: o nome do app (até 31 bytes, ASCII) e o sufixo.
fn uid(app: &str, suffix: &str) -> String {
    let prefix = app.get(..UID_PREFIX).unwrap_or(app).trim_end_matches('-');
    format!("{prefix}-{suffix}")
}

/// Um dashboard com os painéis e, depois da fonte de dados, as variáveis `vars`.
fn dashboard(app: &str, file: &str, title: &str, panels: &[Panel], vars: Vec<Value>) -> Value {
    let datasource = json!({ "type": "prometheus", "uid": "${datasource}" });
    let panels: Vec<Value> = panels
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // Dois painéis por linha, 12 colunas de 24 e 8 de altura.
            let x = if i % 2 == 0 { 0 } else { 12 };
            let y = (i / 2) * 8;
            let targets: Vec<Value> = p
                .targets
                .iter()
                .enumerate()
                .map(|(n, (expr, legend))| {
                    json!({ "datasource": datasource, "expr": expr, "legendFormat": legend, "refId": ref_id(n) })
                })
                .collect();
            let options = match p.kind {
                Kind::TimeSeries => json!({
                    "legend": { "displayMode": "list", "placement": "bottom", "showLegend": true },
                    "tooltip": { "mode": "multi", "sort": "desc" }
                }),
                Kind::Stat => json!({ "reduceOptions": { "calcs": ["lastNotNull"], "fields": "", "values": false } }),
            };
            json!({
                "id": i + 1,
                "type": match p.kind { Kind::TimeSeries => "timeseries", Kind::Stat => "stat" },
                "title": p.title,
                "description": p.description,
                "datasource": datasource,
                "gridPos": { "h": 8, "w": 12, "x": x, "y": y },
                "fieldConfig": { "defaults": { "unit": p.unit }, "overrides": [] },
                "options": options,
                "targets": targets
            })
        })
        .collect();
    let mut templating = vec![json!({
        "name": "datasource",
        "label": "Prometheus",
        "type": "datasource",
        "query": "prometheus",
        "current": {},
        "hide": 0
    })];
    templating.extend(vars);
    json!({
        "uid": uid(app, file),
        "title": format!("{app} · {title}"),
        "description": format!("Gerado por `rors generate monitoring --grafana` (ADR 0218) sobre o /metrics de {app}."),
        "tags": ["rors", app],
        "editable": true,
        "schemaVersion": 39,
        "version": 1,
        "timezone": "browser",
        "refresh": "30s",
        "time": { "from": "now-6h", "to": "now" },
        "links": [{ "type": "dashboards", "tags": [app], "asDropdown": true, "title": app, "includeVars": true }],
        "templating": { "list": templating },
        "annotations": { "list": [restarts(app, &datasource), deploys(app, &datasource)] },
        "panels": panels
    })
}

/// Janela, em segundos, em que um processo novo marca o gráfico.
const RESTART_WINDOW: u32 = 120;

/// Anotação dos reinícios (ADR 0245): um processo do app que subiu nos últimos dois minutos.
/// Cada deploy reinicia o app; uma queda também aparece. A comparação com `time()` pega também
/// as instâncias novas (pods), que a `changes()` de uma série só não veria.
fn restarts(app: &str, datasource: &Value) -> Value {
    json!({
        "name": "Reinícios",
        "datasource": datasource,
        "enable": true,
        "iconColor": "orange",
        "expr": format!("process_start_time_seconds{{job=\"{app}\"}} > time() - {RESTART_WINDOW}"),
        "step": "60s",
        "titleFormat": "Reinício",
        "textFormat": "{{instance}}"
    })
}

/// Anotação dos deploys (ADR 0246 e 0247): uma versão do app (`service_version`, de
/// `App::builder().version(..)`) ou um commit (`commit`, do `rors build`) que não existia dois
/// minutos antes. Sem nenhum dos dois no `/metrics`, não aparece nada.
fn deploys(app: &str, datasource: &Value) -> Value {
    let info = format!("rors_build_info{{job=\"{app}\"}}");
    json!({
        "name": "Deploys",
        "datasource": datasource,
        "enable": true,
        "iconColor": "blue",
        "expr": format!(
            "group by (service_version, commit) ({info}) unless group by (service_version, commit) ({info} offset {RESTART_WINDOW}s)"
        ),
        "step": "60s",
        "titleFormat": "Deploy",
        "textFormat": "{{service_version}} {{commit}}"
    })
}

/// `A` a `Z` e depois `R26`, `R27`…: o Grafana só exige que sejam únicos no painel.
fn ref_id(n: usize) -> String {
    u8::try_from(n).ok().filter(|n| *n < 26).map_or_else(|| format!("R{n}"), |n| char::from(b'A' + n).to_string())
}

fn ts(
    title: &'static str,
    description: &'static str,
    unit: &'static str,
    targets: Vec<(String, &'static str)>,
) -> Panel {
    Panel { title, description, unit, kind: Kind::TimeSeries, targets: borrowed(targets) }
}

fn borrowed(targets: Vec<(String, &'static str)>) -> Vec<(String, Cow<'static, str>)> {
    targets.into_iter().map(|(expr, legend)| (expr, Cow::Borrowed(legend))).collect()
}

const RATE: &str = "[$__rate_interval]";

/// O filtro das séries HTTP pela variável `slice` da Visão geral (ADR 0256) e das de N+1 do
/// Banco (ADR 0322).
const SLICE_FILTER: &str = "rors_slice=~\"$slice\"";

/// A variável `slice` da Visão geral e do Banco: as fatias que o `/metrics` publica em
/// `rors_slice` (ADR 0252), várias de uma vez, e "All" (`.*`, que inclui as séries sem fatia) por
/// padrão. Os valores vêm do histograma HTTP nos dois dashboards: uma fatia sem N+1 continua na
/// lista do Banco (ADR 0322).
fn slice_variable(s: &Sel<'_>) -> Value {
    let query = format!("label_values({}, rors_slice)", s.of("http_server_request_duration_seconds_count"));
    json!({
        "name": "slice",
        "label": "Fatia",
        "type": "query",
        "datasource": { "type": "prometheus", "uid": "${datasource}" },
        "definition": query,
        "query": { "query": query, "refId": "slice" },
        "multi": true,
        "includeAll": true,
        "allValue": ".*",
        "current": { "text": "All", "value": "$__all" },
        "refresh": 2,
        "sort": 1,
        "hide": 0
    })
}

fn overview(s: &Sel<'_>) -> Vec<Panel> {
    let count = "http_server_request_duration_seconds_count";
    let bucket = "http_server_request_duration_seconds_bucket";
    // Toda série HTTP passa pela variável `slice` (ADR 0256); com "All" (`.*`), as séries sem
    // fatia (404, actions fora de `features::<fatia>::`) também entram.
    let http = |metric: &str, extra: &str| {
        if extra.is_empty() { s.with(metric, SLICE_FILTER) } else { s.with(metric, &format!("{SLICE_FILTER},{extra}")) }
    };
    let errors = http(count, "http_response_status_code=~\"5..\"");
    let sliced = http(count, "rors_slice!=\"\"");
    let sliced_errors = http(count, "rors_slice!=\"\",http_response_status_code=~\"5..\"");
    let quantile =
        |q: &str, by: &str| format!("histogram_quantile({q}, sum by ({by}le) (rate({}{RATE})))", http(bucket, ""));
    vec![
        ts(
            "Requisições por segundo, por rota",
            "Taxa de requisições por rota modelo (sem a rota: 404 e afins).",
            "reqps",
            vec![(format!("sum by (http_route) (rate({}{RATE}))", http(count, "")), "{{http_route}}")],
        ),
        ts(
            "Fração de 5xx, por rota",
            "Respostas 5xx sobre o total, por rota modelo; o alerta RorsHighErrorRate dispara acima de 5% no app.",
            "percentunit",
            vec![(
                format!(
                    "sum by (http_route) (rate({errors}{RATE})) / sum by (http_route) (rate({}{RATE}))",
                    http(count, "")
                ),
                "{{http_route}}",
            )],
        ),
        ts(
            "Latência p50, p95 e p99",
            "Percentis da duração das requisições de todo o app.",
            "s",
            vec![(quantile("0.5", ""), "p50"), (quantile("0.95", ""), "p95"), (quantile("0.99", ""), "p99")],
        ),
        ts(
            "Latência p99, por rota",
            "As rotas mais lentas aparecem no topo da dica.",
            "s",
            vec![(quantile("0.99", "http_route, "), "{{http_route}}")],
        ),
        // Por fatia (ADR 0254): só as séries com `rors_slice` (ADR 0252); sem rota ou fora de
        // `features::<fatia>::`, a série fica de fora.
        ts(
            "Requisições por segundo, por fatia",
            "Taxa de requisições das actions de cada fatia (src/features/<fatia>).",
            "reqps",
            vec![(format!("sum by (rors_slice) (rate({sliced}{RATE}))"), "{{rors_slice}}")],
        ),
        ts(
            "Fração de 5xx, por fatia",
            "Respostas 5xx sobre o total das actions de cada fatia.",
            "percentunit",
            vec![(
                format!(
                    "sum by (rors_slice) (rate({sliced_errors}{RATE})) / sum by (rors_slice) (rate({sliced}{RATE}))"
                ),
                "{{rors_slice}}",
            )],
        ),
        ts(
            "Latência p95, por fatia",
            "Percentil 95 da duração das actions de cada fatia.",
            "s",
            vec![(
                format!(
                    "histogram_quantile(0.95, sum by (rors_slice, le) (rate({}{RATE})))",
                    http(bucket, "rors_slice!=\"\"")
                ),
                "{{rors_slice}}",
            )],
        ),
        ts(
            "Respostas por status",
            "Taxa de respostas por código HTTP.",
            "reqps",
            vec![(
                format!("sum by (http_response_status_code) (rate({}{RATE}))", http(count, "")),
                "{{http_response_status_code}}",
            )],
        ),
        ts(
            "Requisições em andamento",
            "Requisições abertas, por instância.",
            "short",
            vec![(format!("sum by (instance) ({})", s.of("http_server_active_requests")), "{{instance}}")],
        ),
    ]
}

fn database(s: &Sel<'_>) -> Vec<Panel> {
    let bucket = "db_client_operation_duration_seconds_bucket";
    let wait = "db_client_connection_wait_time_seconds_bucket";
    vec![
        ts(
            "Conexões do pool",
            "Conexões em uso e ociosas somadas nas instâncias, e o máximo somado.",
            "short",
            vec![
                (
                    format!("sum by (db_client_connection_state) ({})", s.of("db_client_connection_count")),
                    "{{db_client_connection_state}}",
                ),
                (format!("sum({})", s.of("db_client_connection_max")), "máximo"),
            ],
        ),
        ts(
            "Uso do pool, por instância",
            "Conexões em uso sobre o máximo; o alerta RorsDbPoolSaturated dispara acima de 90%.",
            "percentunit",
            vec![(
                format!(
                    "sum by (instance) ({}) / sum by (instance) ({})",
                    s.with("db_client_connection_count", "db_client_connection_state=\"used\""),
                    s.of("db_client_connection_max")
                ),
                "{{instance}}",
            )],
        ),
        ts(
            "Espera por conexão, p95 e p99",
            "Quanto as consultas fora de transação esperaram por uma conexão livre (ADR 0240); espera alta com latência baixa é pool pequeno.",
            "s",
            vec![
                (format!("histogram_quantile(0.95, sum by (le) (rate({}{RATE})))", s.of(wait)), "p95"),
                (format!("histogram_quantile(0.99, sum by (le) (rate({}{RATE})))", s.of(wait)), "p99"),
            ],
        ),
        ts(
            "Operações por segundo",
            "Operações no banco por tipo.",
            "ops",
            vec![(
                format!(
                    "sum by (db_operation_name) (rate({}{RATE}))",
                    s.of("db_client_operation_duration_seconds_count")
                ),
                "{{db_operation_name}}",
            )],
        ),
        ts(
            "Latência p95, por operação",
            "Percentil 95 da duração das operações no banco.",
            "s",
            vec![(
                format!("histogram_quantile(0.95, sum by (db_operation_name, le) (rate({}{RATE})))", s.of(bucket)),
                "{{db_operation_name}}",
            )],
        ),
        ts(
            "Prováveis N+1, por rota",
            "Requisições em que o detector viu a mesma consulta repetida (docs/10).",
            "short",
            vec![(
                // Só as rotas das fatias escolhidas (ADR 0322); "All" inclui as sem fatia.
                format!("sum by (http_route) (increase({}{RATE}))", s.with("rors_db_n_plus_one_total", SLICE_FILTER)),
                "{{http_route}}",
            )],
        ),
        // Por fatia (ADR 0255), como os painéis HTTP da Visão geral (ADR 0254).
        ts(
            "Prováveis N+1, por fatia",
            "Requisições com N+1 nas actions de cada fatia (src/features/<fatia>).",
            "short",
            vec![(
                format!(
                    "sum by (rors_slice) (increase({}{RATE}))",
                    s.with("rors_db_n_plus_one_total", &format!("{SLICE_FILTER},rors_slice!=\"\""))
                ),
                "{{rors_slice}}",
            )],
        ),
        // O cache (ADR 0480 e ADR 0481): a taxa de acerto e as operações por resultado.
        ts(
            "Taxa de acerto do cache",
            "Fração das leituras do cache (get e fetch) que acharam um valor válido; baixa demais, o prazo ou a chave não servem.",
            "percentunit",
            vec![(
                format!(
                    "sum(rate({}{RATE})) / sum(rate({}{RATE}))",
                    s.with("rors_cache_reads_total", "result=\"hit\""),
                    s.of("rors_cache_reads_total")
                ),
                "acertos",
            )],
        ),
        ts(
            "Cache: leituras e gravações por segundo, por resultado",
            "Leituras (hit, miss, error, timeout) e gravações (stored, error, timeout); error e timeout vêm do serviço `database` (cache.timeout).",
            "ops",
            vec![
                (format!("sum by (result) (rate({}{RATE}))", s.of("rors_cache_reads_total")), "leitura: {{result}}"),
                (format!("sum by (result) (rate({}{RATE}))", s.of("rors_cache_writes_total")), "gravação: {{result}}"),
            ],
        ),
    ]
}

fn jobs(s: &Sel<'_>) -> Vec<Panel> {
    // As filas vêm do banco, lidas por toda instância: `max`, não `sum`, para não contar em dobro.
    // O nome do job chega em `exported_job`: o `job` é o do alvo do scrape.
    vec![
        ts(
            "Jobs por fila e estado",
            "Profundidade das filas (lida do banco a cada scrape).",
            "short",
            vec![(format!("max by (queue, state) ({})", s.of("rors_jobs_queue_depth")), "{{queue}} · {{state}}")],
        ),
        ts(
            "Espera do job pronto mais antigo",
            "O alerta RorsJobsQueueStuck dispara acima de 5 minutos.",
            "s",
            vec![(format!("max by (queue) ({})", s.of("rors_jobs_queue_latency_seconds")), "{{queue}}")],
        ),
        ts(
            "Enfileirados por segundo",
            "Jobs enfileirados por fila, somados nas instâncias.",
            "ops",
            vec![(format!("sum by (queue) (rate({}{RATE}))", s.of("rors_jobs_enqueued_total")), "{{queue}}")],
        ),
        ts(
            "Falhas por segundo, por job",
            "Tentativas que falharam; veja os detalhes com `<app> jobs failed`.",
            "ops",
            vec![(
                format!("sum by (queue, exported_job) (rate({}{RATE}))", s.of("rors_jobs_failed_total")),
                "{{queue}} · {{exported_job}}",
            )],
        ),
        ts(
            "Duração p95, por job",
            "Percentil 95 da duração das tentativas.",
            "s",
            vec![(
                format!(
                    "histogram_quantile(0.95, sum by (exported_job, le) (rate({}{RATE})))",
                    s.of("rors_jobs_duration_seconds_bucket")
                ),
                "{{exported_job}}",
            )],
        ),
        // Eventos de domínio (ADR 0356): contadores de cada processo, somados nas instâncias.
        ts(
            "Eventos publicados por segundo",
            "Publicações (`emit`) de cada evento de domínio, somadas nas instâncias.",
            "ops",
            vec![(format!("sum by (event) (rate({}{RATE}))", s.of("rors_events_emitted_total")), "{{event}}")],
        ),
        ts(
            "Entregas de eventos por segundo, por assinante",
            "Entregas concluídas e tentativas que falharam; a falha se repete até 5 vezes, depois fica em `<app> jobs failed`.",
            "ops",
            vec![
                (
                    format!("sum by (event, subscriber) (rate({}{RATE}))", s.of("rors_events_delivered_total")),
                    "{{event}} → {{subscriber}}",
                ),
                (
                    format!("sum by (event, subscriber) (rate({}{RATE}))", s.of("rors_events_failed_total")),
                    "{{event}} → {{subscriber}} (falhas)",
                ),
            ],
        ),
        // Webhooks enviados (ADR 0427): entregas por destino e falhas por destino e motivo.
        ts(
            "Webhooks enviados por segundo, por destino",
            "Respostas 2xx e tentativas que falharam, pelo motivo (`status`, `timeout`, `private_address`…); o alerta RorsWebhooksFailing dispara com mais de 5 falhas em 30 minutos.",
            "ops",
            vec![
                (
                    format!("sum by (destination) (rate({}{RATE}))", s.of("rors_webhooks_delivered_total")),
                    "{{destination}}",
                ),
                (
                    format!("sum by (destination, reason) (rate({}{RATE}))", s.of("rors_webhooks_failed_total")),
                    "{{destination}} ({{reason}})",
                ),
            ],
        ),
        Panel {
            title: "Coleta do /metrics",
            description: "1 quando o /metrics leu as filas no último scrape em todas as instâncias; 0 se alguma falhou.",
            unit: "short",
            kind: Kind::Stat,
            targets: borrowed(vec![(
                format!("min by (collector) ({})", s.of("rors_metrics_collector_success")),
                "{{collector}}",
            )]),
        },
    ]
}

fn runtime(s: &Sel<'_>) -> Vec<Panel> {
    vec![
        Panel {
            title: "Instâncias no ar",
            description: "Alvos que responderam ao último scrape do /metrics.",
            unit: "short",
            kind: Kind::Stat,
            targets: borrowed(vec![(format!("sum({})", s.of("up")), "instâncias")]),
        },
        ts(
            "Memória residente",
            "Por instância (só Linux).",
            "bytes",
            vec![(s.of("process_resident_memory_bytes"), "{{instance}}")],
        ),
        ts(
            "CPU",
            "Núcleos usados por instância (só Linux).",
            "short",
            vec![(format!("rate({}{RATE})", s.of("process_cpu_seconds_total")), "{{instance}}")],
        ),
        ts(
            "Tarefas vivas do Tokio",
            "Tarefas assíncronas por instância.",
            "short",
            vec![(s.of("rors_runtime_alive_tasks"), "{{instance}}")],
        ),
        ts(
            "Fila global do Tokio",
            "Tarefas esperando um worker; crescer sem parar indica CPU saturada ou bloqueio no runtime.",
            "short",
            vec![(s.of("rors_runtime_global_queue_depth"), "{{instance}}")],
        ),
        ts(
            "Workers do Tokio",
            "Threads de trabalho do runtime, por instância.",
            "short",
            vec![(s.of("rors_runtime_workers"), "{{instance}}")],
        ),
    ]
}

/// Um `ConfigMap` por dashboard (`stems`: os arquivos sem `.json`), com o rótulo que o sidecar do
/// Grafana procura e nomes sem o hash do kustomize: cada `apply` troca o mesmo `ConfigMap`, em vez
/// de deixar o anterior para trás com um dashboard repetido.
pub fn kustomization(app: &str, stems: &[&str]) -> String {
    let generators: String = stems
        .iter()
        .map(|stem| format!("  - name: {app}-dashboard-{stem}\n    files:\n      - dashboards/{stem}.json\n"))
        .collect();
    format!(
        "# Os dashboards de `{app}` como ConfigMaps (gerado por `rors generate monitoring --grafana`, ADR 0226),\n\
         # para o sidecar do Grafana (kube-prometheus-stack), que carrega os ConfigMaps com o rótulo\n\
         # grafana_dashboard: \"1\" e, com sidecar.dashboards.folderAnnotation=grafana_folder, os põe na pasta\n\
         # do app. Aplique no namespace que o sidecar observa:\n\
         #   kubectl apply -k deploy/monitoring/grafana -n <namespace>\n\
         # Os JSON são a fonte: edite-os aqui e aplique de novo.\n\
         apiVersion: kustomize.config.k8s.io/v1beta1\nkind: Kustomization\ngeneratorOptions:\n  \
         disableNameSuffixHash: true\n  labels:\n    grafana_dashboard: \"1\"\n  annotations:\n    grafana_folder: {app}\n\
         configMapGenerator:\n{generators}"
    )
}

/// O provisionamento por arquivo: o Grafana lê os JSON de `path`.
pub fn provisioning(app: &str) -> String {
    format!(
        "# Provisionamento dos dashboards de `{app}` (gerado por `rors generate monitoring --grafana`, ADR 0218).\n\
         # Copie para /etc/grafana/provisioning/dashboards/ e monte deploy/monitoring/grafana/dashboards/\n\
         # em /var/lib/grafana/dashboards/{app}. Os dashboards pedem a fonte de dados Prometheus na\n\
         # variável `datasource`. Edite os JSON aqui, não na interface: allowUiUpdates é false.\n\
         apiVersion: 1\n\
         providers:\n  \
           - name: {app}\n    \
             folder: {app}\n    \
             type: file\n    \
             disableDeletion: true\n    \
             allowUiUpdates: false\n    \
             options:\n      \
               path: /var/lib/grafana/dashboards/{app}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As séries que o `/metrics` publica (rors-web `metrics.rs` e `runtime_metrics.rs`) e o `up`
    /// do Prometheus.
    const PUBLISHED: &[&str] = &[
        "up",
        "http_server_request_duration_seconds_count",
        "http_server_request_duration_seconds_bucket",
        "http_server_active_requests",
        "db_client_connection_count",
        "db_client_connection_max",
        "db_client_connection_wait_time_seconds_bucket",
        "process_start_time_seconds",
        "rors_build_info",
        "db_client_operation_duration_seconds_count",
        "db_client_operation_duration_seconds_bucket",
        "rors_db_n_plus_one_total",
        "rors_jobs_queue_depth",
        "rors_jobs_queue_latency_seconds",
        "rors_jobs_enqueued_total",
        "rors_jobs_failed_total",
        "rors_jobs_duration_seconds_bucket",
        "rors_events_emitted_total",
        "rors_events_delivered_total",
        "rors_events_failed_total",
        "rors_webhooks_delivered_total",
        "rors_webhooks_failed_total",
        "rors_cache_reads_total",
        "rors_cache_writes_total",
        "rors_metrics_collector_success",
        "process_resident_memory_bytes",
        "process_cpu_seconds_total",
        "rors_runtime_alive_tasks",
        "rors_runtime_global_queue_depth",
        "rors_runtime_workers",
    ];

    /// Os nomes seguidos de `{` numa expressão (com `:` das regras de gravação): as métricas selecionadas.
    fn selected(expr: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut rest = expr;
        while let Some(open) = rest.find('{') {
            let before = &rest[..open];
            let name: String = before
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let close = rest[open..].find('}').unwrap() + open;
            out.push((name, rest[open + 1..close].to_owned()));
            rest = &rest[close + 1..];
        }
        out
    }

    fn parsed(app: &str) -> Vec<(String, Value)> {
        dashboards(app).into_iter().map(|(path, text)| (path, serde_json::from_str(&text).unwrap())).collect()
    }

    #[test]
    fn every_query_selects_a_published_metric_of_the_app() {
        let mut metrics = 0;
        for (path, dashboard) in parsed("minha-loja") {
            for panel in dashboard["panels"].as_array().unwrap() {
                assert_eq!(panel["datasource"]["uid"], "${datasource}", "{path}");
                for target in panel["targets"].as_array().unwrap() {
                    let expr = target["expr"].as_str().unwrap();
                    assert_eq!(target["datasource"]["uid"], "${datasource}");
                    let found = selected(expr);
                    assert!(!found.is_empty(), "{expr}");
                    for (name, labels) in found {
                        assert!(PUBLISHED.contains(&name.as_str()), "{path}: `{name}` não é publicada");
                        assert!(labels.starts_with("job=\"minha-loja\""), "{path}: {expr}");
                        metrics += 1;
                    }
                }
            }
        }
        assert!(metrics >= 25, "{metrics}");
    }

    #[test]
    fn the_overview_groups_the_actions_by_slice() {
        let dashboards = parsed("loja");
        let overview = &dashboards.iter().find(|(path, _)| path.ends_with("/overview.json")).unwrap().1;
        let expr = |title: &str| {
            let panel = overview["panels"].as_array().unwrap().iter().find(|p| p["title"] == title).unwrap();
            assert_eq!(panel["targets"][0]["legendFormat"], "{{rors_slice}}", "{title}");
            panel["targets"][0]["expr"].as_str().unwrap().to_owned()
        };
        assert_eq!(
            expr("Requisições por segundo, por fatia"),
            "sum by (rors_slice) (rate(http_server_request_duration_seconds_count{job=\"loja\",rors_slice=~\"$slice\",rors_slice!=\"\"}[$__rate_interval]))"
        );
        assert_eq!(
            expr("Fração de 5xx, por fatia"),
            "sum by (rors_slice) (rate(http_server_request_duration_seconds_count{job=\"loja\",rors_slice=~\"$slice\",rors_slice!=\"\",\
             http_response_status_code=~\"5..\"}[$__rate_interval])) / sum by (rors_slice) \
             (rate(http_server_request_duration_seconds_count{job=\"loja\",rors_slice=~\"$slice\",rors_slice!=\"\"}[$__rate_interval]))"
        );
        assert_eq!(
            expr("Latência p95, por fatia"),
            "histogram_quantile(0.95, sum by (rors_slice, le) \
             (rate(http_server_request_duration_seconds_bucket{job=\"loja\",rors_slice=~\"$slice\",rors_slice!=\"\"}[$__rate_interval])))"
        );
    }

    #[test]
    fn the_overview_filters_every_http_query_by_the_slice_variable() {
        let dashboards = parsed("loja");
        let overview = &dashboards.iter().find(|(path, _)| path.ends_with("/overview.json")).unwrap().1;
        let vars = overview["templating"]["list"].as_array().unwrap();
        assert_eq!(vars.len(), 2, "datasource e slice");
        let slice = &vars[1];
        assert_eq!(slice["name"], "slice");
        assert_eq!(
            slice["query"]["query"],
            "label_values(http_server_request_duration_seconds_count{job=\"loja\"}, rors_slice)"
        );
        assert_eq!(slice["allValue"], ".*", "All inclui as séries sem fatia");
        assert_eq!((slice["multi"].as_bool(), slice["includeAll"].as_bool()), (Some(true), Some(true)));
        let mut http = 0;
        for panel in overview["panels"].as_array().unwrap() {
            for target in panel["targets"].as_array().unwrap() {
                let expr = target["expr"].as_str().unwrap();
                if expr.contains("http_server_request_duration_seconds") {
                    for (name, labels) in selected(expr) {
                        assert!(
                            labels.starts_with("job=\"loja\",rors_slice=~\"$slice\""),
                            "{name} sem o filtro da fatia: {expr}"
                        );
                    }
                    http += 1;
                } else {
                    assert!(!expr.contains("$slice"), "série sem rors_slice não filtra: {expr}");
                }
            }
        }
        assert!(http >= 8, "{http}");
        for (path, dashboard) in &dashboards {
            if !path.ends_with("/overview.json") && !path.ends_with("/database.json") {
                assert_eq!(dashboard["templating"]["list"].as_array().unwrap().len(), 1, "{path}");
            }
        }
    }

    #[test]
    fn the_database_dashboard_counts_the_n_plus_one_by_slice() {
        let dashboards = parsed("loja");
        let database = &dashboards.iter().find(|(path, _)| path.ends_with("/database.json")).unwrap().1;
        let panel =
            database["panels"].as_array().unwrap().iter().find(|p| p["title"] == "Prováveis N+1, por fatia").unwrap();
        assert_eq!(
            panel["targets"][0]["expr"],
            "sum by (rors_slice) (increase(rors_db_n_plus_one_total{job=\"loja\",rors_slice=~\"$slice\",rors_slice!=\"\"}[$__rate_interval]))"
        );
        assert_eq!(panel["targets"][0]["legendFormat"], "{{rors_slice}}");
    }

    #[test]
    fn the_database_dashboard_filters_the_n_plus_one_by_the_slice_variable() {
        let dashboards = parsed("loja");
        let overview = &dashboards.iter().find(|(path, _)| path.ends_with("/overview.json")).unwrap().1;
        let database = &dashboards.iter().find(|(path, _)| path.ends_with("/database.json")).unwrap().1;
        let vars = database["templating"]["list"].as_array().unwrap();
        assert_eq!(vars.len(), 2, "datasource e slice");
        assert_eq!(vars[1], overview["templating"]["list"][1], "a mesma variável da Visão geral");
        let mut n_plus_one = 0;
        for panel in database["panels"].as_array().unwrap() {
            for target in panel["targets"].as_array().unwrap() {
                let expr = target["expr"].as_str().unwrap();
                if expr.contains("rors_db_n_plus_one_total") {
                    assert!(expr.contains("{job=\"loja\",rors_slice=~\"$slice\""), "{expr}");
                    n_plus_one += 1;
                } else {
                    assert!(!expr.contains("$slice"), "série sem rors_slice não filtra: {expr}");
                }
            }
        }
        assert_eq!(n_plus_one, 2, "os painéis por rota e por fatia");
        let route =
            database["panels"].as_array().unwrap().iter().find(|p| p["title"] == "Prováveis N+1, por rota").unwrap();
        assert_eq!(
            route["targets"][0]["expr"],
            "sum by (http_route) (increase(rors_db_n_plus_one_total{job=\"loja\",rors_slice=~\"$slice\"}[$__rate_interval]))"
        );
    }

    #[test]
    fn every_dashboard_marks_the_restarts_of_the_app() {
        let mut all = parsed("minha-loja");
        let slo = slos("[[slo]]\nname = \"api\"\nobjective = 99.9\n");
        all.push(("slo".into(), serde_json::from_str(&slo_dashboard("minha-loja", &slo)).unwrap()));
        for (path, dashboard) in all {
            let list = dashboard["annotations"]["list"].as_array().unwrap();
            assert_eq!(list.len(), 2, "{path}");
            let deploy = &list[1];
            assert_eq!(deploy["name"], "Deploys", "{path}");
            assert_eq!(deploy["datasource"]["uid"], "${datasource}", "{path}");
            assert_eq!(
                deploy["expr"],
                "group by (service_version, commit) (rors_build_info{job=\"minha-loja\"}) unless group by (service_version, commit) (rors_build_info{job=\"minha-loja\"} offset 120s)",
                "{path}"
            );
            assert_eq!(deploy["textFormat"], "{{service_version}} {{commit}}", "{path}");
            for (name, labels) in selected(deploy["expr"].as_str().unwrap()) {
                assert!(PUBLISHED.contains(&name.as_str()), "{path}: `{name}` não é publicada");
                assert_eq!(labels, "job=\"minha-loja\"", "{path}");
            }
            let restart = &list[0];
            assert_eq!(restart["name"], "Reinícios", "{path}");
            assert_eq!(restart["datasource"]["uid"], "${datasource}", "{path}");
            assert_eq!(restart["expr"], "process_start_time_seconds{job=\"minha-loja\"} > time() - 120", "{path}");
            for (name, _) in selected(restart["expr"].as_str().unwrap()) {
                assert!(PUBLISHED.contains(&name.as_str()), "{path}: `{name}` não é publicada");
            }
        }
    }

    #[test]
    fn the_jobs_dashboard_shows_the_domain_events_and_their_deliveries() {
        let (_, jobs) = parsed("minha-loja").into_iter().find(|(p, _)| p.ends_with("jobs.json")).unwrap();
        let exprs = |title: &str| -> Vec<String> {
            let panel = jobs["panels"].as_array().unwrap().iter().find(|p| p["title"] == title).expect(title);
            assert_eq!(panel["fieldConfig"]["defaults"]["unit"], "ops");
            panel["targets"].as_array().unwrap().iter().map(|t| t["expr"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(
            exprs("Eventos publicados por segundo"),
            ["sum by (event) (rate(rors_events_emitted_total{job=\"minha-loja\"}[$__rate_interval]))"]
        );
        assert_eq!(
            exprs("Entregas de eventos por segundo, por assinante"),
            [
                "sum by (event, subscriber) (rate(rors_events_delivered_total{job=\"minha-loja\"}[$__rate_interval]))",
                "sum by (event, subscriber) (rate(rors_events_failed_total{job=\"minha-loja\"}[$__rate_interval]))",
            ]
        );
    }

    #[test]
    fn the_jobs_dashboard_shows_outgoing_webhooks_by_destination_and_reason() {
        let (_, jobs) = parsed("minha-loja").into_iter().find(|(p, _)| p.ends_with("jobs.json")).unwrap();
        let title = "Webhooks enviados por segundo, por destino";
        let panel = jobs["panels"].as_array().unwrap().iter().find(|p| p["title"] == title).expect(title);
        let exprs: Vec<&str> =
            panel["targets"].as_array().unwrap().iter().map(|t| t["expr"].as_str().unwrap()).collect();
        assert_eq!(
            exprs,
            [
                "sum by (destination) (rate(rors_webhooks_delivered_total{job=\"minha-loja\"}[$__rate_interval]))",
                "sum by (destination, reason) (rate(rors_webhooks_failed_total{job=\"minha-loja\"}[$__rate_interval]))",
            ]
        );
    }

    #[test]
    fn the_database_dashboard_shows_the_cache_hit_ratio_and_its_operations() {
        let (_, database) = parsed("minha-loja").into_iter().find(|(p, _)| p.ends_with("database.json")).unwrap();
        let exprs = |title: &str| -> Vec<String> {
            let panel = database["panels"].as_array().unwrap().iter().find(|p| p["title"] == title).expect(title);
            panel["targets"].as_array().unwrap().iter().map(|t| t["expr"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(
            exprs("Taxa de acerto do cache"),
            ["sum(rate(rors_cache_reads_total{job=\"minha-loja\",result=\"hit\"}[$__rate_interval])) \
              / sum(rate(rors_cache_reads_total{job=\"minha-loja\"}[$__rate_interval]))"]
        );
        assert_eq!(
            exprs("Cache: leituras e gravações por segundo, por resultado"),
            [
                "sum by (result) (rate(rors_cache_reads_total{job=\"minha-loja\"}[$__rate_interval]))",
                "sum by (result) (rate(rors_cache_writes_total{job=\"minha-loja\"}[$__rate_interval]))",
            ]
        );
    }

    #[test]
    fn the_database_dashboard_shows_the_wait_for_a_connection() {
        let (_, database) = parsed("minha-loja").into_iter().find(|(p, _)| p.ends_with("database.json")).unwrap();
        let panel = database["panels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["title"] == "Espera por conexão, p95 e p99")
            .expect("painel da espera");
        let exprs: Vec<&str> =
            panel["targets"].as_array().unwrap().iter().map(|t| t["expr"].as_str().unwrap()).collect();
        assert_eq!(
            exprs,
            [
                "histogram_quantile(0.95, sum by (le) (rate(db_client_connection_wait_time_seconds_bucket{job=\"minha-loja\"}[$__rate_interval])))",
                "histogram_quantile(0.99, sum by (le) (rate(db_client_connection_wait_time_seconds_bucket{job=\"minha-loja\"}[$__rate_interval])))",
            ]
        );
        assert_eq!(panel["fieldConfig"]["defaults"]["unit"], "s");
    }

    #[test]
    fn the_dashboards_are_valid_and_their_uids_are_stable_and_short() {
        let app = "a".repeat(63);
        let all = parsed(&app);
        let files: Vec<&str> = all.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(
            files,
            [
                "deploy/monitoring/grafana/dashboards/overview.json",
                "deploy/monitoring/grafana/dashboards/database.json",
                "deploy/monitoring/grafana/dashboards/jobs.json",
                "deploy/monitoring/grafana/dashboards/runtime.json",
            ]
        );
        let mut uids = std::collections::BTreeSet::new();
        for (path, d) in &all {
            let uid = d["uid"].as_str().unwrap();
            assert!(uid.len() <= MAX_UID, "uid longo demais em {path}");
            assert!(uids.insert(uid.to_owned()), "uid repetido em {path}");
            assert_eq!(d["templating"]["list"][0]["type"], "datasource", "{path}");
            let panels = d["panels"].as_array().unwrap();
            let mut ids = std::collections::BTreeSet::new();
            let mut cells = std::collections::BTreeSet::new();
            for p in panels {
                assert!(ids.insert(p["id"].as_u64().unwrap()), "{path}: id repetido");
                let g = &p["gridPos"];
                let (x, y, w) = (g["x"].as_u64().unwrap(), g["y"].as_u64().unwrap(), g["w"].as_u64().unwrap());
                assert!(x + w <= 24, "{path}: painel fora da grade");
                assert!(cells.insert((x, y)), "{path}: painéis sobrepostos");
                assert!(!p["fieldConfig"]["defaults"]["unit"].as_str().unwrap().is_empty());
            }
        }
        assert_eq!(uid("minha-loja", "jobs"), "minha-loja-jobs");
        assert_eq!(uid(&format!("{}-b", "a".repeat(30)), "jobs"), format!("{}-jobs", "a".repeat(30)));
    }

    #[test]
    fn the_provisioning_points_at_the_dashboards_and_refuses_ui_edits() {
        let text = provisioning("loja");
        assert!(text.contains("apiVersion: 1\nproviders:\n  - name: loja\n"), "{text}");
        assert!(text.contains("      path: /var/lib/grafana/dashboards/loja\n"), "{text}");
        assert!(text.contains("    allowUiUpdates: false\n"), "{text}");
    }

    fn slos(text: &str) -> Vec<Slo> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/slo.toml"), text).unwrap();
        super::super::slo::load(dir.path()).unwrap()
    }

    #[test]
    fn the_slo_dashboard_reads_the_recorded_series_of_each_slo() {
        let slos = slos(
            "[[slo]]\nname = \"api\"\nobjective = 99.9\n\n[[slo]]\nname = \"lento\"\nwindow = \"28d\"\n\
             latency = { threshold = \"500ms\", objective = 99.0 }\n",
        );
        let rules = super::super::slo::groups("loja", &slos);
        let d: Value = serde_json::from_str(&slo_dashboard("loja", &slos)).unwrap();
        assert_eq!(d["uid"], "loja-slo");
        let mut exprs = Vec::new();
        for panel in d["panels"].as_array().unwrap() {
            assert_eq!(panel["datasource"]["uid"], "${datasource}");
            let legends: Vec<&str> =
                panel["targets"].as_array().unwrap().iter().map(|t| t["legendFormat"].as_str().unwrap()).collect();
            assert_eq!(legends, ["api", "lento"], "uma série por SLO");
            for target in panel["targets"].as_array().unwrap() {
                exprs.push(target["expr"].as_str().unwrap().to_owned());
            }
        }
        for expr in &exprs {
            for (name, labels) in selected(expr) {
                assert!(rules.contains(&format!("- record: {name}\n")), "`{name}` não é gravada por slo-rules.yml");
                assert!(labels.starts_with("job=\"loja\",slo=\""), "{expr}");
            }
        }
        assert!(
            exprs.contains(&"slo:sli_error:ratio_rate1h{job=\"loja\",slo=\"api\"} / 0.001".to_owned()),
            "{exprs:?}"
        );
        assert!(exprs.contains(&"slo:sli_error:ratio_rate28d{job=\"loja\",slo=\"lento\"}".to_owned()), "{exprs:?}");
    }

    #[test]
    fn many_slos_get_unique_ref_ids() {
        let text: String = (0..40).map(|i| format!("[[slo]]\nname = \"s{i}\"\nobjective = 99.0\n")).collect();
        let d: Value = serde_json::from_str(&slo_dashboard("loja", &slos(&text))).unwrap();
        let ids: std::collections::BTreeSet<&str> =
            d["panels"][0]["targets"].as_array().unwrap().iter().map(|t| t["refId"].as_str().unwrap()).collect();
        assert_eq!(ids.len(), 40);
        assert_eq!(ref_id(0), "A");
        assert_eq!(ref_id(25), "Z");
        assert_eq!(ref_id(26), "R26");
    }
}
