use rors::prelude::*;

use rors::CspNonce;

use crate::Settings;
use crate::features::catalog::ProductRepo;

#[action(GET "/", name = "home.index")]
pub async fn index(ctx: Ctx, nonce: CspNonce) -> Html<String> {
    let settings = ctx.get::<Settings>();
    // A CSP padrão só executa scripts com o nonce desta requisição.
    Html(format!(
        "<h1>{}</h1><p>Rust on Rails está funcionando no ambiente <code>{}</code>.</p>\n<script nonce=\"{}\">document.documentElement.dataset.rors = \"ok\";</script>",
        rors::html::escape(&settings.store_name),
        ctx.env(),
        nonce.as_str()
    ))
}

/// Props da página `Dashboard` (Bridge): viram o JSON que o React recebe.
#[derive(Debug, rors::serde::Serialize, Contract)]
#[serde(crate = "rors::serde")]
pub struct DashboardProps {
    pub store_name: String,
    pub env: String,
}

/// Página React pelo Bridge (`[frontend] kind = "react"`).
#[action(GET "/painel", name = "home.dashboard")]
pub async fn dashboard(ctx: Ctx) -> Page {
    let settings = ctx.get::<Settings>();
    Page::new("Dashboard", DashboardProps { store_name: settings.store_name.clone(), env: ctx.env().to_owned() })
}

/// Verifica a conexão com o banco (`ctx.db()`), sem expor a URL.
#[action(GET "/health/db", name = "health.db")]
pub async fn db_health(ctx: Ctx) -> Result<Json<rors::serde_json::Value>> {
    let db = ctx.db();
    db.ping().await?;
    Ok(Json(rors::serde_json::json!({ "database": db.dialect().as_str(), "status": "ok" })))
}

/// Saudação no idioma do `Accept-Language` (I18n, ADR 0026).
#[action(GET "/ola/{name}", name = "home.greeting")]
pub async fn greeting(ctx: Ctx, locale: Locale, Path(name): Path<String>) -> Result<Json<rors::serde_json::Value>> {
    if name.chars().count() > 50 {
        return Err(AppError::bad_request("o nome pode ter até 50 caracteres"));
    }
    let products = ctx.get::<dyn ProductRepo>().list(None, 1000).len();
    Ok(Json(rors::serde_json::json!({
        "locale": locale.as_str(),
        "greeting": t!(locale, "home-greeting", name = name),
        "products": t!(locale, "home-products", count = products),
    })))
}

/// O caminho antigo da saudação, depreciado só nesta rota (ADR 0334): responde como
/// `/ola/{name}` e avisa a saída com `Deprecation`, `Sunset` e `Link`.
#[action(
    GET "/oi/{name}",
    name = "home.greeting_legacy",
    deprecated = "2026-11-01",
    sunset = "2027-03-31",
    deprecation_link = "https://exemplo.com/migracao-oi"
)]
pub async fn greeting_legacy(ctx: Ctx, locale: Locale, name: Path<String>) -> Result<Json<rors::serde_json::Value>> {
    greeting(ctx, locale, name).await
}

/// O IP do cliente como o servidor o vê (ADR 0169): o da conexão ou, atrás de um proxy de
/// `security.rate_limit.trusted_proxies`, o do `X-Forwarded-For`.
#[action(GET "/meu-ip", name = "home.client_ip")]
pub async fn client_ip(ClientIp(ip): ClientIp) -> Json<rors::serde_json::Value> {
    Json(rors::serde_json::json!({ "ip": ip.to_string() }))
}

/// O tema guardado no cookie `__Host-tema` (ADR 0173); `claro` quando não há.
#[action(GET "/tema", name = "home.theme")]
pub async fn theme(cookies: Cookies) -> Json<rors::serde_json::Value> {
    Json(rors::serde_json::json!({ "tema": cookies.get("tema").unwrap_or("claro") }))
}

/// Corpo de `PUT /tema`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeInput {
    pub tema: String,
}

/// Grava o tema num cookie com os padrões seguros: `__Host-`, `Secure`, `HttpOnly` e
/// `SameSite=Lax`, guardado por um ano.
#[action(PUT "/tema", name = "home.set_theme", skip_authz = "cookie do próprio navegador")]
pub async fn set_theme(Json(input): Json<ThemeInput>) -> Result<(Cookie, NoContent)> {
    if !["claro", "escuro"].contains(&input.tema.as_str()) {
        return Err(AppError::bad_request("tema inválido: use `claro` ou `escuro`"));
    }
    let cookie = Cookie::new("tema", &input.tema)?.max_age(std::time::Duration::from_secs(365 * 86_400));
    Ok((cookie, NoContent))
}

