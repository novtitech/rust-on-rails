//! `rors generate monitoring` (ADRs 0217, 0218 e 0219): com `--prometheus`, regras de gravação e
//! de alerta do Prometheus sobre as métricas que o `/metrics` publica, e o `ServiceMonitor` e o
//! `PrometheusRule` do Prometheus Operator; com `--grafana`, dashboards do Grafana como código e
//! o provisionamento; com `--slo`, os alertas de burn rate dos SLOs de `config/slo.toml`. Nada é
//! sobrescrito.

mod grafana;
mod slo;

use std::path::Path;

use anyhow::{Result, bail};

use crate::data::Plan;

const RULES: &str = "deploy/monitoring/prometheus/rules.yml";
const SERVICE_MONITOR: &str = "deploy/monitoring/kubernetes/service-monitor.yaml";
const PROMETHEUS_RULE: &str = "deploy/monitoring/kubernetes/prometheus-rule.yaml";

/// O que gerar.
#[derive(Clone, Copy, Debug, Default)]
pub struct Targets {
    pub prometheus: bool,
    pub grafana: bool,
    pub slo: bool,
}

/// `rors generate monitoring [--prometheus] [--grafana] [--slo]`.
///
/// # Errors
///
/// Nada escolhido, fora de um projeto, nome de crate que não vira nome do Kubernetes, SLOs
/// inválidos ou arquivo que já existe.
pub fn generate(root: &Path, targets: Targets) -> Result<Plan> {
    if !targets.prometheus && !targets.grafana && !targets.slo {
        bail!(
            "escolha o que gerar: `--prometheus` (regras e Prometheus Operator), `--grafana` (dashboards) ou `--slo` \
             (alertas de burn rate de config/slo.toml), um ou mais"
        );
    }
    if !root.join("rors.toml").is_file() {
        bail!("rors.toml não encontrado: execute dentro de um projeto RoRs");
    }
    let app = k8s_name(&crate::generate::crate_name(root)?)?;
    let mut plan = Plan::default();
    if targets.prometheus {
        let groups = groups(&app);
        plan.create(root, RULES, format!("{}{groups}", rules_header(&app)))?;
        plan.create(root, SERVICE_MONITOR, service_monitor(&app))?;
        plan.create(root, PROMETHEUS_RULE, prometheus_rule(&app, &app, "rules.yml", &groups))?;
    }
    if targets.slo {
        let slos = slo::load(root)?;
        let groups = slo::groups(&app, &slos);
        plan.create(root, slo::SLO_RULES, format!("{}{groups}", slo::header(&app)))?;
        let name = format!("{}-slo", app.get(..59).unwrap_or(&app).trim_end_matches('-'));
        plan.create(root, slo::SLO_PROMETHEUS_RULE, prometheus_rule(&app, &name, "slo-rules.yml", &groups))?;
        plan.create(root, grafana::SLO_DASHBOARD, grafana::slo_dashboard(&app, &slos))?;
    }
    if targets.grafana {
        for (rel, content) in grafana::dashboards(&app) {
            plan.create(root, &rel, content)?;
        }
        plan.create(root, grafana::PROVISIONING, grafana::provisioning(&app))?;
        let mut stems = vec!["overview", "database", "jobs", "runtime"];
        if targets.slo || root.join(grafana::SLO_DASHBOARD).is_file() {
            stems.push("slo");
        }
        plan.create(root, grafana::KUSTOMIZATION, grafana::kustomization(&app, &stems))?;
    }
    Ok(plan)
}

/// Os avisos do que o gerador não pode fazer sozinho: com `--slo` depois do `--grafana`, a
/// `kustomization.yaml` dos dashboards (que nunca é sobrescrita) não tem o `slo.json`.
pub fn warnings(root: &Path, targets: Targets) -> Vec<String> {
    let kustomization = std::fs::read_to_string(root.join(grafana::KUSTOMIZATION)).unwrap_or_default();
    if targets.slo && !targets.grafana && !kustomization.is_empty() && !kustomization.contains("dashboards/slo.json") {
        return vec![format!(
            "acrescente o dashboard dos SLOs ao configMapGenerator de {}: \
             `- name: <app>-dashboard-slo` com `files: [dashboards/slo.json]`",
            grafana::KUSTOMIZATION
        )];
    }
    Vec::new()
}

