//! I18n do Rust on Rails (ADR 0026): mensagens do [Project Fluent](https://projectfluent.org)
//! por idioma, embutidas no binário.
//!
//! - Os arquivos ficam em `config/locales/<idioma>/*.ftl` e entram no binário com
//!   `.i18n(rors::locales!())`, que confere a sintaxe na compilação.
//! - `t!(locale, "catalog-product-created", name = &product.name)` falha na compilação se a chave
//!   faltar em algum idioma ou se os argumentos não forem os que a mensagem usa.
//! - O extrator [`Locale`] escolhe o idioma pelo `Accept-Language`; fora de uma requisição (jobs,
//!   e-mails), use `ctx.i18n().locale("en")`.

use std::fmt;
use std::sync::Arc;

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use rors_core::{Config, Ctx, Services};
use rors_web::Session;
use unic_langid::LanguageIdentifier;

/// Pasta dos arquivos `.ftl`, relativa à raiz do projeto (convenção fixa: o `t!` a lê na
/// compilação).
pub const LOCALES_DIR: &str = "config/locales";

/// Maior `Accept-Language` considerado, em bytes; o resto é ignorado.
const MAX_ACCEPT_LANGUAGE: usize = 512;

/// Mais idiomas considerados num `Accept-Language`.
const MAX_LANGUAGE_RANGES: usize = 16;

/// Maior identificador de idioma aceito em `?locale=` ou na sessão, em bytes.
const MAX_LOCALE_TAG: usize = 35;

/// Mais pares `chave=valor` da query examinados atrás de `?locale=`.
const MAX_QUERY_PAIRS: usize = 32;

/// Padrão de `i18n.query_param` e `i18n.session_key`.
const DEFAULT_SELECTOR: &str = "locale";

/// Um arquivo `.ftl` embutido por `rors::locales!()`.
#[derive(Debug, Clone, Copy)]
pub struct LocaleFile {
    /// Nome da pasta do idioma (`pt-BR`).
    pub locale: &'static str,
    /// Caminho relativo à raiz do projeto, para as mensagens de erro.
    pub path: &'static str,
    pub source: &'static str,
}

/// Erros do I18n no boot.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum I18nError {
    /// Configuração ou idiomas inválidos (`RORS-I18N-001`).
    #[error("[RORS-I18N-001] {0}")]
    Config(String),
    /// Arquivo `.ftl` inválido ou mensagem repetida no mesmo idioma (`RORS-I18N-002`).
    #[error("[RORS-I18N-002] {0}")]
    Resource(String),
}

/// Valor de um argumento de mensagem: texto ou número (o número escolhe a forma do plural).
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Text(String),
    Number(f64),
}

impl From<&str> for Arg {
    fn from(value: &str) -> Self {
        Arg::Text(value.to_owned())
    }
}

impl From<String> for Arg {
    fn from(value: String) -> Self {
        Arg::Text(value)
    }
}

impl From<&String> for Arg {
    fn from(value: &String) -> Self {
        Arg::Text(value.clone())
    }
}

macro_rules! number_args {
    ($($t:ty),*) => {$(
        impl From<$t> for Arg {
            fn from(value: $t) -> Self {
                Arg::Number(f64::from(value))
            }
        }
    )*};
}
number_args!(i8, i16, i32, u8, u16, u32, f32, f64);

macro_rules! wide_number_args {
    ($($t:ty),*) => {$(
        impl From<$t> for Arg {
            /// Acima de 2^53, o valor perde precisão (o Fluent formata números como `f64`).
            #[expect(clippy::cast_precision_loss, reason = "documentado: o Fluent usa f64")]
            fn from(value: $t) -> Self {
                Arg::Number(value as f64)
            }
        }
    )*};
}
wide_number_args!(i64, u64, isize, usize);

/// Um idioma carregado.
struct Language {
    tag: String,
    id: LanguageIdentifier,
    bundle: FluentBundle<FluentResource>,
}

/// As mensagens de todos os idiomas, montadas no boot. Use pelo [`Locale`] ou por
/// `ctx.i18n()`.
pub struct I18n {
    languages: Vec<Language>,
    default: usize,
    /// `i18n.query_param`; `None` desliga.
    query_param: Option<String>,
    /// `i18n.session_key`; `None` desliga.
    session_key: Option<String>,
}

