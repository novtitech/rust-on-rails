//! A chave de um arquivo: segmentos seguros separados por `/`, nunca um caminho vindo de fora.

use std::fmt;

use crate::StorageError;

/// Maior chave, em bytes.
pub const MAX_KEY_BYTES: usize = 512;

/// A chave de um arquivo guardado, como `avatars/42.png`.
///
/// Cada segmento usa letras ASCII, dígitos, `.`, `_` e `-`, sem ser `.` ou `..`, e os segmentos
/// são separados por uma `/`. A chave não começa nem termina com `/` e tem até 512 bytes. Assim
/// ela nunca sai da pasta do serviço, nem com o `disk`.
///
/// ```ignore
/// let key = rors::storage::StorageKey::generate("avatars")?; // avatars/0193f0a4-…
/// let fixa = rors::storage::StorageKey::new("relatorios/2026-12.csv")?;
/// ```
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StorageKey(String);

/// O prefixo dos envios diretos ainda não confirmados, no bucket do `s3` (ADR 0453).
pub(crate) const PENDING_UPLOADS: &str = ".rors-uploads";

/// Em JSON, a chave vai como texto (`"contratos/0190…"`).
impl serde::Serialize for StorageKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl StorageKey {
    /// Confere `key` e a guarda.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-002` para uma chave fora do formato.
    pub fn new(key: &str) -> Result<Self, StorageError> {
        match problem(key) {
            // A chave inválida não vai para a mensagem: pode ser o nome enviado pelo usuário.
            Some(problem) => Err(StorageError::InvalidKey(problem.into())),
            None => Ok(Self(key.to_owned())),
        }
    }

    /// Confere `key` sem criar a chave: a validação `custom` de um changeset com uma coluna de
    /// arquivo (`#[validate(custom = rors::storage::StorageKey::check)]`, que o tipo de campo
    /// `attachment` dos geradores escreve, ADR 0437). O erro diz o problema sem repetir a chave.
    ///
    /// # Errors
    ///
    /// A mensagem do campo para uma chave fora do formato.
    pub fn check(key: &str) -> Result<(), String> {
        problem(key).map_or(Ok(()), |problem| Err(format!("não é uma chave de arquivo válida: {problem}")))
    }

    /// Confere `key` e exige que fique sob `prefix/`: a validação da coluna de um `attachment`,
    /// que só aceita os arquivos enviados ao upload daquele campo (`<tabela>/<campo>/`, ADR 0439).
    /// Sem ela, quem altera o registro poderia apontar a coluna para outro arquivo do app e
    /// baixá-lo pela action de download. O erro diz o prefixo esperado, nunca a chave recebida.
    ///
    /// # Errors
    ///
    /// A mensagem do campo para uma chave fora do formato ou fora de `prefix/`.
    pub fn check_in(key: &str, prefix: &str) -> Result<(), String> {
        Self::check(key)?;
        let inside =
            key.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('/')).is_some_and(|rest| !rest.is_empty());
        if inside { Ok(()) } else { Err(format!("precisa ser um arquivo enviado em `{prefix}/`")) }
    }

    /// A extensão do último segmento, sem o ponto (`pdf` em `leases/contract/0193.pdf`), ou
    /// `None` se não tem. Serve para dar nome ao download de um upload (ADR 0440).
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        let last = self.0.rsplit('/').next()?;
        let (stem, ext) = last.rsplit_once('.')?;
        (!stem.is_empty() && !ext.is_empty()).then_some(ext)
    }

    /// Uma chave nova e única sob `prefix`: `<prefix>/<uuid v7>`. Sem prefixo (`""`), só o UUID.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-002` para um prefixo fora do formato.
    pub fn generate(prefix: &str) -> Result<Self, StorageError> {
        let id = uuid::Uuid::now_v7();
        if prefix.is_empty() { Self::new(&id.to_string()) } else { Self::new(&format!("{prefix}/{id}")) }
    }

    /// Onde o envio direto de `self` espera a confirmação (ADR 0453): `.rors-uploads/<chave>`.
    /// O prefixo `.rors` é reservado, então nenhuma chave do app chega aqui, e a regra de ciclo
    /// de vida do bucket pode apagar esse prefixo sem tocar nos arquivos confirmados.
    pub(crate) fn pending_upload(&self) -> StorageKey {
        StorageKey(format!("{PENDING_UPLOADS}/{}", self.0))
    }

    /// A chave como texto.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Os segmentos da chave.
    pub(crate) fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