/// O próximo passo mostrado depois de gerar.
pub fn next_step(targets: Targets) -> &'static str {
    match (targets.prometheus || targets.slo, targets.grafana) {
        (true, true) => {
            "promtool check rules nos arquivos de deploy/monitoring/prometheus/, ajuste os limites e provisione os \
             dashboards"
        }
        (false, true) => {
            "provisione deploy/monitoring/grafana/ no Grafana (no Kubernetes, kubectl apply -k deploy/monitoring/grafana) \
             e escolha a fonte de dados Prometheus"
        }
        _ if !targets.prometheus => "promtool check rules deploy/monitoring/prometheus/slo-rules.yml",
        _ => "promtool check rules deploy/monitoring/prometheus/rules.yml e ajuste os limites dos alertas",
    }
}

/// O nome da crate como nome do Kubernetes (RFC 1123: minúsculas, dígitos e `-`, até 63).
fn k8s_name(krate: &str) -> Result<String> {
    let name = krate.replace('_', "-");
    let ok = !name.is_empty()
        && name.len() <= 63
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !ok {
        bail!("o nome da crate `{krate}` não vira um nome do Kubernetes (minúsculas, dígitos e `-`, até 63)");
    }
    Ok(name)
}

fn rules_header(app: &str) -> String {
    format!(
        "# Regras do Prometheus para `{app}` (geradas por `rors generate monitoring --prometheus`, ADR 0217).\n\
         # Sobre as métricas do `/metrics` (docs/10 §10.3). Carregue em `rule_files` do prometheus.yml; no\n\
         # Kubernetes, use ../kubernetes/prometheus-rule.yaml. Os limites são um ponto de partida: ajuste-os.\n\
         # Confira com: promtool check rules deploy/monitoring/prometheus/rules.yml\n"
    )
}

/// Os SLOs de `config/slo.toml` para a análise do canary (ADR 0237): o nome e o limite da fração
/// de erros em 5 minutos, o mesmo do alerta de burn rate rápido (ou 1, se o SLO não tem esse
/// alerta). Sem o arquivo, ou com um SLO inválido, o erro do `rors g monitoring --slo`.
pub(crate) fn canary_limits(root: &Path) -> Result<Vec<(String, String)>> {
    Ok(slo::load(root)?.iter().map(|s| (s.name().to_owned(), s.canary_limit())).collect())
}

