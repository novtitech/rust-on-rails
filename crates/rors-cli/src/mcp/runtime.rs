//! Ferramentas de runtime de desenvolvimento (docs/14 §14.5): `requests_recent` e
//! `n_plus_one_list` leem a API do painel (`<panel.path>/api/requests`, ADR 0035) do app que
//! roda em `rors server`, `logs_tail` lê `<panel.path>/api/logs` (ADR 0152) e `traces_search`
//! junta os dois pelo `request_id` (ADR 0153). Só em
//! `127.0.0.1`, na porta de `server.port`: nunca outro host.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::tools::ToolError;

/// Prazo para conectar ao servidor de desenvolvimento.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Prazo para ler a resposta.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Maior resposta lida.
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;
/// Mais requisições devolvidas.
pub(crate) const MAX_LIMIT: u64 = 100;

/// Porta e caminho do painel, da configuração efetiva do projeto.
fn panel(root: &Path) -> Result<(u16, String), ToolError> {
    let config = rors_core::config::ConfigLoader::new(root)
        .load()
        .map_err(|e| ToolError::args(format!("configuração inválida: {e}")))?;
    let fw = config.framework();
    if !fw.panel.enabled {
        return Err(ToolError::args("o painel está desligado (`panel.enabled = false`); ligue-o em desenvolvimento"));
    }
    let path = fw.panel.path.trim_end_matches('/').to_owned();
    let safe = path.starts_with('/')
        && path.len() <= 100
        && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'));
    if !safe {
        return Err(ToolError::args(format!("`panel.path = \"{path}\"` inválido para a consulta")));
    }
    if fw.server.port == 0 {
        return Err(ToolError::args(
            "`server.port = 0` (porta aleatória): defina a porta do servidor de desenvolvimento",
        ));
    }
    Ok((fw.server.port, path))
}

/// `GET <caminho>` em `127.0.0.1:<porta>`, exigindo `200`.
fn get_json(port: u16, path: &str) -> Result<Value, ToolError> {
    match fetch(port, path)? {
        (200, body) => body.ok_or_else(|| ToolError::args(format!("{path} não devolveu JSON"))),
        (status, _) => Err(ToolError::args(format!(
            "{path} respondeu {status}: o painel só existe em desenvolvimento (`panel.enabled`) e no caminho `panel.path`"
        ))),
    }
}

/// `GET <caminho>` em `127.0.0.1:<porta>` por HTTP/1.0 (sem `chunked`), com prazos e limite:
/// o status e o corpo em JSON, se for JSON.
fn fetch(port: u16, path: &str) -> Result<(u16, Option<Value>), ToolError> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|_| {
        ToolError::args(format!("nenhum servidor em 127.0.0.1:{port}; rode `rors server` e tente de novo"))
    })?;
    let io = |e: std::io::Error| ToolError::args(format!("lendo 127.0.0.1:{port}{path}: {e}"));
    stream.set_read_timeout(Some(READ_TIMEOUT)).map_err(io)?;
    stream.set_write_timeout(Some(READ_TIMEOUT)).map_err(io)?;
    // Uma escrita só: a requisição chega inteira.
    let request = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n\r\n");
    stream.write_all(request.as_bytes()).map_err(io)?;
    let mut raw = Vec::new();
    stream.take(MAX_RESPONSE + 1).read_to_end(&mut raw).map_err(io)?;
    if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_RESPONSE {
        return Err(ToolError::args(format!("a resposta de {path} passa de {} MiB", MAX_RESPONSE / 1024 / 1024)));
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").ok_or_else(|| ToolError::args("resposta HTTP sem corpo"))?;
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ToolError::args(format!("{path}: resposta HTTP sem status")))?;
    Ok((status, serde_json::from_str(body).ok()))
}

/// As requisições recentes do painel, das mais novas às mais antigas.
fn requests(root: &Path) -> Result<Vec<Value>, ToolError> {
    let (port, base) = panel(root)?;
    let body = get_json(port, &format!("{base}/api/requests"))?;
    // Outro programa pode ocupar a porta: sem o formato do painel, não é o app do projeto.
    body.get("requests").and_then(Value::as_array).cloned().ok_or_else(|| {
        ToolError::args(format!("127.0.0.1:{port} respondeu, mas não com o painel do RoRs; confira `server.port`"))
    })
}