/// O que há de errado com `key`, ou `None` se é uma chave válida.
fn problem(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        Some("vazia")
    } else if key.len() > MAX_KEY_BYTES {
        Some("acima de 512 bytes")
    } else if key.starts_with('/') || key.ends_with('/') {
        Some("começa ou termina com `/`")
    } else if key.starts_with(".rors") {
        // O `disk` grava os arquivos em andamento em `.rors-tmp/`.
        Some("começa com o prefixo reservado `.rors`")
    } else {
        key.split('/').find_map(segment_problem)
    }
}

fn segment_problem(segment: &str) -> Option<&'static str> {
    if segment.is_empty() {
        return Some("tem um segmento vazio (`//`)");
    }
    if segment == "." || segment == ".." {
        return Some("tem um segmento `.` ou `..`");
    }
    let safe = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    (!segment.bytes().all(safe)).then_some("usa caracteres fora de letras ASCII, dígitos, `.`, `_` e `-`")
}

impl fmt::Debug for StorageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StorageKey({:?})", self.0)
    }
}

impl fmt::Display for StorageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_is_the_suffix_of_the_last_segment() {
        let ext = |key: &str| StorageKey::new(key).unwrap().extension().map(str::to_owned);
        assert_eq!(ext("leases/contract/0193.pdf").as_deref(), Some("pdf"));
        assert_eq!(ext("a/b.tar.gz").as_deref(), Some("gz"));
        assert_eq!(ext("a.d/semextensao"), None, "o ponto de uma pasta não conta");
        assert_eq!(ext("a/fim."), None);
    }

    #[test]
    fn check_in_confines_the_key_to_the_upload_prefix() {
        assert_eq!(StorageKey::check_in("leases/contract/0193-a.pdf", "leases/contract"), Ok(()));
        assert_eq!(StorageKey::check_in("leases/contract/2026/a.pdf", "leases/contract"), Ok(()));
        for outside in ["relatorios/mensal.csv", "leases/contract", "leases/contractx/a.pdf", "leases/photo/a.png"] {
            let err = StorageKey::check_in(outside, "leases/contract").unwrap_err();
            assert_eq!(err, "precisa ser um arquivo enviado em `leases/contract/`", "{outside}");
        }
        let err = StorageKey::check_in("leases/contract/../segredo", "leases/contract").unwrap_err();
        assert!(err.contains("não é uma chave de arquivo válida") && !err.contains("segredo"), "{err}");
    }

    #[test]
    fn check_validates_a_changeset_field_without_echoing_the_key() {
        assert_eq!(StorageKey::check("contratos/2026/a.pdf"), Ok(()));
        let err = StorageKey::check("../segredo").unwrap_err();
        assert!(err.contains("não é uma chave de arquivo válida") && !err.contains("segredo"), "{err}");
        assert!(StorageKey::check("").unwrap_err().contains("vazia"));
    }

    #[test]
    fn safe_keys_are_accepted() {
        for key in ["a", "avatars/42.png", "relatorios/2026-12/vendas_v2.csv", ".oculto", "a..b"] {
            assert_eq!(StorageKey::new(key).expect(key).as_str(), key);
        }
    }

    #[test]
    fn keys_that_could_escape_or_confuse_the_store_are_refused() {
        let long = "a".repeat(MAX_KEY_BYTES + 1);
        for key in [
            "",
            "/abs",
            "fim/",
            "a//b",
            "..",
            "a/../b",
            "./a",
            "a\\b",
            "c:/x",
            "com espaço",
            "acentuação",
            "a\0b",
            "a\nb",
            ".rors-tmp/x",
            long.as_str(),
        ] {
            let err = StorageKey::new(key).unwrap_err().to_string();
            assert!(err.contains("RORS-STOR-002"), "{key:?}: {err}");
        }
    }

    #[test]
    fn generated_keys_are_unique_and_live_under_the_prefix() {
        let a = StorageKey::generate("avatars").unwrap();
        let b = StorageKey::generate("avatars").unwrap();
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("avatars/") && a.as_str().len() == "avatars/".len() + 36, "{a}");
        assert_eq!(StorageKey::generate("").unwrap().as_str().len(), 36);
        assert!(StorageKey::generate("../x").is_err());
    }
}