impl fmt::Debug for I18n {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("I18n")
            .field("locales", &self.languages.iter().map(|l| l.tag.as_str()).collect::<Vec<_>>())
            .field("default", &self.languages.get(self.default).map(|l| l.tag.as_str()))
            .finish()
    }
}

impl I18n {
    /// Monta os idiomas a partir dos arquivos embutidos.
    ///
    /// # Errors
    ///
    /// `RORS-I18N-001` sem arquivos, com pasta de idioma inválida ou se `default_locale` não
    /// estiver entre os idiomas; `RORS-I18N-002` com arquivo inválido ou mensagem repetida.
    pub fn new(files: &[LocaleFile], default_locale: &str) -> Result<Self, I18nError> {
        if files.is_empty() {
            return Err(I18nError::Config(format!(
                "nenhum arquivo `.ftl` em {LOCALES_DIR}/<idioma>/: crie, por exemplo, {LOCALES_DIR}/{default_locale}/app.ftl"
            )));
        }
        let mut languages: Vec<Language> = Vec::new();
        for file in files {
            let id: LanguageIdentifier = file.locale.parse().map_err(|_| {
                I18nError::Config(format!(
                    "a pasta `{LOCALES_DIR}/{}` não é um identificador de idioma (use `pt-BR`, `en`, `es`…)",
                    file.locale
                ))
            })?;
            let index = match languages.iter().position(|l| l.id == id) {
                Some(i) => i,
                None => {
                    let mut bundle = FluentBundle::new_concurrent(vec![id.clone()]);
                    // Sem marcas de isolamento Unicode em volta dos argumentos: o texto vai para
                    // JSON e HTML, onde elas aparecem como caracteres invisíveis.
                    bundle.set_use_isolating(false);
                    // `NUMBER($n, type: "ordinal")` e opções de formatação de número.
                    bundle.add_builtins().map_err(|e| I18nError::Config(format!("funções do Fluent: {e}")))?;
                    languages.push(Language { tag: id.to_string(), id, bundle });
                    languages.len() - 1
                }
            };
            let resource = FluentResource::try_new(file.source.to_owned()).map_err(|(_, errors)| {
                I18nError::Resource(format!("{} tem {} erro(s) de sintaxe Fluent", file.path, errors.len()))
            })?;
            let Some(language) = languages.get_mut(index) else {
                continue;
            };
            language.bundle.add_resource(resource).map_err(|errors| {
                I18nError::Resource(format!(
                    "{}: {} mensagem(ns) já definida(s) em outro arquivo de `{}`",
                    file.path,
                    errors.len(),
                    file.locale
                ))
            })?;
        }
        let wanted: LanguageIdentifier = default_locale.parse().map_err(|_| {
            I18nError::Config(format!("`i18n.default_locale` ({default_locale:?}) não é um identificador de idioma"))
        })?;
        let default = languages.iter().position(|l| l.id == wanted).ok_or_else(|| {
            I18nError::Config(format!(
                "`i18n.default_locale` é `{default_locale}`, mas não há {LOCALES_DIR}/{default_locale}/; idiomas encontrados: {}",
                languages.iter().map(|l| l.tag.as_str()).collect::<Vec<_>>().join(", ")
            ))
        })?;
        Ok(Self {
            languages,
            default,
            query_param: Some(DEFAULT_SELECTOR.to_owned()),
            session_key: Some(DEFAULT_SELECTOR.to_owned()),
        })
    }

    /// Monta pelo `i18n.default_locale` da configuração.
    ///
    /// # Errors
    ///
    /// Os de [`I18n::new`].
    pub fn from_config(config: &Config, files: &[LocaleFile]) -> Result<Self, I18nError> {
        let section = &config.framework().i18n;
        let mut i18n = Self::new(files, &section.default_locale)?;
        i18n.query_param = selector("i18n.query_param", &section.query_param)?;
        i18n.session_key = selector("i18n.session_key", &section.session_key)?;
        Ok(i18n)
    }

    /// Idiomas carregados (`["en", "pt-BR"]`, na ordem dos arquivos).
    pub fn locales(&self) -> Vec<&str> {
        self.languages.iter().map(|l| l.tag.as_str()).collect()
    }

    /// O idioma padrão (`i18n.default_locale`).
    pub fn default_locale(self: &Arc<Self>) -> Locale {
        Locale { i18n: Arc::clone(self), index: self.default }
    }

