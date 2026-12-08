//! `db query`: SQL somente leitura no banco de development/test, com limite de linhas e colunas
//! sensíveis mascaradas (ADR 0144). É o que a ferramenta MCP `db_query` chama.

use std::process::ExitCode;

use rors_core::admin::{DatabaseAdmin, QueryResult, QueryValue};

/// Linhas devolvidas quando `--limit` não é dado.
pub(crate) const DEFAULT_LIMIT: usize = 100;

/// Maior `--limit` aceito.
pub(crate) const MAX_LIMIT: usize = 1000;

/// O valor que substitui uma coluna sensível.
const FILTERED: &str = "[FILTERED]";

/// Pedaços de nome de coluna que indicam segredo ou dado pessoal: o valor nunca sai.
const SENSITIVE: &[&str] = &[
    "password",
    "passwd",
    "senha",
    "secret",
    "segredo",
    "token",
    "api_key",
    "apikey",
    "private_key",
    "credential",
    "salt",
    "digest",
    "otp",
    "email",
    "e_mail",
    "phone",
    "telefone",
    "celular",
    "cpf",
    "cnpj",
    "ssn",
    "card",
    "cartao",
    "iban",
    "birth",
    "nascimento",
    "address",
    "endereco",
];

/// Se a coluna `name` guarda segredo ou dado pessoal (comparação sem caixa, por pedaço do nome).
pub(crate) fn sensitive(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SENSITIVE.iter().any(|s| name.contains(s))
}

/// Troca os valores das colunas sensíveis por `[FILTERED]`; devolve os nomes mascarados.
pub(crate) fn mask(result: &mut QueryResult) -> Vec<String> {
    let hidden: Vec<usize> =
        (0..result.columns.len()).filter(|&i| result.columns.get(i).is_some_and(|c| sensitive(c))).collect();
    for row in &mut result.rows {
        for &i in &hidden {
            if let Some(cell) = row.get_mut(i).filter(|v| **v != QueryValue::Null) {
                *cell = QueryValue::Text(FILTERED.to_owned());
            }
        }
    }
    hidden.iter().filter_map(|&i| result.columns.get(i).cloned()).collect()
}

/// Executa `db query <sql> [--limit N] [--json]`.
pub(crate) async fn run(admin: &dyn DatabaseAdmin, env: &str, sql: &str, limit: Option<usize>, json: bool) -> ExitCode {
    if !matches!(env, "development" | "test") {
        eprintln!(
            "✗ [RORS-DB-038] `db query` só roda nos ambientes `development` e `test` (este é `{env}`); \
             para consultar outro banco, use `db console`, que fora deles abre só para leitura"
        );
        return ExitCode::FAILURE;
    }
    let limit = limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        eprintln!("✗ `--limit` vai de 1 a {MAX_LIMIT}");
        return ExitCode::from(2);
    }
    let mut result = match admin.query(sql.to_owned(), limit).await {
        Ok(result) => result,
        Err(e) => {
            eprintln!("✗ {e}");
            return ExitCode::FAILURE;
        }
    };
    let masked = mask(&mut result);
    if json {
        let report = serde_json::json!({
            "command": "query",
            "database": admin.describe(),
            "columns": result.columns,
            "rows": result.rows,
            "truncated": result.truncated,
            "masked": masked,
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
    } else {
        print!("{}", render(&result, &masked));
    }
    ExitCode::SUCCESS
}

/// Texto para o terminal: cabeçalho, uma linha por registro (colunas separadas por ` | `) e resumo.
fn render(result: &QueryResult, masked: &[String]) -> String {
    let mut out = String::new();
    if !result.columns.is_empty() {
        out.push_str(&result.columns.join(" | "));
        out.push('\n');
    }
    for row in &result.rows {
        let cells: Vec<String> = row.iter().map(cell).collect();
        out.push_str(&cells.join(" | "));
        out.push('\n');
    }
    let n = result.rows.len();
    out.push_str(&format!("({n} {})", if n == 1 { "linha" } else { "linhas" }));
    if result.truncated {
        out.push_str("; há mais linhas: aumente `--limit` ou restrinja a consulta");
    }
    if !masked.is_empty() {
        out.push_str(&format!("; mascaradas: {}", masked.join(", ")));
    }
    out.push('\n');
    out
}

fn cell(v: &QueryValue) -> String {
    match v {
        QueryValue::Null => "NULL".to_owned(),
        QueryValue::Bool(b) => b.to_string(),
        QueryValue::Int(n) => n.to_string(),
        QueryValue::Float(f) => f.to_string(),
        QueryValue::Text(s) => s.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_columns_are_detected_by_name() {
        for name in ["password_digest", "Email", "user_email", "reset_token", "cpf", "api_key", "telefone"] {
            assert!(sensitive(name), "{name}");
        }
        for name in ["id", "name", "price_cents", "created_at", "title"] {
            assert!(!sensitive(name), "{name}");
        }
    }

    #[test]
    fn mask_hides_sensitive_values_but_keeps_nulls() {
        let mut result = QueryResult::new(
            vec!["id".into(), "email".into()],
            vec![
                vec![QueryValue::Int(1), QueryValue::Text("ana@example.test".into())],
                vec![QueryValue::Int(2), QueryValue::Null],
            ],
            false,
        );
        assert_eq!(mask(&mut result), ["email"]);
        assert_eq!(result.rows[0][1], QueryValue::Text(FILTERED.into()));
        assert_eq!(result.rows[1][1], QueryValue::Null);
        assert_eq!(result.rows[0][0], QueryValue::Int(1));
    }

    #[test]
    fn render_shows_header_rows_and_summary() {
        let result = QueryResult::new(
            vec!["id".into(), "ok".into()],
            vec![vec![QueryValue::Int(1), QueryValue::Bool(true)]],
            true,
        );
        assert_eq!(
            render(&result, &["email".to_owned()]),
            "id | ok\n1 | true\n(1 linha); há mais linhas: aumente `--limit` ou restrinja a consulta; mascaradas: email\n"
        );
    }
}
