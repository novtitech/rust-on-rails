//! Campos da linha de comando (`name:string:uniq`), nomes por convenção e carimbos de
//! migration.

use anyhow::{Result, bail};
use heck::{ToSnakeCase, ToUpperCamelCase};

/// Tipo de um campo, com o tipo Rust e o método da DSL de migration correspondentes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    String,
    Text,
    Integer,
    BigInt,
    Float,
    Boolean,
    Date,
    DateTime,
    Binary,
    /// Um valor JSON qualquer: `rors::record::Json<serde_json::Value>`, em `JSONB` no PostgreSQL
    /// e `TEXT` no SQLite (ADR 0359).
    Json,
    /// `rors::record::Uuid`: `UUID` no PostgreSQL e 16 bytes no SQLite (ADR 0417, ADR 0418).
    Uuid,
    /// Um arquivo do `rors-storage`: a coluna `<nome>_key` guarda a `StorageKey` em texto, com
    /// até 512 bytes, conferida no changeset (ADR 0437) e presa a `prefix/` (`<tabela>/<campo>`,
    /// preenchido por `name_attachments`, ADR 0439). `accept` são os tipos aceitos
    /// (`attachment{png,jpeg}`, ADR 0458), conferidos pelo conteúdo no upload; vazio aceita tudo.
    Attachment {
        prefix: String,
        accept: Vec<FileType>,
    },
    /// Chave estrangeira para o Record `target` (tabela `table`).
    References {
        target: String,
        table: String,
    },
    /// `enum{draft,published}`: enum Rust `type_name` com `#[derive(DbEnum)]`, gravado como texto
    /// (ADR 0076). O nome é o do campo até [`name_enums`] o prefixar com o Record.
    Enum {
        type_name: String,
        values: Vec<String>,
    },
}

/// Tamanho da coluna de um `attachment`: o `MAX_KEY_BYTES` da `StorageKey`.
pub const MAX_ATTACHMENT_KEY: u32 = 512;

/// Um tipo de arquivo que `attachment{…}` aceita, com o que o código gerado precisa dele. A CLI
/// não depende do `rors-storage`; um teste confere esta tabela com `rors::storage::FileKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileType {
    /// O nome na linha de comando (`jpeg`; `jpg` também vale).
    pub name: &'static str,
    /// A variante de `FileKind` (`Jpeg`).
    pub variant: &'static str,
    /// A extensão da chave gravada (`jpg`).
    pub extension: &'static str,
    /// O media type, para o `accept` do campo de arquivo (`image/jpeg`).
    pub media_type: &'static str,
    /// O nome nas mensagens (`JPEG`).
    pub label: &'static str,
    /// Um arquivo fictício deste tipo, para os testes gerados.
    pub sample: &'static [u8],
}

/// Os tipos que o `rors-storage` reconhece pelos primeiros bytes (ADR 0456), na ordem de `FileKind::ALL`.
pub const FILE_TYPES: &[FileType] = &[
    FileType {
        name: "pdf",
        variant: "Pdf",
        extension: "pdf",
        media_type: "application/pdf",
        label: "PDF",
        sample: b"%PDF-1.7 ficticio",
    },
    FileType {
        name: "png",
        variant: "Png",
        extension: "png",
        media_type: "image/png",
        label: "PNG",
        sample: b"\x89PNG\r\n\x1a\n ficticio",
    },
    FileType {
        name: "jpeg",
        variant: "Jpeg",
        extension: "jpg",
        media_type: "image/jpeg",
        label: "JPEG",
        sample: b"\xff\xd8\xff\xe0 ficticio",
    },
    FileType {
        name: "gif",
        variant: "Gif",
        extension: "gif",
        media_type: "image/gif",
        label: "GIF",
        sample: b"GIF89a ficticio",
    },
    FileType {
        name: "webp",
        variant: "Webp",
        extension: "webp",
        media_type: "image/webp",
        label: "WebP",
        sample: b"RIFF\0\0\0\0WEBP ficticio",
    },
    FileType {
        name: "zip",
        variant: "Zip",
        extension: "zip",
        media_type: "application/zip",
        label: "ZIP",
        sample: b"PK\x03\x04 ficticio",
    },
];