/// Apaga o cookie do tema (`Max-Age=0`).
#[action(DELETE "/tema", name = "home.clear_theme", skip_authz = "cookie do próprio navegador")]
pub async fn clear_theme() -> Result<(Cookie, NoContent)> {
    Ok((Cookie::removal("tema")?, NoContent))
}

/// Exige `Idempotency-Key` (ADR 0174) e a devolve: o lugar onde uma action real a repassaria
/// ao gateway de pagamento. Sem o cabeçalho, `428` (`RORS-WEB-008`).
#[action(POST "/recibos", name = "home.receipt", skip_authz = "exemplo sem estado")]
pub async fn receipt(key: IdempotencyKey) -> Accepted<rors::serde_json::Value> {
    Accepted(rors::serde_json::json!({ "chave": key.as_str() }))
}

/// Baixa uma nota de texto com o nome pedido (ADR 0177): o nome vem limpo no
/// `Content-Disposition`, mesmo com acentos, aspas ou `../`.
#[action(GET "/notas/{nome}", name = "home.download")]
pub async fn download(Path(nome): Path<String>) -> Download {
    Download::new(&nome, format!("Nota: {nome}\n")).content_type("text/plain; charset=utf-8")
}

/// Um arquivo do disco, lido em blocos (ADR 0206): o caminho é fixo, nunca vindo do cliente.
#[action(GET "/arquivos/rors.toml", name = "home.download_file")]
pub async fn download_file() -> Result<Download> {
    Download::file("rors.toml", concat!(env!("CARGO_MANIFEST_DIR"), "/rors.toml")).await
}

/// Um arquivo do disco que o navegador pode guardar e revalidar (ADR 0342): `Last-Modified` da
/// data do arquivo e `304` quando ele não mudou.
#[action(GET "/arquivos/Cargo.toml", name = "home.download_revalidated")]
pub async fn download_revalidated() -> Result<Download> {
    Ok(Download::file("Cargo.toml", concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).await?.revalidate())
}

/// Query de `GET /numeros`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumbersQuery {
    pub cursor: Option<u32>,
    pub limit: Option<u32>,
}

/// Os números de 1 a 10 em páginas por cursor, com o `Link` da página seguinte (ADR 0178).
#[action(GET "/numeros", name = "home.numbers")]
pub async fn numbers(links: PageLinks, Query(q): Query<NumbersQuery>) -> (PageLinks, Json<rors::serde_json::Value>) {
    let start = q.cursor.unwrap_or(0).min(10);
    let end = start.saturating_add(q.limit.unwrap_or(4).clamp(1, 10)).min(10);
    let items: Vec<u32> = (start + 1..=end).collect();
    let next = (end < 10).then(|| end.to_string());
    (links.next(next.as_deref()), Json(rors::serde_json::json!({ "items": items, "next_cursor": next })))
}

/// O nome da loja em HTML para o navegador ou em JSON para quem pede `Accept:
/// application/json` (ADR 0182); `406` para quem não aceita nenhum dos dois.
#[action(GET "/sobre", name = "home.about")]
pub async fn about(ctx: Ctx, accept: Accept) -> Negotiate<Html<String>, Json<rors::serde_json::Value>> {
    let name = ctx.get::<Settings>().store_name.clone();
    accept.negotiate(
        || Html(format!("<h1>{}</h1>", rors::html::escape(&name))),
        || Json(rors::serde_json::json!({ "loja": name })),
    )
}

/// O trace da requisição (ADR 0183): o `trace_id` e o `traceparent` que uma
/// chamada de saída levaria, filho do que chegou ou de um trace novo.
#[action(GET "/trace", name = "home.trace")]
pub async fn trace(trace: TraceContext) -> Result<Json<rors::serde_json::Value>> {
    Ok(Json(rors::serde_json::json!({
        "trace_id": trace.trace_id(),
        "parent_id": trace.parent_id(),
        "traceparent": trace.traceparent()?,
        "tracestate": trace.tracestate(),
        "baggage": trace.baggage(),
    })))
}

/// Os cabeçalhos como texto (ADR 0184): o `User-Agent` e todos os `X-Tag`, na ordem.
#[action(GET "/cabecalhos", name = "home.headers")]
pub async fn headers(headers: Headers) -> Json<rors::serde_json::Value> {
    Json(rors::serde_json::json!({
        "user_agent": headers.get("user-agent"),
        "tags": headers.get_all("x-tag").collect::<Vec<_>>(),
        "authorization": headers.contains("authorization"),
    }))
}