/// `requests_recent`: até `limit` requisições; com `n_plus_one_only`, só as que têm N+1.
pub(crate) fn requests_recent(root: &Path, limit: u64, n_plus_one_only: bool) -> Result<Value, ToolError> {
    let limit = usize::try_from(limit.clamp(1, MAX_LIMIT)).unwrap_or(20);
    let list: Vec<Value> =
        requests(root)?.into_iter().filter(|r| !n_plus_one_only || !n_plus_one(r).is_empty()).take(limit).collect();
    Ok(json!({ "status": "ok", "requests": list, "untrusted_data": true }))
}

/// `query_plan`: o plano da consulta `query` (posição na lista da requisição, a partir de 0) da
/// requisição `request` (o `id` de `requests_recent`), sem os valores e sem executar (ADR 0172).
pub(crate) fn query_plan(root: &Path, request: u64, query: u64) -> Result<Value, ToolError> {
    let (port, base) = panel(root)?;
    let path = format!("{base}/api/plan?request={request}&query={query}");
    match fetch(port, &path)? {
        (200, Some(body)) if body.get("sql").is_some() => Ok(json!({
            "status": "ok",
            "sql": body.get("sql"),
            "plan": body.get("plan"),
            "error": body.get("error"),
            "untrusted_data": true,
        })),
        (404, _) => Err(ToolError::args(format!(
            "a requisição {request} não tem a consulta {query}, ou já saiu do painel (`panel.max_requests`); veja os ids em `requests_recent`"
        ))),
        (status, _) => Err(ToolError::args(format!(
            "{path} respondeu {status}: o app é de uma versão do RoRs sem `/api/plan`, ou o painel está desligado; confira `panel.enabled` e `server.port`"
        ))),
    }
}

/// Mais linhas de log devolvidas.
pub(crate) const MAX_LOG_LINES: u64 = 200;
/// Maior texto de `contains`.
const MAX_CONTAINS: usize = 200;
/// Níveis, do mais grave ao menos grave.
const LEVELS: [&str; 5] = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"];

/// `logs_tail`: as últimas `limit` linhas de log do app, da mais nova à mais antiga, do nível
/// `level` para cima e, com `contains`, só as que trazem o texto na mensagem (sem diferenciar
/// maiúsculas) e, com `tenant`, só as emitidas no escopo dele (ADR 0423).
pub(crate) fn logs_tail(
    root: &Path,
    limit: u64,
    level: Option<&str>,
    contains: Option<&str>,
    tenant: Option<u64>,
) -> Result<Value, ToolError> {
    let limit = usize::try_from(limit.clamp(1, MAX_LOG_LINES)).unwrap_or(50);
    let max_rank = match level {
        None => LEVELS.len(),
        Some(level) => {
            let upper = level.trim().to_ascii_uppercase();
            LEVELS.iter().position(|l| *l == upper).map(|i| i + 1).ok_or_else(|| {
                ToolError::args(format!("`level = \"{level}\"` inválido; use error, warn, info, debug ou trace"))
            })?
        }
    };
    let allowed = LEVELS.get(..max_rank).unwrap_or(&LEVELS);
    let needle = match contains.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) if c.chars().count() > MAX_CONTAINS => {
            return Err(ToolError::args(format!("`contains` aceita até {MAX_CONTAINS} caracteres")));
        }
        other => other.map(str::to_lowercase),
    };
    let (port, base) = panel(root)?;
    let body = get_json(port, &format!("{base}/api/logs"))?;
    let lines = body.get("logs").and_then(Value::as_array).ok_or_else(|| {
        ToolError::args(format!(
            "127.0.0.1:{port} respondeu sem `logs`: o app é de uma versão do RoRs sem `/api/logs`, ou não é o painel do RoRs; confira `server.port`"
        ))
    })?;
    let logs: Vec<&Value> = lines
        .iter()
        .filter(|l| l.get("level").and_then(Value::as_str).is_some_and(|lv| allowed.contains(&lv)))
        .filter(|l| {
            needle
                .as_deref()
                .is_none_or(|n| l.get("message").and_then(Value::as_str).is_some_and(|m| m.to_lowercase().contains(n)))
        })
        // O filtro fica deste lado: um app de antes do campo `tenant` dá a lista vazia, não a de todos.
        .filter(|l| tenant.is_none_or(|t| l.get("tenant").and_then(Value::as_u64) == Some(t)))
        .take(limit)
        .collect();
    Ok(json!({ "status": "ok", "logs": logs, "untrusted_data": true }))
}

