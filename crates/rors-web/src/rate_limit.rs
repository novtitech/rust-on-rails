//! Limite de requisições por GCRA em memória local (docs/09 §9.6, ADR 0013).
//!
//! GCRA (*generic cell rate algorithm*) guarda um único instante por chave, o TAT (*theoretical
//! arrival time*): cada requisição empurra o TAT em `T = período / N`, e a requisição é recusada
//! quando o TAT passaria de `agora + (rajada − 1) × T`. Memória O(1) por chave, sem temporizadores.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rors_core::config::{ForwardedHeader, RateLimitRule, RateLimitSection};

use crate::error::AppError;
use crate::middleware::{Inner, Next};
use crate::security::{SecurityConfigError, invalid};

/// Maior trecho de cada parte da chave (cabeçalhos e paths longos não inflam a memória).
const MAX_KEY_PART: usize = 256;
/// Intervalo mínimo entre varreduras de uma tabela cheia: a varredura é O(n) sob o lock.
const SWEEP_INTERVAL: u64 = 1_000_000_000;
/// Intervalo entre avisos repetidos no log (proxy não declarado).
const WARN_INTERVAL: u64 = 600 * 1_000_000_000;
/// Marcador de cabeçalho ausente numa chave `header:`.
const MISSING: &str = "-";

/// Onde o limitador roda (dados da aplicação, não de `[security.rate_limit]`).
#[derive(Debug, Clone, Default)]
pub(crate) struct LimiterEnv {
    /// Path isento (o health check: o balanceador não pode receber 429).
    /// Health check e readiness: sondas frequentes de um mesmo IP.
    pub(crate) exempt_paths: Vec<String>,
    /// Avisar quando faltar o IP da conexão (fora de `test`).
    pub(crate) warn_missing_peer: bool,
}

/// Limitador validado, com uma tabela de TATs por regra.
#[derive(Debug)]
pub(crate) struct RateLimiter {
    rules: Vec<Rule>,
    trusted: Vec<Cidr>,
    forwarded_header: ForwardedHeader,
    max_keys: usize,
    ipv6_prefix: u8,
    env: LimiterEnv,
    start: Instant,
    warned_full: AtomicBool,
    warned_missing_peer: AtomicBool,
    next_xff_warning: AtomicU64,
}

#[derive(Debug)]
struct Rule {
    name: String,
    path: String,
    methods: Vec<Method>,
    key: Vec<KeyPart>,
    /// Intervalo entre requisições (`T`), em nanossegundos.
    emission: u64,
    /// Tolerância da rajada (`(burst − 1) × T`), em nanossegundos.
    tolerance: u64,
    /// `N` e a janela, para `RateLimit-Policy`.
    quota: u64,
    window: u64,
    penalty: Penalty,
    /// `action = ".."` (ADR 0121): a rota da action, resolvida no boot por [`RateLimiter::resolve_actions`].
    action: Option<ActionRule>,
    table: Mutex<Table>,
}

/// A rota de uma regra por action.
#[derive(Debug)]
struct ActionRule {
    name: String,
    /// `None` até as rotas serem resolvidas: a regra não casa com nada antes disso.
    route: Option<ActionRoute>,
}

#[derive(Debug)]
struct ActionRoute {
    /// O método da action e, se for `GET`, também `HEAD`.
    methods: Vec<Method>,
    template: String,
    segments: Vec<Segment>,
    /// Rotas do mesmo método que o roteador prefere à da action quando as duas casam com o
    /// path (`/products/new` antes de `/products/{id}`).
    stronger: Vec<Vec<Segment>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Param,
    CatchAll,
}

fn segments(template: &str) -> Vec<Segment> {
    template
        .trim_start_matches('/')
        .split('/')
        .map(|s| {
            if s.starts_with("{*") {
                Segment::CatchAll
            } else if s.starts_with('{') && s.ends_with('}') {
                Segment::Param
            } else {
                Segment::Literal(s.to_owned())
            }
        })
        .collect()
}

/// Se o path da requisição casa com a rota: literal igual, parâmetro com um segmento não
/// vazio, curinga com o resto.
fn route_matches(route: &[Segment], path: &str) -> bool {
    let mut parts = path.trim_start_matches('/').split('/');
    for segment in route {
        match segment {
            Segment::CatchAll => return true,
            Segment::Param => {
                if parts.next().is_none_or(str::is_empty) {
                    return false;
                }
            }
            Segment::Literal(lit) => {
                if parts.next() != Some(lit.as_str()) {
                    return false;
                }
            }
        }
    }
    parts.next().is_none()
}

/// Se o roteador prefere `other` a `route` num path que casa com as duas: no primeiro
/// segmento diferente, literal vence parâmetro, e parâmetro vence curinga.
fn is_stronger(other: &[Segment], route: &[Segment]) -> bool {
    for (a, b) in other.iter().zip(route) {
        if a == b {
            continue;
        }
        return matches!(
            (a, b),
            (Segment::Literal(_), Segment::Param | Segment::CatchAll) | (Segment::Param, Segment::CatchAll)
        );
    }
    false
}

/// O que acontece com quem estoura o limite (ADR 0120).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Penalty {
    /// Só espera a próxima célula do GCRA.
    None,
    /// Bloqueio de uma janela, que dobra a cada novo estouro até [`MAX_PENALTY`].
    Exponential,
}

/// Maior bloqueio da penalidade exponencial: 24 h, em nanossegundos.
const MAX_PENALTY: u64 = 24 * 3600 * 1_000_000_000;

/// Estouros seguidos de uma chave e o fim do bloqueio atual.
#[derive(Debug, Clone, Copy)]
struct Strike {
    count: u32,
    until: u64,
    /// Duração do bloqueio atual: um período quieto desse tamanho, depois do fim, zera a contagem.
    last: u64,
}

#[derive(Debug, Default)]
struct Table {
    tats: HashMap<String, u64>,
    /// Chaves bloqueadas pela penalidade exponencial; vazio nas regras sem ela.
    strikes: HashMap<String, Strike>,
    /// Antes deste instante a tabela cheia não é varrida de novo.
    next_sweep: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyPart {
    Ip,
    Path,
    Header(HeaderName),
    /// O token de `Authorization: Bearer` (ADR 0151), guardado só como hash.
    Token,
    /// Os valores de um parâmetro da query string (ADR 0160), decodificados e guardados só
    /// como hash.
    Query(String),
    /// O id do tenant resolvido pelo `ResolveTenant` do app (ADR 0419). A regra roda na camada
    /// `Tenant`, depois da resolução, e só nas requisições com tenant.
    Tenant,
    /// O usuário da sessão (`Session::subject`, ADR 0422), guardado só como hash. A regra roda
    /// na camada `Session`, com a sessão carregada, e só nas requisições com alguém logado.
    User,
}

/// Onde uma regra é conferida (ADRs 0419 e 0422): as partes `user` e `tenant` só são conhecidas
/// por dentro da pilha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Na camada do limitador, antes da sessão.
    Limiter,
    /// Na camada `Session`, com o usuário da sessão.
    Session,
    /// Na camada `Tenant`, com o tenant resolvido e o usuário da sessão.
    Tenant,
}

/// O momento da conferência e o que a requisição já sabe nele.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Late<'a> {
    phase: Phase,
    tenant: Option<i64>,
    user: Option<&'a str>,
}

impl Late<'_> {
    /// Na camada do limitador: sem tenant e sem usuário.
    const LIMITER: Late<'static> = Late { phase: Phase::Limiter, tenant: None, user: None };
}

/// Maior nome aceito em `query:<nome>`.
const MAX_QUERY_NAME: usize = 64;

/// Os valores do parâmetro `name` na query string, decodificados (`%40` e `@` dão a mesma
/// chave), na ordem em que aparecem; `None` sem nenhum.
fn query_values(query: Option<&str>, name: &str) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    for (key, value) in url::form_urlencoded::parse(query?.as_bytes()) {
        if key == name {
            let bytes = out.get_or_insert_with(Vec::new);
            if !bytes.is_empty() {
                // Separador que não aparece num texto decodificado de formulário comum.
                bytes.push(0x1e);
            }
            bytes.extend_from_slice(value.as_bytes());
        }
    }
    out
}

/// O token de um valor de `Authorization` no esquema `Bearer` (sem conferir o formato: a
/// action faz isso), ou `None`.
fn bearer_token(headers: &HeaderMap) -> Option<&[u8]> {
    let value = headers.get(header::AUTHORIZATION)?.as_bytes();
    let (scheme, token) = value.split_at_checked(7)?;
    let token = token.trim_ascii();
    (scheme.eq_ignore_ascii_case(b"bearer ") && !token.is_empty()).then_some(token)
}

