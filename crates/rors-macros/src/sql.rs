//! `sql!("…")`: SQL livre validado contra `db/schema.rs` na compilação (ADR 0008).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use sqlparser::ast::{
    AssignmentTarget, BinaryOperator, Expr, FromTable, Ident as SqlIdent, InTarget, ObjectName, Query, SelectItem,
    SetExpr, Statement, TableFactor, TableObject, Value, Visit, Visitor,
};
use sqlparser::dialect::GenericDialect;
use sqlparser::parser::Parser;
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitStr, Token};

use crate::schema::{SchemaDef, Table};

/// Entrada da macro: `"…"` ou `unchecked: "…"`.
struct SqlInput {
    unchecked: bool,
    sql: LitStr,
}

impl Parse for SqlInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let mut unchecked = false;
        if input.peek(Ident) {
            let key: Ident = input.parse()?;
            if key != "unchecked" {
                return Err(syn::Error::new(key.span(), "uso: sql!(\"SELECT …\") ou sql!(unchecked: \"SELECT …\")"));
            }
            input.parse::<Token![:]>()?;
            unchecked = true;
        }
        let sql: LitStr = input
            .parse()
            .map_err(|e| syn::Error::new(e.span(), "esperado o SQL como string literal: sql!(\"SELECT …\")"))?;
        if !input.is_empty() {
            return Err(input.error("depois do SQL não há argumentos: os valores entram como `{expressão}` no texto"));
        }
        Ok(Self { unchecked, sql })
    }
}

/// SQL com os `{…}` trocados por marcadores, nos dois dialetos, e as expressões na ordem.
#[derive(Debug, PartialEq)]
pub(crate) struct Template {
    pub(crate) postgres: String,
    pub(crate) sqlite: String,
    pub(crate) exprs: Vec<String>,
}

fn param_error(msg: &str) -> String {
    format!("[RORS-SQL-006] {msg}")
}

/// Troca `{expr}` por `$n`/`?`. Chaves dentro de strings (`'…'`, `E'…\'…'`, `$$…$$`),
/// identificadores entre aspas e comentários SQL ficam como estão; `{{` e `}}` viram chaves
/// literais fora deles.
pub(crate) fn template(sql: &str) -> Result<Template, String> {
    #[derive(Clone, PartialEq)]
    enum State {
        Code,
        /// String simples; `true` se aceita `\'` (`E'…'` do PostgreSQL).
        Single(bool),
        Double,
        Line,
        Block,
        /// `$tag$ … $tag$` do PostgreSQL, com a tag completa.
        Dollar(String),
    }
    let mut out = Template { postgres: String::new(), sqlite: String::new(), exprs: Vec::new() };
    let push = |out: &mut Template, c: char| {
        out.postgres.push(c);
        out.sqlite.push(c);
    };
    let mut state = State::Code;
    let mut prev: Option<char> = None;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match state.clone() {
            State::Code => match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    push(&mut out, '{');
                }
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    push(&mut out, '}');
                }
                '}' => return Err(param_error("`}` sem `{`; para uma chave literal no SQL, use `}}`")),
                '{' => {
                    let expr = rust_expr(&mut chars)?;
                    out.exprs.push(expr);
                    out.postgres.push_str(&format!("${}", out.exprs.len()));
                    out.sqlite.push('?');
                }
                '?' => {
                    return Err(param_error(
                        "marcadores `?` e `$n` não são aceitos: escreva o valor entre chaves, ex.: `{id}`",
                    ));
                }
                '$' if chars.peek().is_some_and(char::is_ascii_digit) => {
                    return Err(param_error(
                        "marcadores `?` e `$n` não são aceitos: escreva o valor entre chaves, ex.: `{id}`",
                    ));
                }
                '$' if !prev.is_some_and(|p| p.is_alphanumeric() || p == '_') => {
                    // `$$` ou `$tag$`: abre uma string do PostgreSQL até a mesma tag.
                    let mut tag = String::from("$");
                    let mut lookahead = chars.clone();
                    while let Some(&n) = lookahead.peek() {
                        if n == '$' {
                            tag.push('$');
                            break;
                        }
                        if !(n.is_alphanumeric() || n == '_') {
                            break;
                        }
                        tag.push(n);
                        lookahead.next();
                    }
                    if tag.len() >= 2 && tag.ends_with('$') {
                        for t in tag.chars() {
                            push(&mut out, t);
                        }
                        for _ in 1..tag.chars().count() {
                            chars.next();
                        }
                        state = State::Dollar(tag);
                    } else {
                        push(&mut out, c);
                    }
                }
                '\'' => {
                    let escaped = prev.is_some_and(|p| p == 'E' || p == 'e');
                    state = State::Single(escaped);
                    push(&mut out, c);
                }
                '"' => {
                    state = State::Double;
                    push(&mut out, c);
                }
                '-' if chars.peek() == Some(&'-') => {
                    chars.next();
                    push(&mut out, '-');
                    push(&mut out, '-');
                    state = State::Line;
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    push(&mut out, '/');
                    push(&mut out, '*');
                    state = State::Block;
                }
                _ => push(&mut out, c),
            },
            State::Single(_) | State::Double if c == '{' || c == '}' => {
                quoted_brace(c, &mut chars)?;
                push(&mut out, c);
            }
            State::Single(escaped) => {
                push(&mut out, c);
                if escaped && c == '\\' {
                    if let Some(n) = chars.next() {
                        push(&mut out, n);
                    }
                } else if c == '\'' {
                    state = State::Code; // `''` reabre no próximo caractere
                }
            }
            State::Double => {
                push(&mut out, c);
                if c == '"' {
                    state = State::Code;
                }
            }
            State::Line => {
                push(&mut out, c);
                if c == '\n' {
                    state = State::Code;
                }
            }
            State::Block => {
                push(&mut out, c);
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    push(&mut out, '/');
                    state = State::Code;
                }
            }
            State::Dollar(tag) => {
                push(&mut out, c);
                if c == '$' && out.postgres.ends_with(&tag) {
                    state = State::Code;
                }
            }
        }
        prev = Some(c);
    }
    Ok(out)
}