/// Mais valores num `enum{…}`.
const MAX_ENUM_VALUES: usize = 64;

/// Tipos aceitos, na ordem mostrada nas mensagens.
const KINDS: &str = "string, text, integer, bigint, float, boolean, date, datetime, binary, json, uuid, attachment, \
     attachment{png,jpeg}, references, enum{a,b}";

/// Tipos previstos no docs/07 que ainda não existem, com a alternativa de hoje.
const PLANNED_KINDS: &[(&str, &str)] = &[
    ("decimal", "use `integer` com centavos (`price_cents:integer`)"),
    ("money", "use `integer` com centavos (`price_cents:integer`)"),
];

/// Nomes de associação reservados pelo `#[derive(Record)]` (ADR 0006).
const RESERVED_ASSOCIATIONS: &[&str] = &[
    "find",
    "query",
    "find_by",
    "all",
    "page",
    "count",
    "create",
    "update",
    "delete",
    "id",
    "reload",
    "exists",
    "preload",
    "record",
    "loaded",
    "into_parts",
];

/// Palavras reservadas do Rust (edição 2024).
pub(crate) const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "abstract", "become",
    "box", "do", "final", "macro", "override", "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// Nomes que o código gerado já usa (prelude do `rors`, variáveis das actions): um Record não
/// pode se chamar assim.
const RESERVED_RECORDS: &[&str] = &[
    "Record",
    "Changeset",
    "Id",
    "Migration",
    "Paginated",
    "QueryOf",
    "Timestamp",
    "Date",
    "Ctx",
    "Json",
    "Path",
    "Query",
    "App",
    "AppError",
    "Result",
    "Validation",
    "StatusCode",
    "Html",
    "Redirect",
    "Arc",
    "Db",
    "Form",
    "Params",
    "Page",
    "Option",
    "String",
    "Vec",
    "Box",
    "Self",
    "TestApp",
    "DatabaseAdmin",
    "Value",
];

/// Nome que sugere segredo (senha, token, chave): não pode ir para uma resposta JSON.
fn looks_secret(name: &str) -> bool {
    let parts: Vec<&str> = name.split('_').collect();
    ["password", "passwd", "secret", "token", "digest", "salt", "otp", "pin"].iter().any(|w| parts.contains(w))
        || name.contains("api_key")
        || name.contains("private_key")
}

/// Palavra reservada do Rust?
pub fn is_keyword(name: &str) -> bool {
    RUST_KEYWORDS.contains(&name)
}

/// Um campo: `name:string:uniq` vira `Field { name: "name", kind: String, unique: true, .. }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub nullable: bool,
    pub unique: bool,
    pub index: bool,
    /// Valor padrão da coluna (`:default=0`), já conferido para o tipo.
    pub default: Option<DefaultLit>,
    /// Máximo de caracteres de um `string` (`name:string:120`); sem ele, 255.
    pub limit: Option<u32>,
}

/// UUID de exemplo dos testes gerados (fictício, versão 7).
pub const SAMPLE_UUID: &str = "0190b3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b";

/// Tamanho padrão de um `string` (`VARCHAR(255)`).
pub const STRING_LIMIT: u32 = 255;

/// Maior limite aceito num `string:N` (o maior `VARCHAR` do PostgreSQL); acima, use `text`.
const MAX_STRING_LIMIT: u32 = 10_485_760;

/// Valor padrão de uma coluna, como literal Rust conferido para o tipo do campo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultLit {
    /// `integer`: o literal cabe em `i32`.
    Integer(i64),
    /// `bigint`.
    BigInt(i64),
    /// `float`: o texto de um `f64` finito.
    Float(String),
    Boolean(bool),
    /// `string` e `text`.
    Text(String),
}