/// Os 16 primeiros bytes do SHA-256 de `value`, em hexadecimal (32 caracteres), no fim de `key`.
fn push_digest<W: std::fmt::Write>(key: &mut W, value: &[u8]) -> std::fmt::Result {
    use sha2::Digest as _;
    for byte in sha2::Sha256::digest(value).iter().take(16) {
        write!(key, "{byte:02x}")?;
    }
    Ok(())
}

/// Rede `endereço/prefixo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        let (addr, prefix) = match s.trim().split_once('/') {
            Some((a, p)) => (a.parse::<IpAddr>().ok()?, Some(p.parse::<u8>().ok()?)),
            None => (s.trim().parse::<IpAddr>().ok()?, None),
        };
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        if prefix > max {
            return None;
        }
        // `::ffff:10.0.0.0/104` é a rede IPv4 `10.0.0.0/8`: os peers são canonicalizados para v4.
        match addr {
            IpAddr::V6(v6) if prefix >= 96 => match v6.to_ipv4_mapped() {
                Some(v4) => Some(Self { addr: IpAddr::V4(v4), prefix: prefix - 96 }),
                None => Some(Self { addr, prefix }),
            },
            _ => Some(Self { addr, prefix }),
        }
    }

    /// `0.0.0.0/0`, `::/0` ou equivalente: qualquer endereço.
    pub(crate) fn covers_everything(&self) -> bool {
        self.prefix == 0
    }

    pub(crate) fn contains(&self, ip: IpAddr) -> bool {
        let (net, ip, bits) = match (self.addr, canonical(ip)) {
            (IpAddr::V4(n), IpAddr::V4(i)) => (u128::from(u32::from(n)), u128::from(u32::from(i)), 32),
            (IpAddr::V6(n), IpAddr::V6(i)) => (u128::from(n), u128::from(i), 128),
            _ => return false,
        };
        let shift = bits - u32::from(self.prefix);
        let mask = if shift >= 128 { 0 } else { u128::MAX << shift };
        // Em IPv4, os bits acima de 32 são zero nos dois lados.
        (net & mask) == (ip & mask)
    }
}

/// IPv4 mapeado em IPv6 (`::ffff:1.2.3.4`) vira IPv4, para casar com regras e chaves IPv4.
pub(crate) fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

/// Chave de um IP: IPv4 inteiro; IPv6 pela rede de `prefix` bits (um cliente com um `/64`
/// não escapa do limite trocando de endereço).
fn write_ip_key(out: &mut impl std::fmt::Write, ip: IpAddr, prefix: u8) -> std::fmt::Result {
    match canonical(ip) {
        IpAddr::V6(v6) => {
            let shift = 128 - u32::from(prefix.min(128));
            let mask = if shift >= 128 { 0 } else { u128::MAX << shift };
            write!(out, "{}/{prefix}", Ipv6Addr::from(u128::from(v6) & mask))
        }
        v4 => write!(out, "{v4}"),
    }
}

#[cfg(test)]
fn ip_key(ip: IpAddr, prefix: u8) -> String {
    let mut key = String::new();
    let _ = write_ip_key(&mut key, ip, prefix);
    key
}

/// Texto curto montado na pilha, sem alocar (ADR 0062). Cabe a chave de um IPv6 com o prefixo
/// (até 43 caracteres) e a chave de uma regra com o IP e um hash (ADR 0371); um texto maior é
/// recusado com `fmt::Error`.
struct InlineStr {
    buf: [u8; INLINE_KEY],
    len: usize,
}

/// Bytes do [`InlineStr`]: o IPv6 com prefixo, o separador e dois hashes de 32 caracteres.
const INLINE_KEY: usize = 128;

impl InlineStr {
    const fn new() -> Self {
        Self { buf: [0; INLINE_KEY], len: 0 }
    }

    fn as_str(&self) -> Option<&str> {
        self.buf.get(..self.len).and_then(|b| std::str::from_utf8(b).ok())
    }
}