/// Os grupos de regras, com o `job` da aplicação no alvo (o `ServiceMonitor` gerado usa o nome
/// do serviço, `{app}`).
fn groups(app: &str) -> String {
    let job = format!("job=\"{app}\"");
    format!(
        r#"groups:
  - name: {app}.recording
    rules:
      # Requisições por segundo, por rota modelo.
      - record: http_route:http_server_requests:rate5m
        expr: sum by (job, http_route) (rate(http_server_request_duration_seconds_count{{{job}}}[5m]))
      # Fração de respostas 5xx, por rota modelo.
      - record: http_route:http_server_errors:ratio_rate5m
        expr: |
          sum by (job, http_route) (rate(http_server_request_duration_seconds_count{{{job},http_response_status_code=~"5.."}}[5m]))
          /
          sum by (job, http_route) (rate(http_server_request_duration_seconds_count{{{job}}}[5m]))
      # Latência p50, p95 e p99, por rota modelo.
      - record: http_route:http_server_request_duration_seconds:p50_5m
        expr: histogram_quantile(0.5, sum by (job, http_route, le) (rate(http_server_request_duration_seconds_bucket{{{job}}}[5m])))
      - record: http_route:http_server_request_duration_seconds:p95_5m
        expr: histogram_quantile(0.95, sum by (job, http_route, le) (rate(http_server_request_duration_seconds_bucket{{{job}}}[5m])))
      - record: http_route:http_server_request_duration_seconds:p99_5m
        expr: histogram_quantile(0.99, sum by (job, http_route, le) (rate(http_server_request_duration_seconds_bucket{{{job}}}[5m])))
  - name: {app}.alerts
    rules:
      - alert: RorsTargetDown
        expr: up{{{job}}} == 0
        for: 5m
        labels:
          severity: critical
        annotations:
          summary: "{app}: a instância {{{{ $labels.instance }}}} não responde ao scrape do /metrics"
          description: "Confira o processo, o /ready e o acesso ao /metrics (metrics.token ou metrics.allow_networks)."
      - alert: RorsHighErrorRate
        expr: |
          sum by (job) (rate(http_server_request_duration_seconds_count{{{job},http_response_status_code=~"5.."}}[5m]))
          /
          sum by (job) (rate(http_server_request_duration_seconds_count{{{job}}}[5m]))
          > 0.05
        for: 10m
        labels:
          severity: critical
        annotations:
          summary: "{app}: mais de 5% das respostas são 5xx"
          description: "Veja a regra http_route:http_server_errors:ratio_rate5m para achar a rota e os logs com o request_id."
      - alert: RorsHighLatency
        expr: |
          histogram_quantile(0.99, sum by (job, le) (rate(http_server_request_duration_seconds_bucket{{{job}}}[5m])))
          > 1
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{app}: p99 das requisições acima de 1s"
          description: "Veja a regra http_route:http_server_request_duration_seconds:p99_5m e o histograma do banco (db_client_operation_duration_seconds)."
      - alert: RorsJobsFailing
        # O nome do job vem no rótulo `exported_job`: o `job` é o do alvo do scrape.
        expr: sum by (job, queue) (increase(rors_jobs_failed_total{{{job}}}[30m])) > 5
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "{app}: mais de 5 falhas de jobs em 30 minutos na fila {{{{ $labels.queue }}}}"
          description: "Veja os jobs que falharam com `<app> jobs failed` e o erro de cada um."
      - alert: RorsWebhooksFailing
        expr: sum by (job, destination, reason) (increase(rors_webhooks_failed_total{{{job}}}[30m])) > 5
        for: 5m
        labels:
          severity: warning
        annotations:
          summary: "{app}: mais de 5 falhas de webhooks enviados ao destino {{{{ $labels.destination }}}} em 30 minutos ({{{{ $labels.reason }}}})"
          description: "Com reason=status, quem recebe responde fora de 2xx; com private_address, o host resolve para a rede interna (RORS-HOOK-002). Veja o erro com `<app> jobs failed`."
      - alert: RorsCacheFailing
        expr: |
          sum by (job) (rate(rors_cache_reads_total{{{job},result=~"error|timeout"}}[5m]))
          /
          sum by (job) (rate(rors_cache_reads_total{{{job}}}[5m]))
          > 0.05
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{app}: mais de 5% das leituras do cache falham ou estouram o cache.timeout"
          description: "As páginas continuam respondendo (o fetch calcula), mas sem o cache. Com result=timeout, o banco está lento; veja o log (warn) e db_client_operation_duration_seconds."
      - alert: RorsJobsQueueStuck
        expr: max by (job, queue) (rors_jobs_queue_latency_seconds{{{job}}}) > 300
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{app}: o job pronto mais antigo da fila {{{{ $labels.queue }}}} espera há mais de 5 minutos"
          description: "Falta worker, ou os jobs demoram mais que a chegada; veja rors_jobs_queue_depth e rors_jobs_duration_seconds."
      - alert: RorsDbPoolSaturated
        expr: |
          sum by (job, instance) (db_client_connection_count{{{job},db_client_connection_state="used"}})
          /
          sum by (job, instance) (db_client_connection_max{{{job}}})
          > 0.9
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{app}: mais de 90% das conexões do pool em uso em {{{{ $labels.instance }}}}"
          description: "Aumente database.pool.max_connections ou procure consultas lentas e N+1 (rors_db_n_plus_one_total)."
      - alert: RorsMetricsCollectorFailing
        expr: rors_metrics_collector_success{{{job}}} == 0
        for: 10m
        labels:
          severity: warning
        annotations:
          summary: "{app}: o /metrics não consegue ler {{{{ $labels.collector }}}} (as métricas de filas ficam desatualizadas)"
          description: "Veja o log da aplicação: o banco pode estar fora ou lento."
"#
    )
}