impl DefaultLit {
    /// O literal na DSL: `.default(0)`, `.default(0_i64)`, `.default("rascunho")`.
    fn rust(&self) -> String {
        match self {
            DefaultLit::Integer(v) => v.to_string(),
            DefaultLit::BigInt(v) => format!("{v}_i64"),
            DefaultLit::Float(v) => format!("{v}_f64"),
            DefaultLit::Boolean(v) => v.to_string(),
            // `{:?}` escapa aspas, barras e caracteres especiais: o resultado é um literal válido.
            DefaultLit::Text(v) => format!("{v:?}"),
        }
    }
}

/// Mais caracteres num padrão de texto.
const MAX_DEFAULT_TEXT: usize = 255;

/// `default=<valor>` de um campo do tipo `kind`.
fn parse_default(kind: &Kind, value: &str, arg: &str) -> Result<DefaultLit> {
    if value.is_empty() {
        bail!("`default=` sem valor em `{arg}`: use, por exemplo, `stock:integer:default=0`");
    }
    Ok(match kind {
        Kind::Integer => match value.parse::<i32>() {
            Ok(v) => DefaultLit::Integer(i64::from(v)),
            Err(_) => {
                bail!("o padrão `{value}` (em `{arg}`) não é um inteiro de 32 bits; use `bigint` para valores maiores")
            }
        },
        Kind::BigInt => match value.parse::<i64>() {
            Ok(v) => DefaultLit::BigInt(v),
            Err(_) => bail!("o padrão `{value}` (em `{arg}`) não é um inteiro de 64 bits"),
        },
        Kind::Float => match value.parse::<f64>() {
            Ok(v) if v.is_finite() => DefaultLit::Float(format!("{v:?}")),
            _ => bail!("o padrão `{value}` (em `{arg}`) não é um número finito, como `0.5`"),
        },
        Kind::Boolean => match value {
            "true" => DefaultLit::Boolean(true),
            "false" => DefaultLit::Boolean(false),
            _ => bail!("o padrão `{value}` (em `{arg}`) precisa ser `true` ou `false`"),
        },
        Kind::String | Kind::Text => {
            if value.chars().count() > MAX_DEFAULT_TEXT || value.chars().any(char::is_control) {
                bail!("o padrão de texto em `{arg}` tem até {MAX_DEFAULT_TEXT} caracteres, sem caracteres de controle");
            }
            DefaultLit::Text(value.to_owned())
        }
        Kind::Enum { values, .. } => {
            if !values.iter().any(|v| v == value) {
                bail!("o padrão `{value}` (em `{arg}`) precisa ser um dos valores do enum: {}", values.join(", "));
            }
            DefaultLit::Text(value.to_owned())
        }
        Kind::Date
        | Kind::DateTime
        | Kind::Binary
        | Kind::Json
        | Kind::Uuid
        | Kind::Attachment { .. }
        | Kind::References { .. } => bail!(
            "`default=` (em `{arg}`) vale para string, text, integer, bigint, float e boolean; para os outros \
             tipos, use `.nullable()` ou acrescente o padrão à mão na migration"
        ),
    })
}

impl Field {
    /// Nome da coluna: o do campo, `<nome>_id` numa referência ou `<nome>_key` num arquivo.
    pub fn column(&self) -> String {
        match self.kind {
            Kind::References { .. } => format!("{}_id", self.name),
            Kind::Attachment { .. } => format!("{}_key", self.name),
            _ => self.name.clone(),
        }
    }

    /// Tipo Rust do campo no Record e no changeset.
    pub fn rust_type(&self) -> String {
        let ty = match &self.kind {
            Kind::String | Kind::Text | Kind::Attachment { .. } => "String".to_owned(),
            Kind::Integer => "i32".to_owned(),
            Kind::BigInt => "i64".to_owned(),
            Kind::Float => "f64".to_owned(),
            Kind::Boolean => "bool".to_owned(),
            Kind::Date => "Date".to_owned(),
            Kind::DateTime => "Timestamp".to_owned(),
            Kind::Binary => "Vec<u8>".to_owned(),
            // Caminho completo: o `Json` do prelude é o extrator da web.
            Kind::Json => "rors::record::Json<rors::serde_json::Value>".to_owned(),
            // Caminho completo: o `Uuid` não está no prelude, para não colidir com o da crate `uuid`.
            Kind::Uuid => "rors::record::Uuid".to_owned(),
            Kind::References { target, .. } => format!("{target}Id"),
            Kind::Enum { type_name, .. } => type_name.clone(),
        };
        if self.nullable { format!("Option<{ty}>") } else { ty }
    }