/// Filtros do `traces_search` (todos opcionais, combinados com E).
#[derive(Debug, Default)]
pub(crate) struct TraceFilter<'a> {
    pub(crate) request_id: Option<&'a str>,
    /// Trecho do caminho (sem diferenciar maiúsculas).
    pub(crate) path: Option<&'a str>,
    /// Status mínimo (ex.: 500 para só os erros do servidor).
    pub(crate) status_min: Option<u64>,
    /// Duração mínima, em milissegundos.
    pub(crate) min_duration_ms: Option<u64>,
    pub(crate) limit: u64,
}

/// `traces_search`: as requisições recentes que passam nos filtros, cada uma com as consultas
/// ao banco e as linhas de log emitidas durante ela (pelo `request_id`), da mais nova à mais
/// antiga.
pub(crate) fn traces_search(root: &Path, filter: &TraceFilter<'_>) -> Result<Value, ToolError> {
    let limit = usize::try_from(filter.limit.clamp(1, MAX_LIMIT)).unwrap_or(10);
    for (name, value) in [("request_id", filter.request_id), ("path", filter.path)] {
        if value.is_some_and(|v| v.chars().count() > MAX_CONTAINS) {
            return Err(ToolError::args(format!("`{name}` aceita até {MAX_CONTAINS} caracteres")));
        }
    }
    let path = filter.path.map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty());
    let (port, base) = panel(root)?;
    let requests = requests(root)?;
    let body = get_json(port, &format!("{base}/api/logs"))?;
    let logs = body.get("logs").and_then(Value::as_array).cloned().unwrap_or_default();
    let traces: Vec<Value> = requests
        .into_iter()
        .filter(|r| {
            let id = r.get("request_id").and_then(Value::as_str);
            let text = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_lowercase();
            filter.request_id.is_none_or(|want| id == Some(want.trim()))
                && path.as_deref().is_none_or(|p| text("path").contains(p))
                && filter.status_min.is_none_or(|min| r.get("status").and_then(Value::as_u64).is_some_and(|s| s >= min))
                && filter
                    .min_duration_ms
                    .is_none_or(|min| r.get("duration_ms").and_then(Value::as_f64).is_some_and(|d| d >= min as f64))
        })
        .take(limit)
        .map(|mut r| {
            let id = r.get("request_id").and_then(Value::as_str).map(str::to_owned);
            // As linhas vêm da mais nova à mais antiga; o trace lê na ordem em que aconteceram.
            let mut lines: Vec<Value> = logs
                .iter()
                .filter(|l| id.is_some() && l.get("request_id").and_then(Value::as_str) == id.as_deref())
                .cloned()
                .collect();
            lines.reverse();
            if let Some(fields) = r.as_object_mut() {
                fields.insert("logs".to_owned(), Value::Array(lines));
            }
            r
        })
        .collect();
    Ok(json!({ "status": "ok", "traces": traces, "untrusted_data": true }))
}

/// Os modelos de SQL marcados como N+1 numa requisição.
fn n_plus_one(request: &Value) -> Vec<&Value> {
    request
        .pointer("/queries/templates")
        .and_then(Value::as_array)
        .map(|t| t.iter().filter(|q| q.get("n_plus_one").and_then(Value::as_bool) == Some(true)).collect())
        .unwrap_or_default()
}