impl std::fmt::Write for InlineStr {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(std::fmt::Error)?;
        self.buf.get_mut(self.len..end).ok_or(std::fmt::Error)?.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// `N/s`, `N/min`, `N/h` ou `N/d` → (N, janela em nanossegundos).
fn parse_limit(limit: &str) -> Option<(u64, u64)> {
    let (n, unit) = limit.trim().split_once('/')?;
    let n: u64 = n.trim().parse().ok().filter(|n| *n > 0)?;
    let secs: u64 = match unit.trim() {
        "s" | "sec" | "seg" => 1,
        "min" | "m" => 60,
        "h" | "hour" | "hora" => 3_600,
        "d" | "day" | "dia" => 86_400,
        _ => return None,
    };
    Some((n, secs.checked_mul(1_000_000_000)?))
}

fn lock(table: &Mutex<Table>) -> MutexGuard<'_, Table> {
    // Um envenenamento do mutex (pânico em outra thread) não pode desligar o limite.
    table.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl RateLimiter {
    /// Nomes das regras que valem para `method` em `path` (o modelo da rota), em ordem.
    pub(crate) fn rules_for(&self, method: &Method, path: &str) -> Vec<String> {
        self.rules
            .iter()
            .filter(|r| match &r.action {
                // Pelo modelo da rota: `{id}` no path não é um valor.
                Some(action) => action.route.as_ref().is_some_and(|a| a.methods.contains(method) && a.template == path),
                None => r.matches(method, path),
            })
            .map(|r| r.name.clone())
            .collect()
    }

    /// Liga cada regra `action = ".."` à rota da action (ADR 0121).
    ///
    /// # Errors
    ///
    /// `RORS-SEC-004` se a action não existe.
    pub(crate) fn resolve_actions(&mut self, actions: &[&crate::action::ActionDef]) -> Result<(), SecurityConfigError> {
        // `#[action(.., rate_limit = "5/min")]` (ADR 0141): uma regra por IP só na rota dela,
        // resolvida abaixo como as regras `action = ".."` da configuração.
        for def in actions {
            let Some(limit) = def.rate_limit else { continue };
            let mut rule = RateLimitRule::new(format!("action.{}", def.name), limit);
            rule.action = def.name.to_owned();
            rule.path = "/".to_owned();
            self.rules.push(Rule::from_config(&rule)?);
        }
        for rule in &mut self.rules {
            let Some(action) = &mut rule.action else { continue };
            let def = actions.iter().find(|d| d.name == action.name).ok_or_else(|| {
                invalid(format!(
                    "`security.rate_limit.rules` `{}`: a action `{}` não existe; veja os nomes em `rors routes`",
                    rule.name, action.name
                ))
            })?;
            let method = Method::from_bytes(def.method.as_str().as_bytes())
                .map_err(|_| invalid(format!("método da action `{}` inválido", def.name)))?;
            let mut methods = vec![method.clone()];
            if method == Method::GET {
                methods.push(Method::HEAD);
            }
            let own = segments(def.path);
            let stronger = actions
                .iter()
                .filter(|d| d.method == def.method && d.path != def.path)
                .map(|d| segments(d.path))
                .filter(|other| is_stronger(other, &own))
                .collect();
            action.route = Some(ActionRoute { methods, template: def.path.to_owned(), segments: own, stronger });
        }
        Ok(())
    }

    /// Valida `[security.rate_limit]`; `None` se o limite estiver desligado.
    pub(crate) fn from_config(cfg: &RateLimitSection, env: LimiterEnv) -> Result<Option<Self>, SecurityConfigError> {
        let mut trusted = Vec::new();
        for p in &cfg.trusted_proxies {
            let cidr = Cidr::parse(p).ok_or_else(|| {
                invalid(format!("`security.rate_limit.trusted_proxies`: `{p}` não é um IP nem um CIDR (`10.0.0.0/8`)"))
            })?;
            if cidr.prefix == 0 {
                return Err(invalid(format!(
                    "`security.rate_limit.trusted_proxies`: `{p}` confiaria em qualquer endereço, e todo cliente poderia escolher o próprio IP pelo `X-Forwarded-For`; liste só as redes dos seus proxies"
                )));
            }
            trusted.push(cidr);
        }
        if cfg.max_keys == 0 {
            return Err(invalid("`security.rate_limit.max_keys` precisa ser maior que zero"));
        }
        if !(32..=128).contains(&cfg.ipv6_prefix) {
            return Err(invalid(format!(
                "`security.rate_limit.ipv6_prefix = {}` precisa estar entre 32 e 128",
                cfg.ipv6_prefix
            )));
        }
        let mut rules = Vec::new();
        for r in &cfg.rules {
            let valid_name = !r.name.is_empty()
                && r.name.len() <= 64
                && r.name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
            if !valid_name || rules.iter().any(|x: &Rule| x.name == r.name) {
                return Err(invalid(format!(
                    "`security.rate_limit.rules`: toda regra precisa de `name` único, com letras ASCII, dígitos, `_`, `.` ou `-` (`{}`)",
                    r.name
                )));
            }
            rules.push(Rule::from_config(r)?);
        }
        if !cfg.enabled {
            return Ok(None);
        }
        Ok(Some(Self {
            rules,
            trusted,
            forwarded_header: cfg.forwarded_header,
            max_keys: cfg.max_keys,
            ipv6_prefix: cfg.ipv6_prefix,
            env,
            start: Instant::now(),
            warned_full: AtomicBool::new(false),
            warned_missing_peer: AtomicBool::new(false),
            next_xff_warning: AtomicU64::new(0),
        }))
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// IP do cliente: o da conexão ou, se ela vier de um proxy confiável, o primeiro endereço
    /// não confiável do `X-Forwarded-For`, lido da direita para a esquerda.
    fn client_ip(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Option<IpAddr> {
        let Some(peer) = peer.map(canonical) else {
            if self.env.warn_missing_peer && !self.warned_missing_peer.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    code = "RORS-SEC-005",
                    "requisição sem o IP da conexão: todos os clientes dividem o mesmo limite. Sirva com `App::serve` ou com `into_make_service_with_connect_info::<SocketAddr>()`"
                );
            }
            return None;
        };
        if !self.trusted.iter().any(|c| c.contains(peer)) {
            // Atrás de um proxy não declarado, todos os clientes dividiriam o IP do proxy.
            let now = self.now();
            let forwarded = headers.contains_key("x-forwarded-for") || headers.contains_key(header::FORWARDED);
            if forwarded && self.next_xff_warning.load(Ordering::Relaxed) <= now {
                self.next_xff_warning.store(now.saturating_add(WARN_INTERVAL), Ordering::Relaxed);
                tracing::warn!(
                    code = "RORS-SEC-005",
                    %peer,
                    "X-Forwarded-For ou Forwarded recebido de uma conexão fora de `security.rate_limit.trusted_proxies`; o limite usa o IP da conexão. Atrás de proxy, declare-o"
                );
            }
            return Some(peer);
        }
        Some(forwarded_client(peer, headers, &self.trusted, self.forwarded_header))
    }

    /// Confere todas as regras que casam em duas fases: decide com todas as tabelas travadas (em
    /// ordem fixa, sem risco de impasse) e só grava os novos TATs se todas aceitarem. Uma
    /// recusa não consome cota das outras regras.
    fn check(
        &self,
        method: &Method,
        path: &str,
        query: Option<&str>,
        ip: Option<IpAddr>,
        headers: &HeaderMap,
    ) -> Result<(), Denied> {
        self.check_phase(method, path, query, ip, headers, Late::LIMITER)
    }

    /// [`RateLimiter::check`] num dos momentos de [`Phase`]: só as regras daquele momento, e
    /// só as que têm o tenant e o usuário que a chave pede (ADRs 0419 e 0422).
    fn check_phase(
        &self,
        method: &Method,
        path: &str,
        query: Option<&str>,
        ip: Option<IpAddr>,
        headers: &HeaderMap,
        late: Late<'_>,
    ) -> Result<(), Denied> {
        if self.env.exempt_paths.iter().any(|p| p == path) {
            return Ok(());
        }
        let mut ip_text = InlineStr::new();
        // Uma chave que não coubesse cairia em "desconhecido", que é compartilhada: mais restritiva.
        let ip =
            ip.and_then(|ip| write_ip_key(&mut ip_text, ip, self.ipv6_prefix).ok()).and_then(|()| ip_text.as_str());
        let mut rules = self.rules.iter().filter(|r| r.matches(method, path) && r.applies(late));
        let Some(first) = rules.next() else { return Ok(()) };
        // Caminho comum, uma regra só: sem as listas do caso geral (ADR 0062).
        if rules.clone().next().is_none() {
            // A chave é montada na pilha; só a que não cabe vai para uma `String` (ADR 0371).
            let mut inline = InlineStr::new();
            let owned: String;
            let written = first.write_key_in(&mut inline, ip, path, query, headers, late);
            let key = match written.ok().and_then(|()| inline.as_str()) {
                Some(key) => key,
                None => {
                    owned = first.key_for_in(ip, path, query, headers, late);
                    owned.as_str()
                }
            };
            let now = self.now();
            let mut table = lock(&first.table);
            let new_tat = first.decide(&mut table, key, now, self.max_keys)?;
            first.store(&mut table, key, new_tat, now, self.max_keys, &self.warned_full);
            return Ok(());
        }
        let matched: Vec<(&Rule, String)> =
            std::iter::once(first).chain(rules).map(|r| (r, r.key_for_in(ip, path, query, headers, late))).collect();
        let now = self.now();
        let mut tables: Vec<MutexGuard<'_, Table>> = matched.iter().map(|(r, _)| lock(&r.table)).collect();
        let mut decided = Vec::with_capacity(matched.len());
        for ((rule, key), table) in matched.iter().zip(tables.iter_mut()) {
            decided.push(rule.decide(table, key, now, self.max_keys)?);
        }
        for (((rule, key), table), new_tat) in matched.iter().zip(tables.iter_mut()).zip(decided) {
            rule.store(table, key, new_tat, now, self.max_keys, &self.warned_full);
        }
        Ok(())
    }

    /// Se alguma regra é conferida em `phase`: só então a camada `Session` ou a `Tenant` recebe
    /// o limitador (ADRs 0419 e 0422).
    pub(crate) fn has_rules_in(&self, phase: Phase) -> bool {
        self.rules.iter().any(|r| r.phase() == phase)
    }

    /// Recusa no boot a regra com a parte `tenant` num app sem `.tenant::<T>()` (ADR 0419): ela
    /// nunca valeria, em silêncio.
    ///
    /// # Errors
    ///
    /// `RORS-SEC-004` com o nome da primeira regra assim.
    pub(crate) fn require_tenant_resolver(&self, has_resolver: bool) -> Result<(), SecurityConfigError> {
        match self.rules.iter().find(|r| r.uses_tenant()) {
            Some(rule) if !has_resolver => Err(invalid(format!(
                "`security.rate_limit.rules` `{}`: `key` usa `tenant`, mas o app não resolve tenant; registre o \
                 resolvedor com `.tenant::<T>()` no `App::builder()` ou tire `tenant` da chave",
                rule.name
            ))),
            _ => Ok(()),
        }
    }

    /// As regras com a parte `tenant`, na camada `Tenant`, com o id resolvido e o usuário da
    /// sessão (ADR 0419): a resposta `429 RORS-SEC-005` se alguma recusar.
    pub(crate) fn check_tenant(&self, req: &Request, tenant: i64, user: Option<&str>) -> Option<Response> {
        self.check_late(req, Late { phase: Phase::Tenant, tenant: Some(tenant), user })
    }

    /// As regras com a parte `user` e sem `tenant`, na camada `Session`, com o usuário logado
    /// (ADR 0422): a resposta `429 RORS-SEC-005` se alguma recusar.
    pub(crate) fn check_session(&self, req: &Request, user: &str) -> Option<Response> {
        self.check_late(req, Late { phase: Phase::Session, tenant: None, user: Some(user) })
    }

    fn check_late(&self, req: &Request, late: Late<'_>) -> Option<Response> {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let ip = self.client_ip(peer, req.headers());
        let checked = self.check_phase(req.method(), req.uri().path(), req.uri().query(), ip, req.headers(), late);
        checked.err().map(IntoResponse::into_response)
    }

    /// Middleware: `429 RORS-SEC-005` acima do limite.
    pub(crate) async fn handle<S: Inner>(self: Arc<Self>, req: Request, next: Next<S>) -> Response {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        let ip = self.client_ip(peer, req.headers());
        match self.check(req.method(), req.uri().path(), req.uri().query(), ip, req.headers()) {
            Ok(()) => next.run(req).await,
            Err(denied) => denied.into_response(),
        }
    }
}

/// O cliente atrás de `peer`, um proxy confiável: o primeiro endereço não confiável do
/// `X-Forwarded-For` (ou do `for=` do `Forwarded`, conforme `header`), lido da direita para a
/// esquerda (cada proxy acrescenta à direita; o que está à esquerda do primeiro não confiável
/// pode ter sido escrito pelo próprio cliente). Um salto que não é um IP encerra a leitura.
pub(crate) fn forwarded_client(peer: IpAddr, headers: &HeaderMap, trusted: &[Cidr], header: ForwardedHeader) -> IpAddr {
    let name = match header {
        ForwardedHeader::XForwardedFor => HeaderName::from_static("x-forwarded-for"),
        ForwardedHeader::Forwarded => header::FORWARDED,
    };
    let hops: Vec<&str> =
        headers.get_all(name).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).collect();
    let mut client = peer;
    // Da direita: os saltos à esquerda podem ter sido escritos pelo cliente.
    for hop in hops.iter().rev().take(MAX_HOPS) {
        let hop = match header {
            ForwardedHeader::XForwardedFor => Some(*hop),
            ForwardedHeader::Forwarded => forwarded_for(hop),
        };
        let Some(ip) = hop.and_then(parse_hop) else { break };
        client = ip;
        if !trusted.iter().any(|c| c.contains(ip)) {
            break;
        }
    }
    client
}