    /// Chamada da DSL que cria a coluna: `t.string("name").unique()`.
    pub fn column_call(&self) -> String {
        let column = self.column();
        let mut call = match &self.kind {
            Kind::References { table, .. } => format!("t.references(\"{column}\", \"{table}\")"),
            other => format!("t.{}(\"{column}\")", dsl_method(other)),
        };
        if self.nullable {
            call.push_str(".nullable()");
            if matches!(self.kind, Kind::References { .. }) {
                call.push_str(".on_delete(OnDelete::SetNull)");
            }
        }
        if let Some(limit) = self.limit {
            call.push_str(&format!(".limit({limit})"));
        }
        if let Some(default) = &self.default {
            call.push_str(&format!(".default({})", default.rust()));
        }
        if self.unique {
            call.push_str(".unique()");
        }
        call
    }

    /// Máximo de caracteres de um `string`: o `string:N` ou 255.
    pub fn max_len(&self) -> u32 {
        self.limit.unwrap_or(STRING_LIMIT)
    }

    /// Valor de exemplo no JSON dos testes gerados (fictício). Uma referência obrigatória
    /// aponta para um `id` que não existe.
    pub fn sample_json(&self) -> String {
        match &self.kind {
            // Cabe no limite: `uf:string:2` recebe `"Ex"`.
            Kind::String => format!("\"{}\"", "Exemplo".chars().take(self.max_len() as usize).collect::<String>()),
            Kind::Text => "\"Texto de exemplo\"".to_owned(),
            Kind::Integer | Kind::BigInt => "1".to_owned(),
            Kind::Float => "1.5".to_owned(),
            Kind::Boolean => "true".to_owned(),
            Kind::Date => "\"2026-01-15\"".to_owned(),
            Kind::DateTime => "\"2026-01-15T10:00:00Z\"".to_owned(),
            Kind::Binary => "[1, 2, 3]".to_owned(),
            Kind::Json => "{\"chave\": \"valor\"}".to_owned(),
            Kind::Uuid => format!("\"{SAMPLE_UUID}\""),
            Kind::Attachment { prefix, accept } => format!("\"{prefix}/exemplo.{}\"", sample_extension(accept)),
            Kind::References { .. } if self.nullable => "null".to_owned(),
            Kind::References { .. } => "999".to_owned(),
            Kind::Enum { values, .. } => format!("\"{}\"", values.first().map_or("", String::as_str)),
        }
    }

    /// Referência obrigatória: o teste gerado não consegue criar o alvo.
    pub fn is_required_reference(&self) -> bool {
        matches!(self.kind, Kind::References { .. }) && !self.nullable
    }

    /// String obrigatória: recebe `not_blank`.
    pub fn is_required_string(&self) -> bool {
        self.kind == Kind::String && !self.nullable
    }

    /// Precisa de índice próprio além do `UNIQUE` (referências e `:index`).
    pub fn needs_index(&self) -> bool {
        !self.unique && (self.index || matches!(self.kind, Kind::References { .. }))
    }
}

fn dsl_method(kind: &Kind) -> &'static str {
    match kind {
        Kind::String => "string",
        Kind::Text => "text",
        Kind::Integer => "integer",
        Kind::BigInt => "big_integer",
        Kind::Float => "float",
        Kind::Boolean => "boolean",
        Kind::Date => "date",
        Kind::DateTime => "timestamp",
        Kind::Binary => "binary",
        Kind::Json => "json",
        Kind::Uuid => "uuid",
        // A chave em texto; o limite vem de `MAX_ATTACHMENT_KEY`.
        Kind::Attachment { .. } => "string",
        Kind::References { .. } => "references",
        // O enum é texto; o `DbEnum` confere o valor.
        Kind::Enum { .. } => "string",
    }
}