/// `n_plus_one_list`: as consultas N+1 das requisições recentes, agrupadas por rota e SQL.
pub(crate) fn n_plus_one_list(root: &Path) -> Result<Value, ToolError> {
    let mut found: Vec<Value> = Vec::new();
    for request in requests(root)? {
        let route = request.get("route").cloned().unwrap_or(Value::Null);
        let method = request.get("method").cloned().unwrap_or(Value::Null);
        for q in n_plus_one(&request) {
            let sql = q.get("sql").cloned().unwrap_or(Value::Null);
            let count = q.get("count").and_then(Value::as_u64).unwrap_or(0);
            match found.iter_mut().find(|f| f["route"] == route && f["method"] == method && f["sql"] == sql) {
                Some(f) => {
                    f["requests"] = json!(f["requests"].as_u64().unwrap_or(0) + 1);
                    f["max_count"] = json!(f["max_count"].as_u64().unwrap_or(0).max(count));
                }
                None => found
                    .push(json!({ "method": method, "route": route, "sql": sql, "requests": 1, "max_count": count })),
            }
        }
    }
    Ok(json!({
        "status": "ok",
        "n_plus_one": found,
        "hint": "carregue a associação de uma vez (`includes`/`preload`, docs/05) em vez de consultar dentro do laço",
        "untrusted_data": true
    }))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    /// Um servidor de uma resposta só, para o teste.
    fn serve_once(response: String) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                // Lê a requisição até o fim dos cabeçalhos antes de responder: fechar com dados
                // não lidos faria o sistema mandar um reset no lugar da resposta.
                let mut got = Vec::new();
                let mut buf = [0u8; 256];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = stream.write_all(response.as_bytes());
            }
        });
        port
    }

    fn project(port: u16) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/default.toml"), format!("[server]\nport = {port}\n")).unwrap();
        dir
    }

    fn requests_body() -> String {
        let n1 = json!({ "sql": "SELECT * FROM items WHERE order_id = ?", "count": 12, "total_ms": 3.0, "errors": 0, "n_plus_one": true });
        let ok =
            json!({ "sql": "SELECT * FROM orders", "count": 1, "total_ms": 1.0, "errors": 0, "n_plus_one": false });
        let req = |id: u64, templates: Value| json!({ "id": id, "method": "GET", "path": "/orders", "route": "/orders", "status": 200, "queries": { "count": 13, "templates": templates } });
        json!({ "max": 50, "requests": [req(2, json!([ok, n1])), req(1, json!([n1])), req(0, json!([ok]))] })
            .to_string()
    }

    /// Um servidor que responde `requests` e depois `logs`, uma conexão para cada.
    fn serve_panel(requests: String, logs: String) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut got = Vec::new();
                let mut buf = [0u8; 256];
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                    }
                }
                let body = if String::from_utf8_lossy(&got).contains("/api/logs") { &logs } else { &requests };
                let _ = stream.write_all(format!("HTTP/1.0 200 OK\r\n\r\n{body}").as_bytes());
            }
        });
        port
    }

    #[test]
    fn query_plan_reads_the_panel_api_and_explains_a_missing_query() {
        let body = json!({ "request": 7, "query": 1, "sql": "SELECT * FROM orders WHERE id = ?", "plan": "SEARCH orders USING INTEGER PRIMARY KEY (rowid=?)", "error": null });
        let dir = project(serve_once(format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")));
        let out = query_plan(dir.path(), 7, 1).unwrap();
        assert_eq!(out["status"], "ok");
        assert_eq!(out["plan"], "SEARCH orders USING INTEGER PRIMARY KEY (rowid=?)");
        assert_eq!(out["untrusted_data"], true);

        let gone = project(serve_once("HTTP/1.0 404 Not Found\r\n\r\n{}".to_owned()));
        let err = query_plan(gone.path(), 7, 9).unwrap_err().message;
        assert!(err.contains("requests_recent") && err.contains("consulta 9"), "{err}");
        // Outro programa na porta, sem o formato do painel.
        let other = project(serve_once("HTTP/1.0 200 OK\r\n\r\n{\"ok\":true}".to_owned()));
        assert!(query_plan(other.path(), 7, 0).unwrap_err().message.contains("/api/plan"));
    }

    #[test]
    fn traces_join_requests_and_their_log_lines_by_request_id() {
        let req = |id: &str, path: &str, status: u64, ms: f64| json!({ "request_id": id, "method": "GET", "path": path, "route": path, "status": status, "duration_ms": ms, "queries": { "count": 0, "templates": [] } });
        let requests =
            json!({ "max": 200, "requests": [req("c", "/Orders/9", 500, 120.0), req("b", "/health", 200, 1.0), req("a", "/orders/1", 200, 40.0)] })
                .to_string();
        let line = |rid: Option<&str>, message: &str| match rid {
            Some(rid) => {
                json!({ "at_ms": 1, "level": "WARN", "target": "app", "message": message, "fields": {}, "request_id": rid })
            }
            None => json!({ "at_ms": 1, "level": "INFO", "target": "app", "message": message, "fields": {} }),
        };
        let logs = json!({ "max": 500, "logs": [line(Some("c"), "segunda"), line(None, "solta"), line(Some("c"), "primeira"), line(Some("a"), "da a")] })
            .to_string();
        let run = |filter: &TraceFilter<'_>| {
            let dir = project(serve_panel(requests.clone(), logs.clone()));
            traces_search(dir.path(), filter).unwrap()
        };

        let errors = run(&TraceFilter { status_min: Some(500), limit: 10, ..TraceFilter::default() });
        let traces = errors["traces"].as_array().unwrap();
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0]["request_id"], "c");
        let messages: Vec<&str> =
            traces[0]["logs"].as_array().unwrap().iter().map(|l| l["message"].as_str().unwrap()).collect();
        assert_eq!(messages, ["primeira", "segunda"], "na ordem em que aconteceram");
        assert_eq!(errors["untrusted_data"], true);

        let orders = run(&TraceFilter { path: Some("orders"), limit: 10, ..TraceFilter::default() });
        let ids: Vec<&str> =
            orders["traces"].as_array().unwrap().iter().map(|t| t["request_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["c", "a"], "o trecho do caminho sem diferenciar maiúsculas");
        let slow = run(&TraceFilter { min_duration_ms: Some(30), limit: 1, ..TraceFilter::default() });
        assert_eq!(slow["traces"].as_array().unwrap().len(), 1, "até `limit`");
        let one = run(&TraceFilter { request_id: Some("a"), limit: 10, ..TraceFilter::default() });
        assert_eq!(one["traces"][0]["logs"][0]["message"], "da a");

        let long = "x".repeat(MAX_CONTAINS + 1);
        let err =
            traces_search(project(1).path(), &TraceFilter { path: Some(&long), limit: 5, ..TraceFilter::default() });
        assert!(err.unwrap_err().message.contains("`path` aceita até"));
    }

    #[test]
    fn logs_tail_filters_by_the_tenant_the_line_was_emitted_in() {
        let line = |message: &str, tenant: Option<u64>| {
            let mut l = json!({ "at_ms": 1, "level": "INFO", "target": "app", "message": message, "fields": {} });
            if let Some(t) = tenant {
                l["tenant"] = json!(t);
            }
            l
        };
        let body =
            json!({ "max": 500, "logs": [line("do 4", Some(4)), line("sem tenant", None), line("do 5", Some(5))] })
                .to_string();
        let serve = || project(serve_once(format!("HTTP/1.0 200 OK\r\n\r\n{body}")));
        let four = logs_tail(serve().path(), 50, None, None, Some(4)).unwrap();
        let messages: Vec<&str> =
            four["logs"].as_array().unwrap().iter().map(|l| l["message"].as_str().unwrap()).collect();
        assert_eq!(messages, ["do 4"]);
        let none = logs_tail(serve().path(), 50, None, None, Some(9)).unwrap();
        assert_eq!(none["logs"], json!([]), "um tenant sem linhas não mostra as de todos");
        assert_eq!(logs_tail(serve().path(), 50, None, None, None).unwrap()["logs"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn logs_tail_filters_by_level_and_text_and_marks_untrusted_data() {
        let line = |level: &str, message: &str| json!({ "at_ms": 1, "level": level, "target": "app", "message": message, "fields": {} });
        let body = json!({ "max": 500, "logs": [
            line("INFO", "Pedido criado"), line("ERROR", "falha no PEDIDO 7"), line("DEBUG", "pedido em cache"), line("WARN", "lento")
        ] })
        .to_string();
        let serve = || project(serve_once(format!("HTTP/1.0 200 OK\r\n\r\n{body}")));

        let all = logs_tail(serve().path(), 50, None, None, None).unwrap();
        assert_eq!(all["logs"].as_array().unwrap().len(), 4);
        assert_eq!(all["untrusted_data"], true);
        let warn = logs_tail(serve().path(), 50, Some("warn"), None, None).unwrap();
        let levels: Vec<&str> = warn["logs"].as_array().unwrap().iter().map(|l| l["level"].as_str().unwrap()).collect();
        assert_eq!(levels, ["ERROR", "WARN"]);
        let pedido = logs_tail(serve().path(), 2, None, Some("pedido"), None).unwrap();
        let messages: Vec<&str> =
            pedido["logs"].as_array().unwrap().iter().map(|l| l["message"].as_str().unwrap()).collect();
        assert_eq!(messages, ["Pedido criado", "falha no PEDIDO 7"], "sem diferenciar maiúsculas, até `limit`");

        let dir = project(1);
        assert!(
            logs_tail(dir.path(), 5, Some("verbose"), None, None)
                .unwrap_err()
                .message
                .contains("`level = \"verbose\"`")
        );
        let long = "x".repeat(MAX_CONTAINS + 1);
        assert!(logs_tail(dir.path(), 5, None, Some(&long), None).unwrap_err().message.contains("até 200"));
        let other = project(serve_once("HTTP/1.0 200 OK\r\n\r\n{\"requests\": []}".to_owned()));
        assert!(logs_tail(other.path(), 5, None, None, None).unwrap_err().message.contains("sem `logs`"));
    }

    #[test]
    fn recent_requests_and_n_plus_one_come_from_the_panel_api() {
        let body = requests_body();
        let response = format!("HTTP/1.0 200 OK\r\ncontent-type: application/json\r\n\r\n{body}");
        let port = serve_once(response.clone());
        let dir = project(port);
        let recent = requests_recent(dir.path(), 2, false).unwrap();
        assert_eq!(recent["requests"].as_array().unwrap().len(), 2);
        assert_eq!(recent["untrusted_data"], true);

        let port = serve_once(response);
        let dir = project(port);
        let n1 = n_plus_one_list(dir.path()).unwrap();
        let list = n1["n_plus_one"].as_array().unwrap();
        assert_eq!(list.len(), 1, "{n1}");
        assert_eq!((list[0]["requests"].as_u64(), list[0]["max_count"].as_u64()), (Some(2), Some(12)));
    }

    #[test]
    fn missing_server_or_panel_gives_a_clear_message() {
        let unused = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let dir = project(unused);
        assert!(requests_recent(dir.path(), 5, false).unwrap_err().message.contains("rode `rors server`"));

        let port = serve_once("HTTP/1.0 200 OK\r\n\r\n{\"outro\": true}".to_owned());
        let dir = project(port);
        assert!(requests_recent(dir.path(), 5, false).unwrap_err().message.contains("não com o painel do RoRs"));

        let port = serve_once("HTTP/1.0 404 Not Found\r\n\r\n".to_owned());
        let dir = project(port);
        assert!(n_plus_one_list(dir.path()).unwrap_err().message.contains("respondeu 404"));

        let off = project(unused);
        std::fs::write(off.path().join("config/default.toml"), "[panel]\nenabled = false\n").unwrap();
        assert!(requests_recent(off.path(), 5, false).unwrap_err().message.contains("painel está desligado"));
    }
}