/// Mais saltos lidos de uma requisição, a partir da direita: uma cadeia real de proxies é curta.
const MAX_HOPS: usize = 64;

/// O valor de `for=` de um elemento do `Forwarded` (`for="[2001:db8::1]:443";proto=https`),
/// sem as aspas. O nome do parâmetro não distingue maiúsculas (RFC 7239 §4).
fn forwarded_for(element: &str) -> Option<&str> {
    element.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        name.trim().eq_ignore_ascii_case("for").then(|| value.trim().trim_matches('"'))
    })
}

fn parse_hop(hop: &str) -> Option<IpAddr> {
    let hop = hop.trim();
    // `[2001:db8::1]:443` e `1.2.3.4:443` também aparecem em alguns proxies.
    let bare = hop.strip_prefix('[').and_then(|h| h.split_once(']')).map_or(hop, |(h, _)| h);
    bare.parse::<IpAddr>().ok().or_else(|| bare.rsplit_once(':').and_then(|(h, _)| h.parse().ok())).map(canonical)
}

impl Rule {
    fn from_config(r: &RateLimitRule) -> Result<Self, SecurityConfigError> {
        let field = |what: String| invalid(format!("`security.rate_limit.rules` `{}`: {what}", r.name));
        let (quota, window) = parse_limit(&r.limit)
            .ok_or_else(|| field(format!("`limit = \"{}\"` inválido; use `N/s`, `N/min`, `N/h` ou `N/d`", r.limit)))?;
        // O path da requisição chega codificado (`%C3%A9`): uma regra com `%` ou não ASCII
        // nunca casaria, em silêncio.
        if !r.path.starts_with('/')
            || !r.path.is_ascii()
            || r.path.contains('%')
            || r.path.chars().any(char::is_control)
        {
            return Err(field(format!(
                "`path = \"{}\"` precisa começar com `/` e ter só caracteres ASCII, sem `%`",
                r.path
            )));
        }
        let mut methods = Vec::new();
        for m in &r.methods {
            let method = Method::from_bytes(m.trim().to_ascii_uppercase().as_bytes())
                .map_err(|_| field(format!("método `{m}` inválido")))?;
            // O axum responde HEAD com a action de GET: limitar um sem o outro seria um atalho.
            if method == Method::GET && !methods.contains(&Method::HEAD) {
                methods.push(Method::HEAD);
            }
            if !methods.contains(&method) {
                methods.push(method);
            }
        }
        if r.key.is_empty() {
            return Err(field("`key` vazio; use `[\"ip\"]`".into()));
        }
        let mut key = Vec::new();
        for k in &r.key {
            key.push(match k.trim() {
                "ip" => KeyPart::Ip,
                "path" => KeyPart::Path,
                "token" => KeyPart::Token,
                "tenant" => KeyPart::Tenant,
                "user" => KeyPart::User,
                other => match (other.strip_prefix("header:"), other.strip_prefix("query:")) {
                    (Some(h), _) => KeyPart::Header(
                        HeaderName::from_bytes(h.trim().to_ascii_lowercase().as_bytes())
                            .map_err(|_| field(format!("cabeçalho `{h}` inválido em `key`")))?,
                    ),
                    (None, Some(q)) => {
                        let name = q.trim();
                        let valid = !name.is_empty()
                            && name.len() <= MAX_QUERY_NAME
                            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.[]".contains(c));
                        if !valid {
                            return Err(field(format!(
                                "parâmetro `{q}` inválido em `key`; use letras, dígitos e `_-.[]`, até \
                                 {MAX_QUERY_NAME} caracteres"
                            )));
                        }
                        KeyPart::Query(name.to_owned())
                    }
                    (None, None) => {
                        return Err(field(format!(
                            "`key` desconhecida `{other}`; use `ip`, `path`, `token`, `user`, `tenant`, \
                             `header:<nome>` ou `query:<nome>`"
                        )));
                    }
                },
            });
        }
        let action = r.action.trim();
        if !action.is_empty() && (!r.path.trim_end_matches('/').is_empty() || !r.methods.is_empty()) {
            return Err(field(format!(
                "`action = \"{action}\"` já define a rota e o método; tire `path` e `methods` da regra"
            )));
        }
        let action = (!action.is_empty()).then(|| ActionRule { name: action.to_owned(), route: None });
        let penalty = match r.penalty.trim() {
            "" | "none" => Penalty::None,
            "exponential" => Penalty::Exponential,
            other => return Err(field(format!("`penalty = \"{other}\"` inválido; use `none` ou `exponential`"))),
        };
        let burst = if r.burst == 0 { quota } else { u64::from(r.burst) };
        let emission = (window / quota).max(1);
        Ok(Self {
            name: r.name.clone(),
            path: r.path.trim_end_matches('/').to_owned(),
            methods,
            key,
            emission,
            // A primeira requisição consome uma célula; `burst` requisições seguidas cabem.
            tolerance: emission.saturating_mul(burst.saturating_sub(1)),
            quota,
            window,
            penalty,
            action,
            table: Mutex::new(Table::default()),
        })
    }

    fn matches(&self, method: &Method, path: &str) -> bool {
        if let Some(action) = &self.action {
            return action.route.as_ref().is_some_and(|r| {
                r.methods.contains(method)
                    && route_matches(&r.segments, path)
                    && !r.stronger.iter().any(|s| route_matches(s, path))
            });
        }
        let path_ok = self.path.is_empty()
            || path == self.path
            || path.strip_prefix(self.path.as_str()).is_some_and(|r| r.starts_with('/'));
        path_ok && (self.methods.is_empty() || self.methods.contains(method))
    }

    #[cfg(test)]
    fn key_for(&self, ip: Option<&str>, path: &str, query: Option<&str>, headers: &HeaderMap) -> String {
        self.key_for_in(ip, path, query, headers, Late::LIMITER)
    }

    /// Chave da requisição nesta regra. Cabeçalho, token ou parâmetro ausente vira `-`: a regra
    /// continua valendo (omitir o cabeçalho não escapa das outras partes da chave). Token,
    /// cabeçalhos de credenciais, parâmetros e o usuário da sessão entram como hash; o `tenant` é o
    /// id resolvido (ADRs 0419 e 0422).
    fn key_for_in(
        &self,
        ip: Option<&str>,
        path: &str,
        query: Option<&str>,
        headers: &HeaderMap,
        late: Late<'_>,
    ) -> String {
        let mut key = String::with_capacity(48);
        // Escrever numa `String` não falha.
        let _ = self.write_key_in(&mut key, ip, path, query, headers, late);
        key
    }

    #[cfg(test)]
    fn write_key<W: std::fmt::Write>(
        &self,
        key: &mut W,
        ip: Option<&str>,
        path: &str,
        query: Option<&str>,
        headers: &HeaderMap,
    ) -> std::fmt::Result {
        self.write_key_in(key, ip, path, query, headers, Late::LIMITER)
    }

    /// Se a chave tem a parte `tenant`: a regra roda na camada `Tenant` (ADR 0419).
    fn uses_tenant(&self) -> bool {
        self.key.contains(&KeyPart::Tenant)
    }