/// Nome de campo, coluna ou tabela: snake_case ASCII começando com letra, até 63 caracteres
/// (as mesmas regras das migrations).
pub fn check_snake(what: &str, name: &str) -> Result<()> {
    let ok = name.len() <= 63
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !ok {
        bail!("{what} inválido `{name}`: use snake_case começando com letra, até 63 caracteres");
    }
    Ok(())
}

/// Nome de Record ou de migration: CamelCase ASCII começando com maiúscula.
pub fn check_camel(what: &str, name: &str) -> Result<()> {
    let ok =
        name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && name.chars().all(|c| c.is_ascii_alphanumeric());
    if !ok {
        bail!("{what} inválido `{name}`: use CamelCase, como `{}`", name.to_upper_camel_case());
    }
    Ok(())
}

/// Nome de Record válido e livre.
pub fn check_record_name(name: &str) -> Result<()> {
    check_camel("nome de Record", name)?;
    if RESERVED_RECORDS.contains(&name) {
        bail!("o Record não pode se chamar `{name}`: o nome já é usado pelo código gerado; escolha outro");
    }
    let var = name.to_snake_case();
    if is_keyword(&var) {
        bail!(
            "o Record não pode se chamar `{name}`: o código gerado usaria a variável `{var}`, palavra reservada do Rust"
        );
    }
    check_snake("nome de tabela", &table_name(name))
}

/// Plural em inglês, com as mesmas regras do `#[derive(Record)]` (ADR 0006).
pub fn plural(word: &str) -> String {
    if let Some(stem) = word.strip_suffix('y')
        && !stem.is_empty()
        && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
    {
        return format!("{stem}ies");
    }
    if ["s", "x", "z", "ch", "sh"].iter().any(|end| word.ends_with(end)) {
        return format!("{word}es");
    }
    format!("{word}s")
}

/// Tabela de um Record: `OrderItem` → `order_items`.
pub fn table_name(record: &str) -> String {
    plural(&record.to_snake_case())
}

/// `name:string:uniq` e afins, na ordem dada.
pub fn parse_fields(args: &[String]) -> Result<Vec<Field>> {
    let mut fields: Vec<Field> = Vec::new();
    for arg in args {
        let field = parse_field(arg)?;
        if fields.iter().any(|f| f.column() == field.column()) {
            bail!("o campo `{}` aparece mais de uma vez", field.column());
        }
        fields.push(field);
    }
    Ok(fields)
}