/// Chave dentro de uma string ou identificador SQL: `{{`/`}}` viram uma chave literal, e
/// `{nome}` é erro, porque ali não seria parâmetro (`LIKE '%{q}%'` buscaria o texto `{q}`).
fn quoted_brace(c: char, chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<(), String> {
    if chars.peek() == Some(&c) {
        chars.next();
        return Ok(());
    }
    if c == '{' {
        let inner: String = chars.clone().take_while(|&n| n != '}').collect();
        let looks_like_param = !inner.is_empty()
            && chars.clone().nth(inner.chars().count()) == Some('}')
            && inner.chars().all(|n| n.is_alphanumeric() || "_.:&()".contains(n));
        if looks_like_param {
            return Err(param_error(&format!(
                "`{{{inner}}}` está dentro de uma string SQL, onde não vira parâmetro; passe o valor inteiro \
                 (ex.: `LIKE {{padrao}}` com `padrao = format!(\"%{{q}}%\")`), ou escreva `{{{{{inner}}}}}` para o texto literal"
            )));
        }
    }
    Ok(())
}

/// Lê a expressão Rust de `{…}` até a chave que fecha, ignorando chaves dentro de strings e
/// caracteres Rust (`{format!("}")}`, `{'}'}`).
fn rust_expr(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, String> {
    let mut depth = 1_u32;
    let mut expr = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                expr.push(c);
                while let Some(n) = chars.next() {
                    expr.push(n);
                    if n == '\\' {
                        if let Some(e) = chars.next() {
                            expr.push(e);
                        }
                    } else if n == '"' {
                        break;
                    }
                }
                continue;
            }
            // caractere Rust (`'}'`, `'\''`); um tempo de vida (`'a`) não fecha com `'`
            '\'' => {
                expr.push(c);
                let mut look = chars.clone();
                let first = look.next();
                let closes = match first {
                    Some('\\') => true,
                    Some(_) => look.next() == Some('\''),
                    None => false,
                };
                if closes {
                    while let Some(n) = chars.next() {
                        expr.push(n);
                        if n == '\\' {
                            if let Some(e) = chars.next() {
                                expr.push(e);
                            }
                        } else if n == '\'' {
                            break;
                        }
                    }
                }
                continue;
            }
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            if expr.trim().is_empty() {
                return Err(param_error("parâmetro vazio `{}`: escreva o valor, ex.: `{limit}`"));
            }
            return Ok(expr.trim().to_owned());
        }
        expr.push(c);
    }
    Err(param_error("`{` sem `}`; para uma chave literal no SQL, use `{{`"))
}