    /// Onde a regra é conferida: com `tenant`, na camada `Tenant`; só com `user`, na `Session`.
    fn phase(&self) -> Phase {
        if self.uses_tenant() {
            Phase::Tenant
        } else if self.key.contains(&KeyPart::User) {
            Phase::Session
        } else {
            Phase::Limiter
        }
    }

    /// Se a regra vale neste momento: é dele, e a requisição tem o tenant e o usuário que a
    /// chave pede. Sem eles, a regra não se aplica (a página pública fica com as regras por IP).
    fn applies(&self, late: Late<'_>) -> bool {
        self.phase() == late.phase
            && (!self.uses_tenant() || late.tenant.is_some())
            && (!self.key.contains(&KeyPart::User) || late.user.is_some())
    }

    /// Escreve a chave de [`Rule::key_for_in`] em `key`; o erro vem só de quem a recebe, como o
    /// [`InlineStr`] cheio.
    fn write_key_in<W: std::fmt::Write>(
        &self,
        key: &mut W,
        ip: Option<&str>,
        path: &str,
        query: Option<&str>,
        headers: &HeaderMap,
        late: Late<'_>,
    ) -> std::fmt::Result {
        for (i, part) in self.key.iter().enumerate() {
            if i > 0 {
                key.write_char('\u{1f}')?;
            }
            let value = match part {
                KeyPart::Ip => std::borrow::Cow::Borrowed(ip.unwrap_or("desconhecido")),
                KeyPart::Path => std::borrow::Cow::Borrowed(path),
                KeyPart::User => {
                    match late.user {
                        Some(user) => push_digest(key, user.as_bytes())?,
                        None => key.write_str(MISSING)?,
                    }
                    continue;
                }
                KeyPart::Tenant => {
                    match late.tenant {
                        Some(id) => write!(key, "{id}")?,
                        None => key.write_str(MISSING)?,
                    }
                    continue;
                }
                KeyPart::Token => {
                    match bearer_token(headers) {
                        Some(token) => push_digest(key, token)?,
                        None => key.write_str(MISSING)?,
                    }
                    continue;
                }
                KeyPart::Query(name) => {
                    match query_values(query, name) {
                        Some(values) => push_digest(key, &values)?,
                        None => key.write_str(MISSING)?,
                    }
                    continue;
                }
                KeyPart::Header(name) if crate::headers::is_secret_header(name) => {
                    match headers.get(name) {
                        Some(value) => push_digest(key, value.as_bytes())?,
                        None => key.write_str(MISSING)?,
                    }
                    continue;
                }
                KeyPart::Header(name) => headers
                    .get(name)
                    .map_or(std::borrow::Cow::Borrowed(MISSING), |v| String::from_utf8_lossy(v.as_bytes())),
            };
            for c in value.chars().take(MAX_KEY_PART) {
                key.write_char(c)?;
            }
        }
        Ok(())
    }

    /// GCRA, sem gravar o TAT: o novo TAT se a requisição couber, ou a recusa com o tempo de
    /// espera. Com a penalidade exponencial, a recusa grava o estouro e bloqueia a chave.
    fn decide(&self, table: &mut Table, key: &str, now: u64, max_keys: usize) -> Result<u64, Denied> {
        let strike = table.strikes.get(key).copied();
        if let Some(strike) = strike
            && strike.until > now
        {
            // Bloqueada: espera o fim, sem contar outro estouro.
            return Err(self.denied(strike.until - now));
        }
        let tat = table.tats.get(key).copied().unwrap_or(now).max(now);
        let new_tat = tat.saturating_add(self.emission);
        let allow_at = new_tat.saturating_sub(self.tolerance).saturating_sub(self.emission);
        if allow_at <= now {
            return Ok(new_tat);
        }
        if self.penalty == Penalty::None {
            return Err(self.denied(allow_at - now));
        }
        // Um período quieto do tamanho do último bloqueio, depois do fim dele, zera a contagem.
        let count = match strike {
            Some(s) if now < s.until.saturating_add(s.last) => s.count.saturating_add(1),
            _ => 1,
        };
        let block = self.window.saturating_mul(1_u64 << count.saturating_sub(1).min(32)).min(MAX_PENALTY);
        if !table.strikes.contains_key(key) && table.strikes.len() >= max_keys {
            table.strikes.retain(|_, s| s.until.saturating_add(s.last) > now);
            if table.strikes.len() >= max_keys
                && let Some(evicted) = table.strikes.keys().next().cloned()
            {
                table.strikes.remove(&evicted);
            }
        }
        table.strikes.insert(key.to_owned(), Strike { count, until: now.saturating_add(block), last: block });
        Err(self.denied(block))
    }

    fn denied(&self, wait: u64) -> Denied {
        Denied {
            rule: self.name.clone(),
            retry_after: Duration::from_nanos(wait),
            quota: self.quota,
            window: Duration::from_nanos(self.window),
        }
    }

    /// Grava o TAT. Com a tabela cheia, descarta as chaves já liberadas (no máximo uma
    /// varredura por segundo) e, se ainda faltar espaço, uma chave qualquer: toda chave nova
    /// é contada, e a chave descartada só recomeça com a cota cheia.
    fn store(&self, table: &mut Table, key: &str, new_tat: u64, now: u64, max_keys: usize, warned: &AtomicBool) {
        // Chave conhecida: atualiza no lugar, sem alocar.
        if let Some(tat) = table.tats.get_mut(key) {
            *tat = new_tat;
            return;
        }
        if table.tats.len() >= max_keys {
            if now >= table.next_sweep {
                // Chaves cujo TAT já passou estão com a cota cheia: descartá-las não muda nada.
                table.tats.retain(|_, t| *t > now);
                table.next_sweep = now.saturating_add(SWEEP_INTERVAL);
            }
            if table.tats.len() >= max_keys {
                if !warned.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        code = "RORS-SEC-005",
                        rule = %self.name,
                        max_keys,
                        "tabela do limite de requisições cheia; chaves antigas são descartadas para abrir espaço"
                    );
                }
                if let Some(evicted) = table.tats.keys().next().cloned() {
                    table.tats.remove(&evicted);
                }
            }
        }
        table.tats.insert(key.to_owned(), new_tat);
    }
}

/// Recusa do limite.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Denied {
    rule: String,
    retry_after: Duration,
    quota: u64,
    window: Duration,
}

impl IntoResponse for Denied {
    fn into_response(self) -> Response {
        let secs = self.retry_after.as_secs() + u64::from(self.retry_after.subsec_nanos() > 0);
        let mut response = AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "RORS-SEC-005",
            format!("Limite de requisições excedido. Tente de novo em {secs} s."),
        )
        .into_response();
        let headers = response.headers_mut();
        let mut set = |name: HeaderName, value: String| {
            if let Ok(v) = HeaderValue::from_str(&value) {
                headers.insert(name, v);
            }
        };
        set(header::RETRY_AFTER, secs.to_string());
        // draft-ietf-httpapi-ratelimit-headers: política e estado restante.
        set(
            HeaderName::from_static("ratelimit-policy"),
            format!("\"{}\";q={};w={}", self.rule, self.quota, self.window.as_secs()),
        );
        set(HeaderName::from_static("ratelimit"), format!("\"{}\";r=0;t={secs}", self.rule));
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limiter(rules: Vec<RateLimitRule>, trusted: &[&str], max_keys: usize) -> RateLimiter {
        let mut cfg = RateLimitSection::default();
        cfg.rules = rules;
        cfg.trusted_proxies = trusted.iter().map(|s| (*s).to_owned()).collect();
        cfg.max_keys = max_keys;
        RateLimiter::from_config(&cfg, LimiterEnv { exempt_paths: vec!["/up".into()], warn_missing_peer: false })
            .unwrap()
            .unwrap()
    }

    const SEC: u64 = 1_000_000_000;

    /// Decide e grava, como uma requisição com uma só regra.
    fn admit(l: &RateLimiter, key: &str, now: u64) -> Result<(), Denied> {
        let rule = &l.rules[0];
        let mut table = lock(&rule.table);
        let tat = rule.decide(&mut table, key, now, l.max_keys)?;
        rule.store(&mut table, key, tat, now, l.max_keys, &l.warned_full);
        Ok(())
    }