fn parse_field(arg: &str) -> Result<Field> {
    let mut parts = arg.split(':');
    let name = parts.next().unwrap_or_default();
    let Some(kind) = parts.next() else {
        bail!("campo `{arg}` sem tipo: use `nome:tipo[:modificador]`, como `price:integer` ou `name:string:uniq`");
    };
    check_snake("nome de campo", name)?;
    if matches!(name, "id" | "created_at" | "updated_at") {
        bail!("`{name}` é gerado automaticamente: não o declare como campo");
    }
    if RUST_KEYWORDS.contains(&name) {
        bail!("`{name}` é palavra reservada do Rust e não pode ser nome de campo; escolha outro");
    }
    if looks_secret(name) {
        bail!(
            "o campo `{name}` parece um segredo, e o Record gerado devolve todos os campos nas respostas JSON. \
             Senhas chegam com o módulo de autenticação (nunca as guarde em texto); para outro segredo, gere sem \
             este campo e acrescente-o à mão com `#[serde(skip_serializing)]`"
        );
    }
    if kind.starts_with("enum") && !kind.starts_with("enum{") {
        bail!(
            "o tipo `{kind}` (em `{arg}`) parece um `enum{{…}}` aberto pelo shell: ponha o campo entre aspas, como \
             `'status:enum{{draft,published}}'`"
        );
    }
    if kind.starts_with("attachment") && kind != "attachment" && !kind.starts_with("attachment{") {
        bail!(
            "o tipo `{kind}` (em `{arg}`) parece um `attachment{{…}}` aberto pelo shell: ponha o campo entre aspas, \
             como `'foto:attachment{{png,jpeg}}'`"
        );
    }
    if let Some((_, hint)) = PLANNED_KINDS.iter().find(|(k, _)| kind == *k || kind.starts_with(&format!("{k}{{"))) {
        bail!("o tipo `{kind}` (em `{arg}`) ainda não está disponível; por ora, {hint}");
    }
    let kind = match kind {
        "string" => Kind::String,
        "text" => Kind::Text,
        "integer" => Kind::Integer,
        "bigint" => Kind::BigInt,
        "float" => Kind::Float,
        "boolean" => Kind::Boolean,
        "date" => Kind::Date,
        "datetime" | "timestamp" => Kind::DateTime,
        "binary" => Kind::Binary,
        "json" => Kind::Json,
        "uuid" => Kind::Uuid,
        "attachment" => Kind::Attachment { prefix: String::new(), accept: Vec::new() },
        other if other.starts_with("attachment{") => attachment_kind(other, arg)?,
        "references" => references(name)?,
        other if other.starts_with("enum{") => enum_kind(name, other, arg)?,
        other => bail!("tipo `{other}` desconhecido em `{arg}`; use um de: {KINDS}"),
    };
    let attachment = matches!(kind, Kind::Attachment { .. });
    let limit = attachment.then_some(MAX_ATTACHMENT_KEY);
    // Cada arquivo pertence a um registro só: sem isso, dois registros com a mesma chave
    // dividiriam o download, e apagar um levaria o arquivo do outro (ADR 0441).
    let mut field =
        Field { name: name.to_owned(), kind, nullable: false, unique: attachment, index: false, default: None, limit };
    for modifier in parts {
        match modifier {
            "null" => field.nullable = true,
            "uniq" => field.unique = true,
            "index" => field.index = true,
            m if m.starts_with("default=") => {
                if field.default.is_some() {
                    bail!("`default=` aparece mais de uma vez em `{arg}`");
                }
                field.default = Some(parse_default(&field.kind, m.trim_start_matches("default="), arg)?);
            }
            m if m.starts_with("default") => {
                bail!("use `default=<valor>` (em `{arg}`), como `stock:integer:default=0`")
            }
            m if !m.is_empty() && m.chars().all(|c| c.is_ascii_digit()) => {
                if field.kind != Kind::String {
                    bail!("o limite `{m}` (em `{arg}`) vale só para `string`, como `name:string:120`");
                }
                if field.limit.is_some() {
                    bail!("o limite aparece mais de uma vez em `{arg}`");
                }
                match m.parse::<u32>() {
                    Ok(n) if (1..=MAX_STRING_LIMIT).contains(&n) => field.limit = Some(n),
                    _ => bail!(
                        "o limite `{m}` (em `{arg}`) vai de 1 a {MAX_STRING_LIMIT}; para textos maiores, use `text`"
                    ),
                }
            }
            m => bail!(
                "modificador `{m}` desconhecido em `{arg}`; use um limite (`string:120`), `null`, `uniq`, `index` ou \
                 `default=<valor>`"
            ),
        }
    }
    if let (Some(DefaultLit::Text(text)), Some(limit)) = (&field.default, field.limit)
        && text.chars().count() > limit as usize
    {
        bail!("o padrão de `{arg}` passa do limite de {limit} caracteres");
    }
    Ok(field)
}