    /// O idioma `tag` (`"en"`, `"pt-br"`), ou o do mesmo idioma sem região (`"pt"` acha
    /// `"pt-BR"`), ou o padrão. Para jobs e e-mails, com a preferência guardada do usuário.
    pub fn locale(self: &Arc<Self>, tag: &str) -> Locale {
        let index = self.find(tag).unwrap_or(self.default);
        Locale { i18n: Arc::clone(self), index }
    }

    /// O idioma pelo cabeçalho `Accept-Language` (`pt-BR,pt;q=0.9,en;q=0.8`), na ordem de
    /// preferência; sem nenhum disponível, o padrão.
    pub fn negotiate(self: &Arc<Self>, accept_language: &str) -> Locale {
        let end = (0..=MAX_ACCEPT_LANGUAGE.min(accept_language.len()))
            .rev()
            .find(|&i| accept_language.is_char_boundary(i))
            .unwrap_or(0);
        let header = accept_language.get(..end).unwrap_or_default();
        let mut ranges: Vec<(&str, f32)> = header
            .split(',')
            .take(MAX_LANGUAGE_RANGES)
            .filter_map(|part| {
                let mut pieces = part.split(';');
                let tag = pieces.next()?.trim();
                let q = pieces
                    .find_map(|p| p.trim().strip_prefix("q="))
                    .map_or(Some(1.0), |q| q.trim().parse::<f32>().ok().filter(|q| (0.0..=1.0).contains(q)))?;
                (!tag.is_empty() && tag != "*" && q > 0.0).then_some((tag, q))
            })
            .collect();
        // Estável: com o mesmo `q`, vale a ordem do cabeçalho.
        ranges.sort_by(|a, b| b.1.total_cmp(&a.1));
        let index = ranges.iter().find_map(|(tag, _)| self.find(tag)).unwrap_or(self.default);
        Locale { i18n: Arc::clone(self), index }
    }

    /// O idioma da requisição: `?locale=`, depois a preferência guardada na sessão, depois o
    /// `Accept-Language`, depois o padrão. Valores que não são idiomas carregados são ignorados.
    fn select(self: &Arc<Self>, query: Option<&str>, session: Option<&Session>, accept_language: &str) -> Locale {
        let from_query = self
            .query_param
            .as_deref()
            .zip(query)
            .and_then(|(name, query)| query_value(query, name))
            .and_then(|tag| self.find_bounded(tag));
        let from_session = || {
            let key = self.session_key.as_deref()?;
            let tag = session?.get::<String>(key)?;
            self.find_bounded(&tag)
        };
        match from_query.or_else(from_session) {
            Some(index) => Locale { i18n: Arc::clone(self), index },
            None => self.negotiate(accept_language),
        }
    }

    /// Como [`I18n::find`], só para valores curtos (um identificador de idioma tem bem menos de
    /// [`MAX_LOCALE_TAG`] bytes): entrada externa não chega ao parser sem limite.
    fn find_bounded(&self, tag: &str) -> Option<usize> {
        (!tag.is_empty() && tag.len() <= MAX_LOCALE_TAG).then(|| self.find(tag)).flatten()
    }

    fn find(&self, tag: &str) -> Option<usize> {
        let id: LanguageIdentifier = tag.parse().ok()?;
        self.languages
            .iter()
            .position(|l| l.id == id)
            .or_else(|| self.languages.iter().position(|l| l.id.language == id.language))
    }

    fn format(&self, index: usize, key: &str, args: &[(&str, Arg)]) -> Option<String> {
        let language = self.languages.get(index)?;
        let (language, message) = match language.bundle.get_message(key) {
            Some(message) => (language, message),
            None => {
                let fallback = self.languages.get(self.default)?;
                (fallback, fallback.bundle.get_message(key)?)
            }
        };
        let pattern = message.value()?;
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            let value = match value {
                Arg::Text(text) => FluentValue::from(without_bidi_controls(text)),
                Arg::Number(n) => FluentValue::from(*n),
            };
            fluent_args.set(*name, value);
        }
        let mut errors = Vec::new();
        let text = language.bundle.format_pattern(pattern, Some(&fluent_args), &mut errors).into_owned();
        if !errors.is_empty() {
            tracing::warn!(target: "rors.i18n", key, locale = %language.tag, errors = errors.len(), "mensagem formatada com erros");
        }
        Some(text)
    }
}