/// Nome de identificador SQL como o banco o vê: sem aspas, em minúsculas.
fn norm(ident: &SqlIdent) -> String {
    if ident.quote_style.is_some() { ident.value.clone() } else { ident.value.to_lowercase() }
}

fn last_name(name: &ObjectName) -> Option<String> {
    name.0.last().and_then(|p| p.as_ident()).map(norm)
}

/// Referência a coluna: `(qualificador, coluna)`.
type ColRef = (Option<String>, String);

#[derive(Default)]
struct Collector {
    relations: Vec<String>,
    /// Nomes de funções de tabela (`generate_series(..)`), que não são tabelas do schema.
    functions: BTreeSet<String>,
    /// Tabelas do schema usadas na instrução (para as colunas sem qualificador).
    tables: BTreeSet<String>,
    /// apelido (ou nome) → tabela; `None` para subconsulta derivada, função, CTE ou apelido
    /// reaproveitado para tabelas diferentes em escopos diferentes.
    aliases: BTreeMap<String, Option<String>>,
    ctes: BTreeSet<String>,
    output_aliases: BTreeSet<String>,
    lenient: bool,
    columns: Vec<ColRef>,
    /// parâmetro (`$n`) → coluna com a qual é comparado ou na qual é gravado.
    binds: BTreeMap<usize, ColRef>,
}

fn placeholder(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Value(v) => match &v.value {
            Value::Placeholder(p) => p.strip_prefix('$').and_then(|n| n.parse().ok()),
            _ => None,
        },
        Expr::Nested(inner) => placeholder(inner),
        _ => None,
    }
}

fn column_ref(expr: &Expr) -> Option<ColRef> {
    match expr {
        Expr::Identifier(id) => Some((None, norm(id))),
        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
            [q, c] => Some((Some(norm(q)), norm(c))),
            _ => None,
        },
        Expr::Nested(inner) => column_ref(inner),
        _ => None,
    }
}

/// Apelidos das projeções de um `SELECT`, `UNION` ou consulta entre parênteses.
fn projection_aliases(body: &SetExpr, out: &mut BTreeSet<String>) {
    match body {
        SetExpr::Select(select) => {
            for item in &select.projection {
                if let SelectItem::ExprWithAlias { alias, .. } = item {
                    out.insert(norm(alias));
                }
            }
        }
        SetExpr::SetOperation { left, right, .. } => {
            projection_aliases(left, out);
            projection_aliases(right, out);
        }
        SetExpr::Query(query) => projection_aliases(&query.body, out),
        _ => {}
    }
}

impl Collector {
    /// Registra `apelido → tabela`. Os apelidos não têm escopo aqui: o mesmo apelido para
    /// tabelas diferentes (em CTEs ou subconsultas) deixa de ser conferido, em vez de ser
    /// conferido contra a tabela errada.
    fn alias(&mut self, key: String, table: Option<String>) {
        let table = table.filter(|t| !self.ctes.contains(t));
        if let Some(t) = &table {
            self.tables.insert(t.clone());
        }
        match self.aliases.get(&key) {
            Some(existing) if *existing != table => {
                self.aliases.insert(key, None);
            }
            _ => {
                self.aliases.insert(key, table);
            }
        }
    }

    fn bind(&mut self, column: &Expr, value: &Expr) {
        if let (Some(col), Some(n)) = (column_ref(column), placeholder(value)) {
            self.binds.insert(n, col);
        }
    }

    fn bind_to(&mut self, table: &str, column: &str, value: &Expr) {
        if let Some(n) = placeholder(value) {
            self.binds.insert(n, (Some(table.to_owned()), column.to_owned()));
        }
    }
}