/// `attachment{png,jpeg}`: os tipos aceitos pelo conteúdo (ADR 0458), pelos nomes de
/// [`FILE_TYPES`] (`jpg` vale como `jpeg`), sem repetir.
fn attachment_kind(kind: &str, arg: &str) -> Result<Kind> {
    let names = || FILE_TYPES.iter().map(|t| t.name).collect::<Vec<_>>().join(", ");
    let Some(list) = kind.strip_prefix("attachment{").and_then(|k| k.strip_suffix('}')) else {
        bail!("`{kind}` (em `{arg}`): feche a lista com `}}`, como `foto:attachment{{png,jpeg}}`");
    };
    let mut accept = Vec::new();
    for name in list.split(',').map(str::trim) {
        if name.is_empty() {
            bail!("a lista de `{arg}` tem um tipo vazio; use um ou mais de: {}", names());
        }
        let wanted = if name == "jpg" { "jpeg" } else { name };
        let Some(file_kind) = FILE_TYPES.iter().find(|t| t.name == wanted).copied() else {
            bail!(
                "o tipo de arquivo `{name}` (em `{arg}`) não é reconhecido pelo conteúdo; use um ou mais de: {}",
                names()
            );
        };
        if accept.contains(&file_kind) {
            bail!("o tipo `{name}` aparece mais de uma vez em `{arg}`");
        }
        accept.push(file_kind);
    }
    Ok(Kind::Attachment { prefix: String::new(), accept })
}

/// `enum{draft,in_review}`: valores em snake_case, sem repetir, que voltam iguais do nome da
/// variante (`in_review` ↔ `InReview`).
fn enum_kind(name: &str, kind: &str, arg: &str) -> Result<Kind> {
    let Some(list) = kind.strip_prefix("enum{").and_then(|k| k.strip_suffix('}')) else {
        bail!("`{kind}` (em `{arg}`): feche a lista com `}}`, como `status:enum{{draft,published}}`");
    };
    let values: Vec<String> = list.split(',').map(|v| v.trim().to_owned()).collect();
    if values.len() > MAX_ENUM_VALUES || values.iter().all(String::is_empty) {
        bail!("o enum de `{arg}` precisa de 1 a {MAX_ENUM_VALUES} valores, como `status:enum{{draft,published}}`");
    }
    for (i, value) in values.iter().enumerate() {
        check_snake("valor de enum", value)?;
        let variant = value.to_upper_camel_case();
        if variant.to_snake_case() != *value || variant == "Self" {
            bail!(
                "o valor `{value}` (em `{arg}`) não volta igual do nome da variante `{variant}`: use snake_case \
                 simples, como `in_review`"
            );
        }
        if values.iter().take(i).any(|v| v == value) {
            bail!("o valor `{value}` aparece mais de uma vez em `{arg}`");
        }
    }
    Ok(Kind::Enum { type_name: name.to_upper_camel_case(), values })
}

/// Os nomes dos enums dos campos (`ProductStatus`), na ordem.
pub fn enum_types(fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|f| match &f.kind {
            Kind::Enum { type_name, .. } => Some(type_name.clone()),
            _ => None,
        })
        .collect()
}

/// Dá aos enums o nome `<Record><Campo>` (`ProductStatus`): os contratos TypeScript têm nomes
/// globais, e dois Records com `status` não podem gerar o mesmo tipo.
pub fn name_enums(fields: &mut [Field], record: &str) {
    for field in fields {
        if let Kind::Enum { type_name, .. } = &mut field.kind {
            *type_name = format!("{record}{}", field.name.to_upper_camel_case());
        }
    }
}

/// Prende cada `attachment` ao prefixo `<tabela>/<campo>`: a coluna só aceita os arquivos
/// enviados ao upload daquele campo (ADR 0439).
pub fn name_attachments(fields: &mut [Field], table: &str) {
    for field in fields {
        if let Kind::Attachment { prefix, .. } = &mut field.kind {
            *prefix = attachment_prefix(table, &field.name);
        }
    }
}

/// Recusa `attachment{…}` fora do `scaffold`: a lista vale no upload que o `scaffold` gera, e
/// `command` não gera upload, então ela seria ignorada em silêncio.
pub fn refuse_accept(fields: &[Field], command: &str) -> Result<()> {
    for field in fields {
        if let Kind::Attachment { accept, .. } = &field.kind
            && !accept.is_empty()
        {
            bail!(
                "a lista de tipos de `{name}:attachment{{…}}` vale só no `rors g scaffold`, que gera o upload; no \
                 `{command}`, use `{name}:attachment` e confira o tipo na sua action com `put_upload_as`",
                name = field.name
            );
        }
    }
    Ok(())
}