/// Nome do parâmetro de query e da chave da sessão: vazio desliga; senão de 1 a 32 caracteres
/// `[A-Za-z0-9_.-]`, para caber sem escape numa URL.
fn selector(key: &str, value: &str) -> Result<Option<String>, I18nError> {
    if value.is_empty() {
        return Ok(None);
    }
    let valid =
        value.len() <= 32 && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
    if !valid {
        return Err(I18nError::Config(format!(
            "`{key}` ({value:?}) precisa ter de 1 a 32 caracteres entre letras, dígitos, `_`, `.` e `-` (vazio desliga)"
        )));
    }
    Ok(Some(value.to_owned()))
}

/// O valor do primeiro `name=` da query, sem decodificar: um identificador de idioma não
/// precisa de escape, e um valor com `%` não é um idioma.
fn query_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').take(MAX_QUERY_PAIRS).find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

/// Controles bidirecionais explícitos (U+202A–U+202E, U+2066–U+2069, U+200E, U+200F, U+061C).
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
}

/// Sem as marcas de isolamento do Fluent, um controle bidi num argumento ("Ana\u{202E}")
/// inverteria o resto da frase traduzida; por isso os argumentos de texto chegam sem eles.
fn without_bidi_controls(text: &str) -> String {
    if text.chars().any(is_bidi_control) {
        text.chars().filter(|c| !is_bidi_control(*c)).collect()
    } else {
        text.to_owned()
    }
}

/// O idioma de uma requisição ou escolhido com `ctx.i18n().locale(..)`. Formate mensagens com
/// `t!(locale, "chave", arg = valor)`.
///
/// Como extrator, segue a ordem: `?locale=en` (`i18n.query_param`), a preferência gravada na
/// sessão por [`Locale::remember`] (`i18n.session_key`), o `Accept-Language` e, por fim,
/// `i18n.default_locale`. Um valor que não é um idioma carregado passa para o próximo.
#[derive(Clone)]
pub struct Locale {
    i18n: Arc<I18n>,
    index: usize,
}

impl fmt::Debug for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Locale").field(&self.as_str()).finish()
    }
}

impl Locale {
    /// O identificador do idioma (`"pt-BR"`).
    pub fn as_str(&self) -> &str {
        self.i18n.languages.get(self.index).map_or("", |l| l.tag.as_str())
    }

    /// Mensagem `key` sem conferência na compilação (chave vinda de dados). `None` se a chave
    /// não existir neste idioma nem no padrão. Prefira `t!`.
    ///
    /// Não use uma chave vinda da requisição sem uma lista de chaves permitidas: qualquer
    /// mensagem do catálogo poderia ser escolhida. O texto não é escapado para HTML.
    pub fn text(&self, key: &str, args: &[(&str, Arg)]) -> Option<String> {
        self.i18n.format(self.index, key, args)
    }

    /// Guarda este idioma na sessão como a preferência do usuário: as próximas requisições dele
    /// usam este idioma, salvo `?locale=`. Para uma escolha vinda do usuário, use
    /// `ctx.i18n().locale(tag)`: só idiomas carregados chegam aqui.
    ///
    /// ```ignore
    /// #[action(POST "/idioma", skip_authz = "preferência da própria sessão")]
    /// async fn choose(ctx: Ctx, session: Session, Json(form): Json<LocaleForm>) -> Result<StatusCode> {
    ///     ctx.i18n().locale(&form.locale).remember(&session)?;
    ///     Ok(StatusCode::NO_CONTENT)
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// `RORS-I18N-005` com `i18n.session_key` vazio (a preferência foi desligada); os de
    /// [`Session::insert`].
    pub fn remember(&self, session: &Session) -> Result<(), rors_web::AppError> {
        let key = self.i18n.session_key.as_deref().ok_or_else(|| {
            rors_web::AppError::internal(
                "[RORS-I18N-005] a preferência de idioma na sessão está desligada: defina `i18n.session_key` (padrão `locale`)",
            )
            .with_code("RORS-I18N-005")
        })?;
        session.insert(key, self.as_str())
    }

    /// Usado pelo `t!`, que já conferiu a chave e os argumentos na compilação. Se o binário e os
    /// arquivos divergirem, devolve a própria chave.
    #[doc(hidden)]
    pub fn __t(&self, key: &str, args: &[(&str, Arg)]) -> String {
        self.text(key, args).unwrap_or_else(|| key.to_owned())
    }
}