impl Visitor for Collector {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.ctes.insert(norm(&cte.alias.name));
                self.output_aliases.extend(cte.alias.columns.iter().map(|c| norm(&c.name)));
            }
        }
        projection_aliases(&query.body, &mut self.output_aliases);
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<()> {
        if let Some(name) = last_name(relation) {
            self.relations.push(name);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        match factor {
            TableFactor::Table { name, alias, args: None, .. } => {
                if let Some(table) = last_name(name) {
                    let key = alias.as_ref().map_or_else(|| table.clone(), |a| norm(&a.name));
                    self.alias(key, Some(table));
                }
            }
            other => {
                self.lenient = true;
                if let TableFactor::Table { name, args: Some(_), .. } = other
                    && let Some(function) = last_name(name)
                {
                    self.functions.insert(function);
                }
                if let TableFactor::Derived { alias: Some(alias), .. } | TableFactor::Table { alias: Some(alias), .. } =
                    other
                {
                    self.alias(norm(&alias.name), None);
                    self.output_aliases.extend(alias.columns.iter().map(|c| norm(&c.name)));
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            // `DEFAULT` em `VALUES (…, DEFAULT)` chega como identificador.
            Expr::Identifier(id) if id.quote_style.is_none() && id.value.eq_ignore_ascii_case("default") => {}
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
                if let Some(col) = column_ref(expr) {
                    self.columns.push(col);
                }
            }
            Expr::BinaryOp { left, op, right } => {
                use BinaryOperator as Op;
                if matches!(op, Op::Eq | Op::NotEq | Op::Lt | Op::LtEq | Op::Gt | Op::GtEq) {
                    self.bind(left, right);
                    self.bind(right, left);
                }
            }
            Expr::IsDistinctFrom(a, b) | Expr::IsNotDistinctFrom(a, b) => {
                self.bind(a, b);
                self.bind(b, a);
            }
            Expr::In { expr, target: InTarget::List(list), .. } => {
                for item in list {
                    self.bind(expr, item);
                }
            }
            Expr::Between { expr, low, high, .. } => {
                self.bind(expr, low);
                self.bind(expr, high);
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        match statement {
            Statement::Insert(insert) => {
                let TableObject::TableName(name) = &insert.table else {
                    self.lenient = true;
                    return ControlFlow::Continue(());
                };
                let Some(table) = last_name(name) else { return ControlFlow::Continue(()) };
                self.alias(table.clone(), Some(table.clone()));
                // `ON CONFLICT … DO UPDATE SET c = excluded.c` (PostgreSQL e SQLite)
                self.alias("excluded".into(), Some(table.clone()));
                if let Some(alias) = &insert.table_alias {
                    self.alias(norm(&alias.alias), Some(table.clone()));
                }
                let columns: Vec<Option<String>> = insert.columns.iter().map(last_name).collect();
                for column in columns.iter().flatten() {
                    self.columns.push((Some(table.clone()), column.clone()));
                }
                if let Some(source) = &insert.source
                    && let SetExpr::Values(values) = source.body.as_ref()
                {
                    for row in &values.rows {
                        for (column, value) in columns.iter().zip(row.content.iter()) {
                            if let Some(column) = column {
                                self.bind_to(&table, column, value);
                            }
                        }
                    }
                }
            }
            Statement::Update(update) => {
                let table = match &update.table.relation {
                    TableFactor::Table { name, .. } => last_name(name),
                    _ => None,
                };
                // `UPDATE products p SET …`: o nome da tabela também vale como qualificador.
                if let Some(table) = &table {
                    self.alias(table.clone(), Some(table.clone()));
                }
                for assignment in &update.assignments {
                    let targets: Vec<&ObjectName> = match &assignment.target {
                        AssignmentTarget::ColumnName(name) => vec![name],
                        AssignmentTarget::Tuple(names) => names.iter().collect(),
                    };
                    for target in targets {
                        if let (Some(table), Some(column)) = (&table, last_name(target)) {
                            self.columns.push((Some(table.clone()), column.clone()));
                            self.bind_to(table, &column, &assignment.value);
                        }
                    }
                }
            }
            Statement::Delete(delete) => {
                let tables = match &delete.from {
                    FromTable::WithFromKeyword(t) | FromTable::WithoutKeyword(t) => t,
                };
                if tables.len() != 1 || !delete.tables.is_empty() {
                    self.lenient = true;
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// Distância de edição, para sugerir o nome mais próximo.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev.get(j).copied().unwrap_or(0) + usize::from(ca != *cb);
            let del = prev.get(j + 1).copied().unwrap_or(0) + 1;
            let ins = cur.last().copied().unwrap_or(0) + 1;
            cur.push(sub.min(del).min(ins));
        }
        prev = cur;
    }
    prev.last().copied().unwrap_or(0)
}

fn suggest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> String {
    candidates
        .map(|c| (distance(name, c), c))
        .filter(|(d, _)| *d <= 2.max(name.len() / 3))
        .min()
        .map(|(_, c)| format!("; você quis dizer `{c}`?"))
        .unwrap_or_default()
}

/// Tipo lógico (`types::*`) de cada parâmetro conferido, por posição (`$1` → índice 0).
pub(crate) type Markers = BTreeMap<usize, &'static str>;

/// Valida a instrução contra o schema e devolve os tipos dos parâmetros conferidos.
pub(crate) fn check(sql: &str, schema: &SchemaDef) -> Result<Markers, String> {
    let statement = parse(sql)?;
    let mut c = Collector::default();
    let _ = statement.visit(&mut c); // o visitor nunca interrompe (`Break = ()`, só `Continue`)

    let known = |name: &str| schema.table(name).is_some() || c.ctes.contains(name);
    for relation in c.relations.iter().filter(|r| !c.functions.contains(*r)) {
        if !known(relation) {
            return Err(format!(
                "[RORS-SQL-004] a tabela `{relation}` não existe em `db/schema.rs`{}; se ela é nova, rode `rors db migrate`",
                suggest(relation, schema.tables.iter().map(|t| t.name.as_str()))
            ));
        }
    }
    let in_scope: Vec<&Table> = c.tables.iter().filter_map(|t| schema.table(t)).collect();

    let resolve = |col: &ColRef| -> Result<Option<(&Table, String)>, String> {
        match col {
            (Some(q), column) => match c.aliases.get(q) {
                Some(Some(table)) => match schema.table(table) {
                    Some(t) if t.column(column).is_some() => Ok(Some((t, column.clone()))),
                    Some(t) => Err(format!(
                        "[RORS-SQL-005] a coluna `{column}` não existe em `{}` (db/schema.rs){}",
                        t.name,
                        suggest(column, t.columns.iter().map(|c| c.name.as_str()))
                    )),
                    None => Ok(None), // CTE
                },
                Some(None) => Ok(None),
                None if c.ctes.contains(q) => Ok(None),
                None => Err(format!(
                    "[RORS-SQL-004] `{q}` não é tabela nem apelido desta consulta{}",
                    suggest(q, c.aliases.keys().map(String::as_str))
                )),
            },
            (None, column) => {
                let mut owners = in_scope.iter().filter(|t| t.column(column).is_some());
                match (owners.next(), owners.next()) {
                    (Some(t), None) => Ok(Some((t, column.clone()))),
                    (Some(_), Some(_)) => Ok(None), // ambígua: o banco aponta, se for o caso
                    (None, _) if c.output_aliases.contains(column) || c.lenient || !c.ctes.is_empty() => Ok(None),
                    (None, _) => Err(format!(
                        "[RORS-SQL-005] a coluna `{column}` não existe em {} (db/schema.rs){}",
                        if in_scope.is_empty() {
                            "nenhuma tabela da consulta".to_owned()
                        } else {
                            in_scope.iter().map(|t| format!("`{}`", t.name)).collect::<Vec<_>>().join(", ")
                        },
                        suggest(column, in_scope.iter().flat_map(|t| t.columns.iter().map(|c| c.name.as_str())))
                    )),
                }
            }
        }
    };

    for col in &c.columns {
        resolve(col)?;
    }
    let mut markers = Markers::new();
    for (n, col) in &c.binds {
        if let Some((table, column)) = resolve(col)?
            && let Some(marker) = table.column(&column).and_then(|c| c.ty.marker())
            && *n >= 1
        {
            markers.insert(n - 1, marker);
        }
    }
    Ok(markers)
}

fn parse(sql: &str) -> Result<Statement, String> {
    let mut statements =
        Parser::parse_sql(&GenericDialect {}, sql).map_err(|e| format!("[RORS-SQL-002] SQL inválido: {e}"))?;
    if statements.len() != 1 {
        return Err("[RORS-SQL-003] `sql!` aceita uma única instrução; separe as instruções em chamadas diferentes \
                    (numa transação, se precisarem ser atômicas)"
            .into());
    }
    let statement = statements.pop().ok_or("[RORS-SQL-002] SQL vazio")?;
    match statement {
        Statement::Query(_) | Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_) => Ok(statement),
        _ => Err("[RORS-SQL-003] `sql!` aceita SELECT, INSERT, UPDATE e DELETE; mudanças de schema vão em migrations \
                  (`rors generate migration`)"
            .into()),
    }
}

pub(crate) fn expand_sql(input: proc_macro::TokenStream) -> syn::Result<TokenStream> {
    let input: SqlInput = syn::parse(input)?;
    let span = input.sql.span();
    let err = |msg: String| syn::Error::new(span, msg);
    let tpl = template(&input.sql.value()).map_err(err)?;

    let (markers, track) = if input.unchecked {
        // Sem o schema, mas ainda uma única instrução DML que o parser entende.
        parse(&tpl.postgres).map_err(err)?;
        (Markers::new(), quote! {})
    } else {
        let dir =
            std::env::var("CARGO_MANIFEST_DIR").map_err(|_| err("[RORS-SQL-001] CARGO_MANIFEST_DIR ausente".into()))?;
        let schema = crate::schema::load(&dir).map_err(err)?;
        let markers = check(&tpl.postgres, &schema).map_err(err)?;
        // Recompila a consulta quando o schema muda.
        let track = quote! {
            const _: &[u8] = ::core::include_bytes!(::core::concat!(::core::env!("CARGO_MANIFEST_DIR"), "/db/schema.rs"));
        };
        (markers, track)
    };

    let mut params = Vec::new();
    for (i, src) in tpl.exprs.iter().enumerate() {
        let expr: syn::Expr = syn::parse_str(src).map_err(|e| {
            err(format!("[RORS-SQL-006] o parâmetro `{{{src}}}` não é uma expressão Rust válida ({e})"))
        })?;
        let value = respan(quote! { &(#expr) }, span);
        params.push(match markers.get(&i) {
            Some(marker) => {
                let marker = format_ident!("{}", marker);
                quote! { ::rors::__private::record::sql::bind::<::rors::__private::record::sql::types::#marker, _>(#value) }
            }
            None => quote! { ::rors::__private::record::sql::param(#value) },
        });
    }
    let (sqlite, postgres) = (&tpl.sqlite, &tpl.postgres);
    // Registro para o `check sql` (ADR 0068): o banco prepara o mesmo texto que a consulta envia.
    let register = quote! {
        #[::rors::__private::linkme::distributed_slice(::rors::__private::SQL_QUERIES)]
        #[linkme(crate = ::rors::__private::linkme)]
        static __RORS_SQL: ::rors::__private::SqlDef = ::rors::__private::SqlDef {
            file: ::core::file!(),
            line: ::core::line!(),
            sqlite: #sqlite,
            postgres: #postgres,
        };
    };
    Ok(quote! {{
        #track
        #register
        ::rors::__private::record::sql::Sql::__new(#sqlite, #postgres, ::std::vec![#(#params),*])
    }})
}

/// Aponta os erros de tipo das expressões para a string do SQL (o código do usuário),
/// mantendo a resolução de nomes no local da chamada.
fn respan(tokens: TokenStream, span: Span) -> TokenStream {
    tokens
        .into_iter()
        .map(|mut tt| {
            if let proc_macro2::TokenTree::Group(g) = &tt {
                let mut group = proc_macro2::Group::new(g.delimiter(), respan(g.stream(), span));
                group.set_span(span);
                tt = proc_macro2::TokenTree::Group(group);
            } else {
                tt.set_span(tt.span().resolved_at(Span::call_site()).located_at(span));
            }
            tt
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> SchemaDef {
        crate::schema::parse_file(
            r#"rors::schema! {
                categories {
                    id -> BigInt [primary_key],
                    name -> Varchar(255) [unique],
                    parent_id -> BigInt [null, references categories(id)],
                    created_at -> Timestamp,
                }
                products {
                    id -> BigInt [primary_key],
                    name -> Text,
                    price_cents -> Integer,
                    weight -> Decimal(8, 2),
                }
            }"#,
        )
        .unwrap()
    }

    fn ok(sql: &str) -> Markers {
        let tpl = template(sql).unwrap();
        check(&tpl.postgres, &schema()).unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    fn fails(sql: &str, code: &str) -> String {
        let err = template(sql).and_then(|tpl| check(&tpl.postgres, &schema())).unwrap_err();
        assert!(err.starts_with(&format!("[{code}]")), "{sql}: {err}");
        err
    }

    #[test]
    fn braces_become_dialect_placeholders() {
        let t = template(
            "SELECT '{{literal}}', \"{{x}}\" FROM t WHERE a = {a} AND b IN ({b.c}, {f(1)}) -- {c}\n /* {d} */ {{}}",
        )
        .unwrap();
        assert_eq!(t.exprs, vec!["a", "b.c", "f(1)"]);
        assert_eq!(
            t.postgres,
            "SELECT '{literal}', \"{x}\" FROM t WHERE a = $1 AND b IN ($2, $3) -- {c}\n /* {d} */ {}"
        );
        assert!(t.sqlite.contains("a = ? AND b IN (?, ?)"), "{}", t.sqlite);
        assert_eq!(template("x = {s.get(&{1})}").unwrap().exprs, vec!["s.get(&{1})"]);
    }

    #[test]
    fn malformed_parameters_are_rejected() {
        for bad in ["a = {}", "a = { }", "a = {x", "a = x}", "a = ?", "a = $1"] {
            assert!(template(bad).unwrap_err().starts_with("[RORS-SQL-006]"), "{bad}");
        }
    }

    #[test]
    fn valid_queries_pass_and_bind_types_follow_the_columns() {
        let m = ok("SELECT c.name, COUNT(s.id) AS children FROM categories c \
                    LEFT JOIN categories s ON s.parent_id = c.id \
                    WHERE c.name <> {x} AND c.created_at > {t} GROUP BY c.name ORDER BY children DESC LIMIT {n}");
        assert_eq!(m.get(&0), Some(&"Text"));
        assert_eq!(m.get(&1), Some(&"Timestamp"));
        assert_eq!(m.get(&2), None, "LIMIT não é comparado a coluna");
        let m = ok("INSERT INTO products (name, price_cents, weight) VALUES ({n}, {p}, {w})");
        assert_eq!((m.get(&0), m.get(&1), m.get(&2)), (Some(&"Text"), Some(&"Integer"), None));
        let m = ok("UPDATE products SET price_cents = {p} WHERE id IN ({a}, {b})");
        assert_eq!((m.get(&0), m.get(&1), m.get(&2)), (Some(&"Integer"), Some(&"BigInt"), Some(&"BigInt")));
        ok("DELETE FROM products WHERE name = {n}");
        ok("WITH best AS (SELECT id, name FROM products) SELECT best.name, extra FROM best");
        ok("SELECT d.total FROM (SELECT COUNT(*) AS total FROM products) d");
        ok("SELECT p.* FROM products p WHERE EXISTS (SELECT 1 FROM categories c WHERE c.id = p.id)");
    }

    #[test]
    fn unknown_tables_and_columns_are_compile_errors_with_suggestions() {
        let e = fails("SELECT * FROM prodcts", "RORS-SQL-004");
        assert!(e.contains("você quis dizer `products`?"), "{e}");
        let e = fails("SELECT p.nme FROM products p", "RORS-SQL-005");
        assert!(e.contains("`nme` não existe em `products`") && e.contains("`name`"), "{e}");
        fails("SELECT nope FROM products", "RORS-SQL-005");
        fails("SELECT x.name FROM products p", "RORS-SQL-004");
        fails("INSERT INTO products (nam) VALUES ({n})", "RORS-SQL-005");
        fails("UPDATE products SET prise = 1", "RORS-SQL-005");
    }

    #[test]
    fn common_valid_sql_is_not_rejected() {
        // UPDATE com apelido (revisão do M2.6)
        let m = ok("UPDATE products p SET price_cents = {v} WHERE p.id = {i}");
        assert_eq!((m.get(&0), m.get(&1)), (Some(&"Integer"), Some(&"BigInt")));
        // apelido da projeção usado no ORDER BY de um UNION
        ok("SELECT name AS n FROM products UNION SELECT name FROM categories ORDER BY n");
        // função de tabela não é tabela do schema
        ok("SELECT g.x FROM generate_series(1, 3) AS g(x)");
        // DEFAULT em VALUES
        let m = ok("INSERT INTO products (name, price_cents) VALUES ({a}, DEFAULT)");
        assert_eq!(m.get(&0), Some(&"Text"));
        // o mesmo apelido para tabelas diferentes em CTEs diferentes
        ok("WITH a AS (SELECT t.price_cents FROM products t), b AS (SELECT t.parent_id FROM categories t) \
            SELECT * FROM a, b");
        // CTE com o nome de uma tabela do schema
        ok("WITH products AS (SELECT 1 AS x) SELECT products.x FROM products");
        // apelido reaproveitado numa subconsulta não é conferido contra a tabela errada
        ok("SELECT p.name FROM products p WHERE EXISTS (SELECT 1 FROM categories p WHERE p.parent_id = 1)");
    }

    #[test]
    fn unknown_column_message_lists_each_table_once() {
        let e = fails("INSERT INTO products (name) VALUES ({a}) RETURNING nope", "RORS-SQL-005");
        assert!(e.contains("em `products` (db/schema.rs)"), "{e}");
    }

    #[test]
    fn braces_inside_sql_strings_are_never_parameters() {
        let e = template("SELECT * FROM products WHERE name LIKE '%{q}%'").unwrap_err();
        assert!(e.starts_with("[RORS-SQL-006]") && e.contains("LIKE {padrao}"), "{e}");
        assert!(template("SELECT \"{col}\" FROM t").unwrap_err().starts_with("[RORS-SQL-006]"));
        // JSON literal e chaves duplicadas continuam aceitos, sem virar parâmetro
        let t = template("SELECT '{\"a\": 1}', '{{q}}' WHERE x = {x}").unwrap();
        assert_eq!(t.exprs, vec!["x"]);
        assert!(t.postgres.starts_with("SELECT '{\"a\": 1}', '{q}' WHERE"), "{}", t.postgres);
    }

    #[test]
    fn postgres_strings_and_comments_do_not_shift_the_tokenizer() {
        let t = template("SELECT E'it\\'s {{a}}', $$ don't {{b}} $$, $f$ x $f$ /*/ {{c}} */ WHERE x = {x}").unwrap();
        assert_eq!(t.exprs, vec!["x"], "{}", t.postgres);
        assert!(t.postgres.ends_with("WHERE x = $1"), "{}", t.postgres);
        // chaves em literais Rust dentro da expressão
        assert_eq!(template("a = {format!(\"}}\")}").unwrap().exprs, vec!["format!(\"}}\")"]);
        assert_eq!(template("a = {'}'}").unwrap().exprs, vec!["'}'"]);
        assert_eq!(template("a = {f::<'a>(x)}").unwrap().exprs, vec!["f::<'a>(x)"]);
    }

    #[test]
    fn only_one_dml_statement_is_accepted() {
        fails("SELECT 1; SELECT 2", "RORS-SQL-003");
        fails("DROP TABLE products", "RORS-SQL-003");
        fails("CREATE TABLE x (id INT)", "RORS-SQL-003");
        fails("SELEC 1", "RORS-SQL-002");
    }
}