    #[test]
    fn gcra_allows_the_burst_then_one_cell_per_interval() {
        let l = limiter(vec![RateLimitRule::new("r", "2/s")], &[], 10);
        assert!(admit(&l, "k", 0).is_ok());
        assert!(admit(&l, "k", 0).is_ok(), "rajada de 2");
        let denied = admit(&l, "k", 0).unwrap_err();
        assert_eq!(denied.retry_after, Duration::from_millis(500));
        assert!(admit(&l, "k", SEC / 2).is_ok(), "uma célula a cada 500 ms");
        assert!(admit(&l, "k", SEC / 2).is_err());
        assert!(admit(&l, "outra", 0).is_ok(), "chaves independentes");
        assert!(admit(&l, "k", 10 * SEC).is_ok() && admit(&l, "k", 10 * SEC).is_ok(), "recupera");
    }

    #[test]
    fn exponential_penalty_blocks_for_a_window_and_doubles_on_each_new_violation() {
        let mut r = RateLimitRule::new("login", "2/s");
        r.penalty = "exponential".into();
        let l = limiter(vec![r], &[], 10);
        assert!(admit(&l, "k", 0).is_ok() && admit(&l, "k", 0).is_ok());
        let first = admit(&l, "k", 0).unwrap_err();
        assert_eq!(first.retry_after, Duration::from_secs(1), "o primeiro estouro bloqueia uma janela");
        // Durante o bloqueio, a espera diminui e nenhum estouro novo é contado.
        assert_eq!(admit(&l, "k", SEC / 2).unwrap_err().retry_after, Duration::from_millis(500));
        assert!(admit(&l, "outra", SEC / 2).is_ok(), "só a chave que estourou");
        // Acabou o bloqueio: a cota volta; estourar de novo logo dobra.
        assert!(admit(&l, "k", SEC).is_ok() && admit(&l, "k", SEC).is_ok());
        assert_eq!(admit(&l, "k", SEC).unwrap_err().retry_after, Duration::from_secs(2));
        assert!(admit(&l, "k", 3 * SEC).is_ok() && admit(&l, "k", 3 * SEC).is_ok());
        assert_eq!(admit(&l, "k", 3 * SEC).unwrap_err().retry_after, Duration::from_secs(4));
        // Um período quieto do tamanho do último bloqueio zera a contagem.
        assert!(admit(&l, "k", 11 * SEC).is_ok() && admit(&l, "k", 11 * SEC).is_ok());
        assert_eq!(admit(&l, "k", 11 * SEC).unwrap_err().retry_after, Duration::from_secs(1));
    }

    #[test]
    fn the_penalty_stops_at_a_day_and_its_table_stays_bounded() {
        let mut r = RateLimitRule::new("r", "1/h");
        r.penalty = "exponential".into();
        let l = limiter(vec![r], &[], 2);
        let mut now = 0;
        let mut last = Duration::ZERO;
        for _ in 0..12 {
            assert!(admit(&l, "k", now).is_ok());
            last = admit(&l, "k", now).unwrap_err().retry_after;
            now += u64::try_from(last.as_nanos()).unwrap();
        }
        assert_eq!(last, Duration::from_secs(24 * 3600), "teto de 24 h");
        for key in ["a", "b", "c", "d"] {
            assert!(admit(&l, key, now).is_ok());
            assert!(admit(&l, key, now).is_err());
        }
        assert!(lock(&l.rules[0].table).strikes.len() <= 2, "no máximo `max_keys` chaves bloqueadas");
    }

    #[test]
    fn a_literal_route_beats_a_parameter_and_a_parameter_beats_a_catch_all() {
        let show = segments("/categories/{id}");
        assert!(route_matches(&show, "/categories/7") && route_matches(&show, "/categories/stats"));
        assert!(!route_matches(&show, "/categories") && !route_matches(&show, "/categories/7/children"));
        assert!(!route_matches(&show, "/categories/"), "parâmetro vazio não casa");
        assert!(is_stronger(&segments("/categories/stats"), &show));
        assert!(!is_stronger(&show, &segments("/categories/stats")));
        assert!(is_stronger(&show, &segments("/categories/{*rest}")));
        assert!(!is_stronger(&segments("/products/{id}"), &show), "outra rota não disputa o path");
        assert!(route_matches(&segments("/files/{*rest}"), "/files/a/b"));
        assert!(route_matches(&segments("/"), "/") && !route_matches(&segments("/"), "/x"));
    }

    #[test]
    fn burst_one_means_no_burst() {
        let mut r = RateLimitRule::new("r", "60/min");
        r.burst = 1;
        let l = limiter(vec![r], &[], 10);
        assert!(admit(&l, "k", 0).is_ok());
        assert!(admit(&l, "k", 0).is_err(), "sem rajada");
        assert!(admit(&l, "k", SEC).is_ok());
    }

    #[test]
    fn full_table_counts_every_new_key_and_sweeps_at_most_once_per_second() {
        let l = limiter(vec![RateLimitRule::new("r", "1/h")], &[], 2);
        assert!(admit(&l, "a", 0).is_ok() && admit(&l, "b", 0).is_ok());
        assert!(admit(&l, "c", 0).is_ok(), "chave nova entra no lugar de outra");
        assert!(l.warned_full.load(Ordering::Relaxed));
        assert!(admit(&l, "c", 0).is_err(), "e passa a ser limitada (não falha aberto)");
        assert_eq!(lock(&l.rules[0].table).tats.len(), 2, "a memória fica no limite");
        let next = lock(&l.rules[0].table).next_sweep;
        assert_eq!(next, SWEEP_INTERVAL, "a varredura fica para depois de 1 s");
        // Muitas chaves novas no mesmo segundo: nenhuma varredura extra, todas contadas.
        for i in 0..50 {
            assert!(admit(&l, &format!("n{i}"), 10).is_ok());
            assert!(admit(&l, &format!("n{i}"), 10).is_err(), "n{i}");
        }
        assert_eq!(lock(&l.rules[0].table).next_sweep, next);
    }

    #[test]
    fn a_denial_does_not_consume_the_other_rules() {
        let mut login = RateLimitRule::new("login", "1/h");
        login.path = "/session".into();
        let l = limiter(vec![RateLimitRule::new("global", "3/h"), login], &[], 10);
        let h = HeaderMap::new();
        assert!(l.check(&Method::POST, "/session", None, None, &h).is_ok());
        for _ in 0..5 {
            assert_eq!(l.check(&Method::POST, "/session", None, None, &h).unwrap_err().rule, "login");
        }
        assert!(l.check(&Method::GET, "/", None, None, &h).is_ok(), "a global ainda tem cota");
        assert!(l.check(&Method::GET, "/", None, None, &h).is_ok());
        assert_eq!(l.check(&Method::GET, "/", None, None, &h).unwrap_err().rule, "global");
        assert!(l.check(&Method::GET, "/up", None, None, &h).is_ok(), "o health check é isento");
    }

    #[test]
    fn one_rule_limits_each_client_by_its_address_without_lists() {
        let l = limiter(vec![RateLimitRule::new("global", "1/h")], &[], 10);
        let h = HeaderMap::new();
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        // O IPv6 mais longo, com o prefixo, ainda cabe na chave montada na pilha.
        let long = "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff";
        assert!(l.check(&Method::GET, "/", None, ip(long), &h).is_ok());
        assert_eq!(
            l.check(&Method::GET, "/", None, ip("ffff:ffff:ffff:ffff::1"), &h).unwrap_err().rule,
            "global",
            "mesmo /64"
        );
        assert!(l.check(&Method::GET, "/", None, ip("203.0.113.9"), &h).is_ok());
        assert!(l.check(&Method::GET, "/", None, ip("203.0.113.9"), &h).is_err());
        assert!(l.check(&Method::GET, "/", None, ip("203.0.113.10"), &h).is_ok(), "outro cliente");
        let mut text = InlineStr::new();
        assert!(
            std::fmt::Write::write_str(&mut text, &"x".repeat(INLINE_KEY + 1)).is_err(),
            "texto maior que a pilha é recusado"
        );
    }