impl axum::extract::FromRequestParts<Ctx> for Locale {
    type Rejection = rors_web::AppError;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, ctx: &Ctx) -> Result<Self, Self::Rejection> {
        let i18n =
            ctx.try_get::<I18n>().ok_or_else(|| rors_web::AppError::internal(MISSING).with_code("RORS-I18N-003"))?;
        let header =
            parts.headers.get(axum::http::header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).unwrap_or_default();
        // A resposta depende do cabeçalho; a sessão já põe `Vary: Cookie`, e a query faz parte da URL.
        let session = parts.extensions.get::<Session>();
        if let Some(session) = session {
            session.vary_on(axum::http::header::ACCEPT_LANGUAGE);
        }
        Ok(i18n.select(parts.uri.query(), session, header))
    }
}

/// O `i18n.ts` dos arquivos embutidos, para o `rors contracts` (porta [`rors_core::I18nTypeScript`]).
struct TypeScriptExport {
    files: &'static [LocaleFile],
    default_locale: String,
}

impl rors_core::I18nTypeScript for TypeScriptExport {
    fn i18n_ts(&self) -> Result<String, String> {
        let files: Vec<rors_contract::FtlSource<'_>> = self
            .files
            .iter()
            .map(|f| rors_contract::FtlSource { locale: f.locale, path: f.path, source: f.source })
            .collect();
        rors_contract::i18n_ts(&files, &self.default_locale)
    }
}

pub(crate) const MISSING: &str =
    "[RORS-I18N-003] o I18n não foi registrado: chame `.i18n(rors::locales!())` em `App::builder()`";

/// Gancho de boot: monta o [`I18n`] com os arquivos embutidos e o registra como serviço.
///
/// # Errors
///
/// Os de [`I18n::from_config`]; o boot falha.
pub fn install(files: &'static [LocaleFile]) -> impl FnOnce(&Config, &mut Services) -> Result<(), I18nError> {
    move |config, services| {
        services.insert(Arc::new(I18n::from_config(config, files)?));
        let default_locale = config.framework().i18n.default_locale.clone();
        services.insert::<dyn rors_core::I18nTypeScript>(Arc::new(TypeScriptExport { files, default_locale }));
        Ok(())
    }
}

/// Acesso ao I18n a partir do contexto: `ctx.i18n()`.
pub trait CtxI18nExt {
    /// O [`I18n`] registrado por `.i18n(..)` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.i18n(rors::locales!())` (`RORS-I18N-003`).
    fn i18n(&self) -> Arc<I18n>;
}