/// A extensão dos arquivos de exemplo de um `attachment`: a do primeiro tipo aceito, ou `pdf`.
pub fn sample_extension(accept: &[FileType]) -> &'static str {
    accept.first().map_or("pdf", |kind| kind.extension)
}

/// O `FileKind::Png, FileKind::Jpeg` de uma lista, para o código gerado.
pub fn file_kinds_code(accept: &[FileType]) -> String {
    accept.iter().map(|kind| format!("FileKind::{}", kind.variant)).collect::<Vec<_>>().join(", ")
}

/// Os nomes da lista para mensagens: `PNG ou JPEG`.
pub fn file_kinds_labels(accept: &[FileType]) -> String {
    match accept.split_last() {
        None => String::new(),
        Some((last, [])) => last.label.to_owned(),
        Some((last, rest)) => {
            let rest: Vec<&str> = rest.iter().map(|k| k.label).collect();
            format!("{} ou {}", rest.join(", "), last.label)
        }
    }
}

/// `<tabela>/<campo>`: onde ficam os arquivos de um `attachment`.
pub fn attachment_prefix(table: &str, field: &str) -> String {
    format!("{table}/{field}")
}

/// A função do changeset que prende a chave de `field` ao seu prefixo (`contract_key_is_an_upload`).
pub fn attachment_check(field: &str) -> String {
    format!("{field}_key_is_an_upload")
}

fn references(name: &str) -> Result<Kind> {
    if let Some(stem) = name.strip_suffix("_id") {
        bail!("use `{stem}:references`: o gerador cria a coluna `{name}`");
    }
    if RESERVED_ASSOCIATIONS.contains(&name) {
        bail!("`{name}` é nome reservado de associação (ADR 0006); escolha outro nome para a referência");
    }
    let target = name.to_upper_camel_case();
    Ok(Kind::References { table: table_name(&target), target })
}

/// Só os nomes de coluna (`AddIndexTo…`, `Remove…From…`): aceita `nome`, `nome:tipo` e o
/// modificador `uniq`. Devolve as colunas e se algum pediu `uniq`.
pub fn parse_columns(args: &[String]) -> Result<(Vec<String>, bool)> {
    let mut columns = Vec::new();
    let mut unique = false;
    for arg in args {
        let mut parts = arg.split(':');
        let name = parts.next().unwrap_or_default();
        check_snake("nome de coluna", name)?;
        unique |= parts.any(|p| p == "uniq");
        if columns.iter().any(|c| c == name) {
            bail!("a coluna `{name}` aparece mais de uma vez");
        }
        columns.push(name.to_owned());
    }
    Ok((columns, unique))
}

// -------------------------------------------------------------------------------------------
// Carimbos de migration (`AAAAMMDDhhmmss`, UTC)
// -------------------------------------------------------------------------------------------

/// Segundos desde 1970 → `AAAAMMDDhhmmss`.
pub fn stamp(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// `AAAAMMDDhhmmss` → segundos desde 1970, se for uma data válida.
pub fn parse_stamp(s: &str) -> Option<u64> {
    if s.len() != 14 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = |a: usize, b: usize| s.get(a..b).and_then(|p| p.parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(4, 6)?, num(6, 8)?, num(8, 10)?, num(10, 12)?, num(12, 14)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    let secs = days.checked_mul(86_400)?.checked_add(h * 3600 + mi * 60 + se)?;
    u64::try_from(secs).ok().filter(|&v| stamp(v) == s)
}

/// Próximo carimbo: a hora atual, ou o último existente mais um segundo, se for maior.
pub fn next_stamp(now: u64, existing: impl IntoIterator<Item = u64>) -> String {
    let last = existing.into_iter().max();
    stamp(last.map_or(now, |l| now.max(l.saturating_add(1))))
}

// Algoritmos de Howard Hinnant (calendário gregoriano proléptico).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}