fn service_monitor(app: &str) -> String {
    format!(
        r#"# ServiceMonitor do Prometheus Operator para `{app}` (gerado por `rors generate monitoring --prometheus`).
# Espera um Service com o rótulo app.kubernetes.io/name: {app} e a porta de nome `http`. O /metrics
# exige o token de `metrics.token` (RORS__METRICS__TOKEN no app): guarde-o no Secret {app}-metrics,
# chave `token`, por exemplo com
#   kubectl create secret generic {app}-metrics --from-literal=token="$(openssl rand -hex 32)"
# e use o mesmo valor em RORS__METRICS__TOKEN. Nunca escreva o token neste arquivo.
apiVersion: monitoring.coreos.com/v1
kind: ServiceMonitor
metadata:
  name: {app}
  labels:
    app.kubernetes.io/name: {app}
spec:
  jobLabel: app.kubernetes.io/name
  selector:
    matchLabels:
      app.kubernetes.io/name: {app}
  endpoints:
    - port: http
      path: /metrics
      interval: 30s
      authorization:
        type: Bearer
        credentials:
          name: {app}-metrics
          key: token
"#
    )
}

/// O `PrometheusRule` de nome `name` com os grupos de `../prometheus/<source>`.
fn prometheus_rule(app: &str, name: &str, source: &str, groups: &str) -> String {
    let spec: String =
        groups.lines().map(|line| if line.is_empty() { "\n".to_owned() } else { format!("  {line}\n") }).collect();
    format!(
        "# PrometheusRule do Prometheus Operator para `{app}`: as mesmas regras de ../prometheus/{source}\n\
         # (geradas por `rors generate monitoring`). Mude as duas cópias juntas.\n\
         apiVersion: monitoring.coreos.com/v1\n\
         kind: PrometheusRule\n\
         metadata:\n  name: {name}\n  labels:\n    app.kubernetes.io/name: {app}\n\
         spec:\n{spec}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMETHEUS: Targets = Targets { prometheus: true, grafana: false, slo: false };
    const GRAFANA: Targets = Targets { prometheus: false, grafana: true, slo: false };
    const SLO: Targets = Targets { prometheus: false, grafana: false, slo: true };

    fn project(name: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("rors.toml"), "[app]\n").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), format!("[package]\nname = \"{name}\"\n")).unwrap();
        dir
    }

    #[test]
    fn the_rules_the_service_monitor_and_the_prometheus_rule_are_planned() {
        let dir = project("minha_loja");
        let plan = generate(dir.path(), PROMETHEUS).unwrap();
        let files = plan.preview();
        let file = |rel: &str| files.iter().find(|(p, _)| p == rel).map(|(_, c)| c.clone()).expect(rel);
        let rules = file(RULES);
        assert!(rules.contains("  - name: minha-loja.alerts\n"), "{rules}");
        assert!(rules.contains("up{job=\"minha-loja\"} == 0"), "{rules}");
        for alert in [
            "RorsHighErrorRate",
            "RorsHighLatency",
            "RorsJobsQueueStuck",
            "RorsDbPoolSaturated",
            "RorsWebhooksFailing",
            "RorsCacheFailing",
        ] {
            assert!(rules.contains(&format!("- alert: {alert}\n")), "{alert}");
        }
        // Só métricas que o `/metrics` publica.
        for metric in [
            "http_server_request_duration_seconds_count",
            "http_server_request_duration_seconds_bucket",
            "rors_jobs_failed_total",
            "rors_jobs_queue_latency_seconds",
            "db_client_connection_count",
            "db_client_connection_max",
            "rors_metrics_collector_success",
            "rors_webhooks_failed_total",
            "rors_cache_reads_total",
        ] {
            assert!(rules.contains(metric), "{metric}");
        }
        assert!(
            rules.contains("rors_cache_reads_total{job=\"minha-loja\",result=~\"error|timeout\"}[5m]"),
            "o alerta do cache conta só as falhas e os prazos: {rules}"
        );
        assert!(rules.contains("{{ $labels.destination }}"), "o destino do webhook chega ao alerta");
        assert!(rules.contains("{{ $labels.queue }}"), "o template do Alertmanager sobrevive ao format!");

        let monitor = file(SERVICE_MONITOR);
        assert!(monitor.contains("kind: ServiceMonitor\n") && monitor.contains("name: minha-loja-metrics\n"));
        assert!(monitor.contains("jobLabel: app.kubernetes.io/name"), "{monitor}");

        let rule = file(PROMETHEUS_RULE);
        assert!(
            rule.contains("kind: PrometheusRule\n")
                && rule.contains("spec:\n  groups:\n    - name: minha-loja.recording\n")
        );
        let body = rules.split_once("groups:\n").unwrap().1;
        let nested = rule.split_once("  groups:\n").unwrap().1;
        let unindented: String = nested.lines().map(|l| l.strip_prefix("  ").unwrap_or(l).to_owned() + "\n").collect();
        assert_eq!(unindented, body, "as duas cópias das regras são iguais");
        assert!(!rule.lines().any(|l| l.ends_with(' ')), "sem espaço no fim da linha");
    }

    #[test]
    fn nothing_is_overwritten_and_bad_names_are_refused() {
        let dir = project("loja");
        generate(dir.path(), PROMETHEUS).unwrap().apply(dir.path(), false).unwrap();
        assert!(generate(dir.path(), PROMETHEUS).unwrap_err().to_string().contains("já existe"));
        assert!(k8s_name("Loja").is_err() && k8s_name("-loja").is_err() && k8s_name(&"a".repeat(64)).is_err());
        assert_eq!(k8s_name("minha_loja").unwrap(), "minha-loja");
        let outside = tempfile::tempdir().unwrap();
        assert!(generate(outside.path(), PROMETHEUS).unwrap_err().to_string().contains("rors.toml"));
    }

    #[test]
    fn grafana_plans_the_dashboards_and_the_provisioning_only() {
        let dir = project("minha_loja");
        let files: Vec<String> = generate(dir.path(), GRAFANA).unwrap().preview().into_iter().map(|(p, _)| p).collect();
        assert_eq!(
            files,
            [
                "deploy/monitoring/grafana/dashboards/overview.json",
                "deploy/monitoring/grafana/dashboards/database.json",
                "deploy/monitoring/grafana/dashboards/jobs.json",
                "deploy/monitoring/grafana/dashboards/runtime.json",
                "deploy/monitoring/grafana/provisioning/dashboards.yaml",
                "deploy/monitoring/grafana/kustomization.yaml",
            ]
        );
        let both = Targets { prometheus: true, grafana: true, slo: false };
        assert_eq!(generate(dir.path(), both).unwrap().preview().len(), 9);
        let none = generate(dir.path(), Targets::default()).unwrap_err().to_string();
        assert!(none.contains("--grafana") && none.contains("--prometheus"), "{none}");
        // Prometheus já gerado não impede o Grafana, e vice-versa.
        generate(dir.path(), PROMETHEUS).unwrap().apply(dir.path(), false).unwrap();
        generate(dir.path(), GRAFANA).unwrap().apply(dir.path(), false).unwrap();
        assert!(generate(dir.path(), GRAFANA).unwrap_err().to_string().contains("já existe"));
    }

    #[test]
    fn slo_plans_the_rules_and_the_prometheus_rule_from_config_slo_toml() {
        let dir = project("minha_loja");
        let missing = format!("{:#}", generate(dir.path(), SLO).unwrap_err());
        assert!(missing.contains("config/slo.toml não encontrado"), "{missing}");
        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/slo.toml"), "[[slo]]\nname = \"api\"\nobjective = 99.9\n").unwrap();
        let files = generate(dir.path(), SLO).unwrap().preview();
        let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, [slo::SLO_RULES, slo::SLO_PROMETHEUS_RULE, grafana::SLO_DASHBOARD]);
        let (rules, rule) = (&files[0].1, &files[1].1);
        assert!(rules.contains("  - name: minha-loja.slo.api\n"), "{rules}");
        assert!(rule.contains("metadata:\n  name: minha-loja-slo\n"), "{rule}");
        assert!(rule.contains("../prometheus/slo-rules.yml"), "{rule}");
        let body = rules.split_once("groups:\n").unwrap().1;
        let nested = rule.split_once("  groups:\n").unwrap().1;
        let unindented: String = nested.lines().map(|l| l.strip_prefix("  ").unwrap_or(l).to_owned() + "\n").collect();
        assert_eq!(unindented, body, "as duas cópias das regras são iguais");
        // O `PrometheusRule` das regras gerais continua com o nome do app.
        let general = generate(dir.path(), PROMETHEUS).unwrap().preview();
        assert!(general[2].1.contains("metadata:\n  name: minha-loja\n"));
        assert!(general[2].1.contains("../prometheus/rules.yml"));
    }

    fn kustomization_of(files: &[(String, String)]) -> &str {
        &files.iter().find(|(p, _)| p == grafana::KUSTOMIZATION).expect("kustomization.yaml").1
    }

    #[test]
    fn grafana_ships_each_dashboard_as_a_configmap_the_sidecar_loads() {
        let dir = project("minha_loja");
        let files = generate(dir.path(), GRAFANA).unwrap().preview();
        let k = kustomization_of(&files);
        assert!(
            k.contains("generatorOptions:\n  disableNameSuffixHash: true\n"),
            "nomes estáveis: o apply troca, não acumula"
        );
        assert!(k.contains("  labels:\n    grafana_dashboard: \"1\"\n"), "{k}");
        assert!(k.contains("  annotations:\n    grafana_folder: minha-loja\n"), "{k}");
        for stem in ["overview", "database", "jobs", "runtime"] {
            let entry = format!("  - name: minha-loja-dashboard-{stem}\n    files:\n      - dashboards/{stem}.json\n");
            assert!(k.contains(&entry), "{stem}: {k}");
            let json = format!("{}/{stem}.json", grafana::DASHBOARDS);
            assert!(files.iter().any(|(p, _)| *p == json), "o arquivo citado é gerado: {json}");
        }
        assert!(!k.contains("slo.json"), "sem --slo, sem o dashboard dos SLOs");
        assert!(k.lines().all(|l| !l.ends_with(' ') && !l.contains('\t')));
    }

    #[test]
    fn the_slo_dashboard_joins_the_configmaps_or_a_warning_says_how() {
        let dir = project("minha_loja");
        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/slo.toml"), "[[slo]]\nname = \"api\"\nobjective = 99.9\n").unwrap();
        let together = generate(dir.path(), Targets { prometheus: false, grafana: true, slo: true }).unwrap().preview();
        assert!(
            kustomization_of(&together)
                .contains("  - name: minha-loja-dashboard-slo\n    files:\n      - dashboards/slo.json\n")
        );

        // --grafana primeiro, --slo depois: a kustomization não é sobrescrita, e o aviso diz o que acrescentar.
        assert!(warnings(dir.path(), SLO).is_empty(), "sem kustomization, nada a avisar");
        generate(dir.path(), GRAFANA).unwrap().apply(dir.path(), false).unwrap();
        let warned = warnings(dir.path(), SLO);
        assert!(warned.len() == 1 && warned[0].contains("dashboards/slo.json"), "{warned:?}");
        generate(dir.path(), SLO).unwrap().apply(dir.path(), false).unwrap();
        assert!(warnings(dir.path(), GRAFANA).is_empty());

        // Com o slo.json já gerado, um --grafana novo o inclui.
        let later = project("minha_loja");
        std::fs::create_dir_all(later.path().join(grafana::DASHBOARDS)).unwrap();
        std::fs::write(later.path().join(grafana::SLO_DASHBOARD), "{}").unwrap();
        assert!(kustomization_of(&generate(later.path(), GRAFANA).unwrap().preview()).contains("dashboards/slo.json"));
    }
}