impl CtxI18nExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn i18n(&self) -> Arc<I18n> {
        self.try_get::<I18n>().unwrap_or_else(|| panic!("{MISSING}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PT: &str = "home-greeting = Olá, { $name }!\nitems = { $count ->\n    [one] { $count } item\n   *[other] { $count } itens\n}\nonly-pt = só em português\n";
    const EN: &str = "home-greeting = Hello, { $name }!\nrank = { NUMBER($n, type: \"ordinal\") ->\n    [one] { $n }st\n    [two] { $n }nd\n   *[other] { $n }th\n}\nitems = { $count ->\n    [one] { $count } item\n   *[other] { $count } items\n}\n";

    fn files() -> Vec<LocaleFile> {
        vec![
            LocaleFile { locale: "pt-BR", path: "config/locales/pt-BR/app.ftl", source: PT },
            LocaleFile { locale: "en", path: "config/locales/en/app.ftl", source: EN },
        ]
    }

    fn i18n() -> Arc<I18n> {
        Arc::new(I18n::new(&files(), "pt-BR").unwrap())
    }

    #[test]
    fn formats_with_arguments_and_plurals() {
        let i18n = i18n();
        let pt = i18n.default_locale();
        assert_eq!(pt.__t("home-greeting", &[("name", "Ana".into())]), "Olá, Ana!");
        assert_eq!(pt.__t("items", &[("count", 1.into())]), "1 item");
        assert_eq!(pt.__t("items", &[("count", 3_u64.into())]), "3 itens");
        let en = i18n.locale("en");
        assert_eq!(en.__t("items", &[("count", 2.into())]), "2 items");
        assert_eq!(en.__t("rank", &[("n", 22.into())]), "22nd", "NUMBER ordinal");
        let spoof = pt.__t("home-greeting", &[("name", "Ana\u{202E}\u{2066}!".into())]);
        assert_eq!(spoof, "Olá, Ana!!", "controles bidi removidos dos argumentos");
    }

    #[test]
    fn the_query_wins_over_the_header_and_bad_values_are_ignored() {
        let i18n = i18n();
        let pick = |query: &str, header: &str| i18n.select(Some(query), None, header).as_str().to_owned();
        assert_eq!(pick("page=2&locale=en", "pt-BR"), "en");
        assert_eq!(pick("locale=pt", "en"), "pt-BR", "mesmo idioma sem região");
        assert_eq!(pick("locale=de", "en"), "en", "idioma não carregado: segue para o cabeçalho");
        assert_eq!(pick("locale=en%2D", "en"), "en");
        assert_eq!(pick("locale=", ""), "pt-BR");
        assert_eq!(pick(&format!("locale=en{}", "-x".repeat(40)), "pt-BR"), "pt-BR", "valor longo é ignorado");
        let far = format!("{}locale=en", "a=1&".repeat(40));
        assert_eq!(pick(&far, "pt-BR"), "pt-BR", "só os primeiros pares da query");
        assert_eq!(pick("lang=en", "pt-BR"), "pt-BR", "outro parâmetro");
    }

    #[test]
    fn selector_names_are_checked_and_empty_turns_them_off() {
        assert_eq!(selector("i18n.query_param", "").unwrap(), None);
        assert_eq!(selector("i18n.query_param", "lang").unwrap().as_deref(), Some("lang"));
        for bad in ["a b", "lang&x", "ç", &"x".repeat(33)] {
            let e = selector("i18n.query_param", bad).unwrap_err().to_string();
            assert!(e.contains("RORS-I18N-001") && e.contains("i18n.query_param"), "{bad}: {e}");
        }
    }

    #[test]
    fn missing_keys_fall_back_to_the_default_locale() {
        let i18n = i18n();
        assert_eq!(i18n.locale("en").__t("only-pt", &[]), "só em português");
        assert_eq!(i18n.locale("en").text("nope", &[]), None);
        assert_eq!(i18n.locale("en").__t("nope", &[]), "nope");
    }

    #[test]
    fn negotiates_accept_language_by_quality_and_language() {
        let i18n = i18n();
        assert_eq!(i18n.negotiate("en-US,en;q=0.9").as_str(), "en");
        assert_eq!(i18n.negotiate("fr;q=1, en;q=0.5, pt;q=0.8").as_str(), "pt-BR");
        assert_eq!(i18n.negotiate("pt-PT").as_str(), "pt-BR", "mesmo idioma, outra região");
        assert_eq!(i18n.negotiate("de, *;q=0.1").as_str(), "pt-BR", "sem idioma disponível: o padrão");
        assert_eq!(i18n.negotiate("").as_str(), "pt-BR");
        assert_eq!(i18n.negotiate("en;q=0, pt-BR;q=0.1").as_str(), "pt-BR", "q=0 recusa");
        assert_eq!(i18n.negotiate("en;q=abc").as_str(), "pt-BR");
        assert_eq!(i18n.negotiate(&format!("{}en", "x,".repeat(400))).as_str(), "pt-BR", "cabeçalho limitado");
        assert_eq!(i18n.locale("PT-br").as_str(), "pt-BR");
        let multibyte = format!("{}en", "é".repeat(300));
        assert_eq!(i18n.negotiate(&multibyte).as_str(), "pt-BR", "corte fora da fronteira de caractere");
    }

    #[test]
    fn boot_errors_have_codes() {
        let err = I18n::new(&files(), "es").unwrap_err().to_string();
        assert!(err.contains("RORS-I18N-001") && err.contains("pt-BR"), "{err}");
        let err = I18n::new(&[], "pt-BR").unwrap_err().to_string();
        assert!(err.contains("RORS-I18N-001"), "{err}");
        let bad = [LocaleFile { locale: "pt-BR", path: "x.ftl", source: "= sem chave" }];
        assert!(I18n::new(&bad, "pt-BR").unwrap_err().to_string().contains("RORS-I18N-002"));
        let dup = [
            LocaleFile { locale: "pt-BR", path: "a.ftl", source: "k = a\n" },
            LocaleFile { locale: "pt-BR", path: "b.ftl", source: "k = b\n" },
        ];
        let err = I18n::new(&dup, "pt-BR").unwrap_err().to_string();
        assert!(err.contains("RORS-I18N-002") && err.contains("b.ftl"), "{err}");
        let invalid = [LocaleFile { locale: "não_idioma!", path: "x.ftl", source: "k = a\n" }];
        assert!(I18n::new(&invalid, "pt-BR").unwrap_err().to_string().contains("RORS-I18N-001"));
    }
}