    #[test]
    fn ipv6_counts_by_prefix_and_ipv4_by_address() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(ip_key(ip("2001:db8:1:2::1"), 64), ip_key(ip("2001:db8:1:2:ffff::9"), 64));
        assert_ne!(ip_key(ip("2001:db8:1:2::1"), 64), ip_key(ip("2001:db8:1:3::1"), 64));
        assert_eq!(ip_key(ip("2001:db8:1:2::1"), 64), "2001:db8:1:2::/64");
        assert_eq!(ip_key(ip("::ffff:203.0.113.9"), 64), "203.0.113.9");
        assert_ne!(ip_key(ip("203.0.113.9"), 64), ip_key(ip("203.0.113.10"), 64));
    }

    #[test]
    fn client_ip_trusts_forwarded_for_only_from_trusted_proxies() {
        let l = limiter(vec![], &["10.0.0.0/8", "::1", "::ffff:192.168.0.0/112"], 10);
        let xff = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert("x-forwarded-for", HeaderValue::from_str(v).unwrap());
            h
        };
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        assert_eq!(l.client_ip(ip("203.0.113.9"), &xff("1.1.1.1")), ip("203.0.113.9"), "conexão direta ignora XFF");
        assert!(l.next_xff_warning.load(Ordering::Relaxed) > 0, "e avisa (de novo após 10 min)");
        assert_eq!(l.client_ip(ip("10.0.0.5"), &xff("1.1.1.1, 198.51.100.7, 10.0.0.2")), ip("198.51.100.7"));
        assert_eq!(l.client_ip(ip("::1"), &xff("[2001:db8::1]:443")), ip("2001:db8::1"));
        assert_eq!(l.client_ip(ip("10.0.0.5"), &xff("lixo, 10.0.0.3")), ip("10.0.0.3"), "para no salto inválido");
        assert_eq!(l.client_ip(ip("::ffff:10.0.0.5"), &xff("198.51.100.7")), ip("198.51.100.7"), "IPv4 mapeado");
        assert_eq!(l.client_ip(ip("192.168.3.4"), &xff("198.51.100.8")), ip("198.51.100.8"), "CIDR mapeado vira v4");
        assert_eq!(l.client_ip(None, &xff("1.1.1.1")), None);
    }

    #[test]
    fn the_forwarded_header_is_read_only_when_chosen() {
        let trusted = [Cidr::parse("10.0.0.0/8").unwrap(), Cidr::parse("2001:db8:ffff::/48").unwrap()];
        let headers = |pairs: &[(&str, &str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.append(HeaderName::from_bytes(k.as_bytes()).unwrap(), HeaderValue::from_str(v).unwrap());
            }
            h
        };
        let peer: IpAddr = "10.0.0.5".parse().unwrap();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let fwd = ForwardedHeader::Forwarded;
        let xff = ForwardedHeader::XForwardedFor;
        let both = headers(&[("x-forwarded-for", "198.51.100.7"), ("forwarded", "for=203.0.113.9")]);
        assert_eq!(forwarded_client(peer, &both, &trusted, xff), ip("198.51.100.7"), "o padrão ignora `Forwarded`");
        assert_eq!(forwarded_client(peer, &both, &trusted, fwd), ip("203.0.113.9"), "e o `forwarded` ignora o XFF");
        let chain =
            headers(&[("forwarded", "for=1.1.1.1, For=\"[2001:db8::7]:443\";proto=https, for=10.0.0.2;by=10.0.0.5")]);
        assert_eq!(forwarded_client(peer, &chain, &trusted, fwd), ip("2001:db8::7"), "da direita, com aspas e porta");
        let split = headers(&[("forwarded", "for=198.51.100.1"), ("forwarded", "proto=https;for=10.0.0.3")]);
        assert_eq!(forwarded_client(peer, &split, &trusted, fwd), ip("198.51.100.1"), "vários cabeçalhos");
        for hidden in ["for=_proxy1", "for=unknown", "proto=https"] {
            let h = headers(&[("forwarded", &format!("for=198.51.100.1, {hidden}, for=10.0.0.3"))]);
            assert_eq!(forwarded_client(peer, &h, &trusted, fwd), ip("10.0.0.3"), "{hidden} encerra a leitura");
        }
        let long = std::iter::repeat_n("for=10.0.0.9", 100).collect::<Vec<_>>().join(", ");
        let h = headers(&[("forwarded", &format!("for=198.51.100.1, {long}"))]);
        assert_eq!(forwarded_client(peer, &h, &trusted, fwd), ip("10.0.0.9"), "no máximo 64 saltos");
    }

    #[test]
    fn a_user_rule_is_checked_in_the_session_phase_only_for_a_logged_in_user() {
        let session = |user| Late { phase: Phase::Session, tenant: None, user };
        let mut by_user = RateLimitRule::new("por_usuario", "1/min");
        by_user.key = vec!["user".into()];
        let mut both = RateLimitRule::new("usuario_no_tenant", "1/min");
        both.key = vec!["tenant".into(), "user".into()];
        let l = limiter(vec![by_user, both], &[], 10);
        assert!(l.has_rules_in(Phase::Session) && l.has_rules_in(Phase::Tenant));
        let h = HeaderMap::new();
        // Na fase do limitador, nenhuma das duas.
        for _ in 0..3 {
            assert!(l.check(&Method::GET, "/", None, None, &h).is_ok());
        }
        assert!(l.check_phase(&Method::GET, "/", None, None, &h, session(Some("ana"))).is_ok());
        let denied = l.check_phase(&Method::GET, "/", None, None, &h, session(Some("ana"))).unwrap_err();
        assert_eq!(denied.rule, "por_usuario");
        assert!(l.check_phase(&Method::GET, "/", None, None, &h, session(Some("bia"))).is_ok(), "outra cota");
        for _ in 0..3 {
            assert!(l.check_phase(&Method::GET, "/", None, None, &h, session(None)).is_ok(), "sem login, sem regra");
        }
        // Com `tenant` e `user`, a regra é da fase do tenant e pede os dois.
        let in_tenant = |user| Late { phase: Phase::Tenant, tenant: Some(1), user };
        assert!(l.check_phase(&Method::GET, "/", None, None, &h, in_tenant(Some("ana"))).is_ok());
        let denied = l.check_phase(&Method::GET, "/", None, None, &h, in_tenant(Some("ana"))).unwrap_err();
        assert_eq!(denied.rule, "usuario_no_tenant");
        assert!(l.check_phase(&Method::GET, "/", None, None, &h, in_tenant(None)).is_ok());
        // O usuário entra só como hash: o subject pode ser um e-mail.
        let rule = &l.rules[0];
        let key = rule.key_for_in(None, "/", None, &h, session(Some("ana@exemplo.com")));
        assert_eq!(key.len(), 32);
        assert!(!key.contains("ana"));
    }

    #[test]
    fn a_tenant_rule_is_checked_only_in_the_tenant_phase_with_the_resolved_id() {
        let tenant = |id| Late { phase: Phase::Tenant, tenant: Some(id), user: None };
        let mut by_tenant = RateLimitRule::new("por_tenant", "1/min");
        by_tenant.key = vec!["tenant".into(), "ip".into()];
        let by_ip = RateLimitRule::new("por_ip", "2/min");
        let l = limiter(vec![by_tenant, by_ip], &[], 10);
        assert!(l.has_rules_in(Phase::Tenant) && !l.has_rules_in(Phase::Session));
        let h = HeaderMap::new();
        let ip = Some("203.0.113.1".parse().unwrap());
        // A fase do limitador ignora a regra com `tenant`; só a por IP conta.
        assert!(l.check(&Method::GET, "/", None, ip, &h).is_ok());
        assert!(l.check(&Method::GET, "/", None, ip, &h).is_ok());
        assert_eq!(l.check(&Method::GET, "/", None, ip, &h).unwrap_err().rule, "por_ip");
        // A fase do tenant confere só a regra com `tenant`, com o id na chave.
        assert!(l.check_phase(&Method::GET, "/", None, ip, &h, tenant(7)).is_ok());
        assert_eq!(l.check_phase(&Method::GET, "/", None, ip, &h, tenant(7)).unwrap_err().rule, "por_tenant");
        assert!(l.check_phase(&Method::GET, "/", None, ip, &h, tenant(8)).is_ok(), "outro tenant, outra cota");
        assert!(l.check_phase(&Method::GET, "/up", None, ip, &h, tenant(7)).is_ok(), "o health check é isento");
        let rule = Rule::from_config(&{
            let mut r = RateLimitRule::new("t", "1/min");
            r.key = vec!["tenant".into(), "path".into()];
            r
        })
        .unwrap();
        assert_eq!(rule.key_for_in(None, "/a", None, &h, tenant(42)), "42\u{1f}/a");
        assert_eq!(rule.key_for_in(None, "/a", None, &h, Late::LIMITER), "-\u{1f}/a");

        // Sem resolvedor de tenant, a regra nunca valeria: o boot recusa.
        assert_eq!(l.require_tenant_resolver(false).unwrap_err().code, "RORS-SEC-004");
        assert!(l.require_tenant_resolver(true).is_ok());
        let only_ip = limiter(vec![RateLimitRule::new("por_ip", "2/min")], &[], 10);
        assert!(!only_ip.has_rules_in(Phase::Tenant));
        assert!(only_ip.require_tenant_resolver(false).is_ok());
    }

    #[test]
    fn the_key_on_the_stack_is_the_same_and_a_longer_one_is_kept_whole() {
        let mut r = RateLimitRule::new("tenant", "1/min");
        r.key = vec!["ip".into(), "token".into(), "header:X-Tenant".into()];
        let rule = Rule::from_config(&r).unwrap();
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer segredo-do-cliente"));
        h.insert("x-tenant", HeaderValue::from_static("acme"));
        let mut inline = InlineStr::new();
        rule.write_key(&mut inline, Some("2001:db8:aaaa:bbbb::/64"), "/", None, &h).unwrap();
        assert_eq!(inline.as_str(), Some(rule.key_for(Some("2001:db8:aaaa:bbbb::/64"), "/", None, &h).as_str()));

        // Uma chave maior que o buffer vai inteira para a `String`: duas que só diferem no fim
        // são chaves diferentes, e a mesma repetida estoura a cota.
        r.key = vec!["header:X-Tenant".into()];
        let l = limiter(vec![r], &[], 10);
        let tenant = |end: &str| {
            let mut h = HeaderMap::new();
            h.insert("x-tenant", HeaderValue::from_str(&format!("{}{end}", "t".repeat(200))).unwrap());
            h
        };
        let mut overflow = InlineStr::new();
        assert!(l.rules[0].write_key(&mut overflow, None, "/", None, &tenant("a")).is_err(), "não cabe na pilha");
        assert!(l.check(&Method::GET, "/", None, None, &tenant("a")).is_ok());
        assert!(l.check(&Method::GET, "/", None, None, &tenant("b")).is_ok(), "outra chave");
        assert_eq!(l.check(&Method::GET, "/", None, None, &tenant("a")).unwrap_err().rule, "tenant");
    }

    #[test]
    fn query_values_enter_the_key_decoded_and_only_as_a_hash() {
        let mut r = RateLimitRule::new("reset", "1/min");
        r.key = vec!["query:email".into()];
        let rule = Rule::from_config(&r).unwrap();
        let h = HeaderMap::new();
        let key = rule.key_for(None, "/", Some("email=ana%40exemplo.com"), &h);
        assert!(!key.contains("ana") && !key.contains("exemplo"), "{key}");
        assert_eq!(key.len(), 32, "16 bytes do SHA-256 em hex");
        assert_eq!(
            rule.key_for(None, "/", Some("x=1&email=ana@exemplo.com"), &h),
            key,
            "a codificação não muda a chave"
        );
        assert_eq!(
            rule.key_for(None, "/", Some("email=ana+souza"), &h),
            rule.key_for(None, "/", Some("email=ana%20souza"), &h)
        );
        assert_ne!(rule.key_for(None, "/", Some("email=ana@exemplo.com&email=b"), &h), key, "todos os valores contam");
        assert_eq!(rule.key_for(None, "/", None, &h), "-");
        assert_eq!(rule.key_for(None, "/", Some("emailx=1"), &h), "-");
        for bad in ["query:", "query:e mail", "query:ação"] {
            r.key = vec![bad.into()];
            assert!(Rule::from_config(&r).is_err(), "{bad}");
        }
    }

    #[test]
    fn token_and_credential_headers_enter_the_key_only_as_a_hash() {
        let mut r = RateLimitRule::new("api", "1/min");
        r.key = vec!["token".into(), "header:Cookie".into(), "header:X-Tenant".into()];
        let rule = Rule::from_config(&r).unwrap();
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer segredo-do-cliente"));
        h.insert(header::COOKIE, HeaderValue::from_static("sessao=outro-segredo"));
        h.insert("x-tenant", HeaderValue::from_static("acme"));
        let key = rule.key_for(None, "/", None, &h);
        assert!(!key.contains("segredo"), "{key}");
        let parts: Vec<&str> = key.split('\u{1f}').collect();
        assert_eq!(parts.len(), 3);
        assert!(parts[0].len() == 32 && parts[0].bytes().all(|b| b.is_ascii_hexdigit()), "{key}");
        assert!(parts[1].len() == 32 && parts[0] != parts[1], "{key}");
        assert_eq!(parts[2], "acme", "cabeçalho comum entra como está");

        // O esquema ignora maiúsculas; outro esquema ou `Bearer` vazio contam como ausentes.
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("bearer segredo-do-cliente"));
        assert_eq!(rule.key_for(None, "/", None, &h), key);
        for other in ["Basic YWJj", "Bearer ", "Bearer"] {
            h.insert(header::AUTHORIZATION, HeaderValue::from_static(other));
            assert!(rule.key_for(None, "/", None, &h).starts_with("-\u{1f}"), "{other}");
        }
        h.remove(header::AUTHORIZATION);
        h.remove(header::COOKIE);
        assert_eq!(rule.key_for(None, "/", None, &h), "-\u{1f}-\u{1f}acme");
    }

    #[test]
    fn rules_match_by_path_segment_method_and_key() {
        let mut r = RateLimitRule::new("login", "5/min");
        r.path = "/session".into();
        r.methods = vec!["post".into()];
        r.key = vec!["ip".into(), "header:X-Client".into()];
        let l = limiter(vec![r], &[], 10);
        let rule = &l.rules[0];
        assert!(rule.matches(&Method::POST, "/session") && rule.matches(&Method::POST, "/session/new"));
        assert!(!rule.matches(&Method::GET, "/session") && !rule.matches(&Method::POST, "/sessions"));
        let mut h = HeaderMap::new();
        assert_eq!(
            rule.key_for(Some("1.2.3.4"), "/session", None, &h),
            "1.2.3.4\u{1f}-",
            "sem o cabeçalho a regra vale"
        );
        h.insert("x-client", HeaderValue::from_static("abc"));
        assert_eq!(rule.key_for(None, "/session", None, &h), "desconhecido\u{1f}abc");

        let mut get = RateLimitRule::new("leitura", "1/min");
        get.methods = vec!["GET".into()];
        let l = limiter(vec![get], &[], 10);
        assert!(l.rules[0].matches(&Method::HEAD, "/x"), "GET cobre HEAD");
    }

    #[test]
    fn invalid_rules_are_refused() {
        let bad = |f: fn(&mut RateLimitRule)| {
            let mut r = RateLimitRule::new("r", "10/min");
            f(&mut r);
            let mut cfg = RateLimitSection::default();
            cfg.rules = vec![r];
            RateLimiter::from_config(&cfg, LimiterEnv::default()).unwrap_err().code
        };
        assert_eq!(bad(|r| r.limit = "10/semana".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.limit = "0/s".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.path = "api".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.path = "/caf%C3%A9".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.path = "/café".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.key = vec!["cookie".into()]), "RORS-SEC-004");
        assert_eq!(bad(|r| r.key = vec![]), "RORS-SEC-004");
        assert_eq!(bad(|r| r.methods = vec!["GE T".into()]), "RORS-SEC-004");
        assert_eq!(bad(|r| r.name = String::new()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.name = "com \"aspas\"".into()), "RORS-SEC-004");
        assert_eq!(bad(|r| r.penalty = "linear".into()), "RORS-SEC-004");
        let section = |f: fn(&mut RateLimitSection)| {
            let mut cfg = RateLimitSection::default();
            f(&mut cfg);
            RateLimiter::from_config(&cfg, LimiterEnv::default())
        };
        assert!(section(|c| c.rules = vec![RateLimitRule::new("a", "1/s"), RateLimitRule::new("a", "2/s")]).is_err());
        assert!(section(|c| c.trusted_proxies = vec!["10.0.0.0/33".into()]).is_err());
        assert!(section(|c| c.trusted_proxies = vec!["0.0.0.0/0".into()]).is_err(), "confiar em todos");
        assert!(section(|c| c.trusted_proxies = vec!["::/0".into()]).is_err());
        assert!(section(|c| c.ipv6_prefix = 16).is_err());
        assert!(section(|c| c.enabled = false).unwrap().is_none());
    }

    #[test]
    fn denial_carries_retry_after_and_ratelimit_headers() {
        let d = Denied {
            rule: "login".into(),
            retry_after: Duration::from_millis(1500),
            quota: 5,
            window: Duration::from_secs(60),
        };
        let res = d.into_response();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(res.headers()["retry-after"], "2");
        assert_eq!(res.headers()["ratelimit-policy"], "\"login\";q=5;w=60");
        assert_eq!(res.headers()["ratelimit"], "\"login\";r=0;t=2");
    }
}
