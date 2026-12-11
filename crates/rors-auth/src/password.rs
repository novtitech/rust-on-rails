//! Senhas com Argon2id (docs/09, ADR 0014).

use std::fmt;
use std::sync::Arc;

use argon2::password_hash::phc;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Algorithm, Argon2, Params, Version};
use rors_core::config::{Config, PasswordSection};
use rors_core::{ErrorClass, FieldErrors};
use serde::{Deserialize, Deserializer, Serialize};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

/// Maior senha aceita, em bytes. Acima disso é `RORS-AUTH-002`: o Argon2 aceitaria, mas uma
/// senha de megabytes não é senha, e limitar a entrada fecha um vetor de consumo de recursos.
pub const MAX_PASSWORD_BYTES: usize = 1024;

/// Erro de senha, com código estável.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// Parâmetros do Argon2id fora da faixa (`RORS-AUTH-001`).
    #[error("[RORS-AUTH-001] {0}")]
    Params(String),
    /// Senha vazia ou longa demais (`RORS-AUTH-002`, `422`).
    #[error("[RORS-AUTH-002] a senha precisa ter de 1 a {MAX_PASSWORD_BYTES} bytes")]
    Length(#[source] ErrorClass),
    /// Hash guardado inválido ou falha ao calcular (`RORS-AUTH-003`).
    #[error("[RORS-AUTH-003] {0}")]
    Hash(String),
    /// O gerador de números aleatórios do sistema falhou (`RORS-AUTH-008`).
    #[error("[RORS-AUTH-008] o gerador de números aleatórios do sistema operacional falhou; verifique o ambiente")]
    Random,
}

fn length_error() -> AuthError {
    let mut fields = FieldErrors::new();
    fields.insert("password".into(), vec![format!("precisa ter de 1 a {MAX_PASSWORD_BYTES} bytes")]);
    AuthError::Length(ErrorClass::validation("RORS-AUTH-002", "Senha inválida.", fields))
}

/// Senha em texto puro: nunca aparece em `Debug`, não serializa e é apagada da memória quando
/// sai de escopo.
///
/// O apagamento cobre só este valor: a memória de trabalho do Argon2 e as cópias do corpo da
/// requisição ficam fora do controle do framework (ADR 0014).
///
/// Desserializa de uma string (o campo `password` de um corpo JSON), já com o limite de
/// [`MAX_PASSWORD_BYTES`].
#[derive(Clone)]
pub struct Password(Zeroizing<String>);

impl Password {
    /// Embrulha uma senha.
    pub fn new(password: impl Into<String>) -> Self {
        Self(Zeroizing::new(password.into()))
    }

    /// O texto da senha (para validações de força, por exemplo). Não o registre em log.
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn checked(&self) -> Result<&[u8], AuthError> {
        let bytes = self.0.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_PASSWORD_BYTES {
            return Err(length_error());
        }
        Ok(bytes)
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password([oculta])")
    }
}

impl<'de> Deserialize<'de> for Password {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Zeroizing::new(String::deserialize(deserializer)?);
        if raw.is_empty() || raw.len() > MAX_PASSWORD_BYTES {
            return Err(serde::de::Error::custom(format!("a senha precisa ter de 1 a {MAX_PASSWORD_BYTES} bytes")));
        }
        Ok(Self(raw))
    }
}

/// Hash de senha no formato PHC (`$argon2id$v=19$m=…,t=…,p=…$sal$hash`), pronto para guardar
/// numa coluna de texto.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct PasswordHash(String);

impl PasswordHash {
    /// Lê um hash guardado.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-003` se o texto não for uma string PHC.
    pub fn parse(phc: impl Into<String>) -> Result<Self, AuthError> {
        let phc = phc.into();
        phc::PasswordHash::new(&phc)
            .map_err(|_| AuthError::Hash("hash de senha guardado não está no formato PHC".into()))?;
        Ok(Self(phc))
    }

    /// O texto PHC, para gravar no banco.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PasswordHash {
    /// Só o algoritmo: o hash completo permite atacar a senha fora do servidor.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let alg = self.0.split('$').nth(1).unwrap_or("?");
        write!(f, "PasswordHash(${alg}$…)")
    }
}

impl<'de> Deserialize<'de> for PasswordHash {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// Resultado de uma verificação.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a senha só está correta se o resultado for conferido"]
pub enum Verification {
    /// A senha confere e o hash usa os parâmetros atuais.
    Valid,
    /// A senha confere, mas o hash usa outros parâmetros ou versão: calcule e grave um novo
    /// hash agora, enquanto a senha está em mãos.
    ValidNeedsRehash,
    /// A senha não confere (ou o hash guardado é inválido).
    Invalid,
}

impl Verification {
    /// A senha confere (com ou sem necessidade de refazer o hash)?
    pub fn is_valid(self) -> bool {
        !matches!(self, Self::Invalid)
    }
}

/// Cálculo e verificação de senhas com Argon2id.
///
/// Monte uma vez no boot e compartilhe: `App::builder().passwords()` registra o serviço, e a
/// action o obtém com `ctx.passwords()`. Barato de clonar. Os métodos síncronos ocupam a CPU
/// por dezenas de milissegundos: numa action, use [`Passwords::hash_async`] e
/// [`Passwords::verify_async`], que respeitam `security.password.max_concurrent`.
#[derive(Clone)]
pub struct Passwords {
    inner: Arc<Inner>,
}

struct Inner {
    params: Params,
    /// Hash de referência para [`Passwords::verify_unknown_user`], calculado na construção:
    /// assim nenhuma chamada paga um hash a mais. A senha dele vem do CSPRNG e é descartada,
    /// então nenhuma senha conhecida passa por ele.
    dummy: PasswordHash,
    /// Hashes simultâneos nas versões `*_async`.
    slots: Arc<Semaphore>,
}

impl fmt::Debug for Passwords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Passwords")
            .field("memory_kib", &self.inner.params.m_cost())
            .field("iterations", &self.inner.params.t_cost())
            .field("parallelism", &self.inner.params.p_cost())
            .field("max_concurrent", &self.inner.slots.available_permits())
            .finish()
    }
}

/// Quantas vezes os parâmetros atuais um hash guardado pode pedir antes de ser recusado sem
/// cálculo: um hash adulterado com `t` ou `m` enormes prenderia uma thread por horas.
const STORED_COST_FACTOR: u32 = 4;

impl Passwords {
    /// Usa `[security.password]` da configuração. Prefira o serviço registrado por
    /// `.passwords()`: cada `Passwords` calcula um hash de referência e tem o próprio limite
    /// de concorrência.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-001` se os parâmetros estiverem fora da faixa; `RORS-AUTH-003` se o hash de
    /// referência não puder ser calculado; `RORS-AUTH-008` se o CSPRNG do sistema falhar.
    pub fn from_config(config: &Config) -> Result<Self, AuthError> {
        Self::new(config.framework().security.password)
    }

    /// Usa os parâmetros dados.
    ///
    /// # Errors
    ///
    /// Os de [`Passwords::from_config`].
    pub fn new(section: PasswordSection) -> Result<Self, AuthError> {
        section.check_range().map_err(AuthError::Params)?;
        let params = Params::new(section.memory_kib, section.iterations, section.parallelism, None)
            .map_err(|e| AuthError::Params(format!("parâmetros do Argon2id recusados: {e}")))?;
        let slots = match section.max_concurrent {
            0 => std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get),
            n => usize::try_from(n).unwrap_or(1),
        };
        // Senha aleatória e descartada: um valor fixo no código seria uma senha conhecida que
        // confere com o hash de referência.
        let mut unknown = Zeroizing::new([0u8; 32]);
        getrandom::fill(unknown.as_mut_slice()).map_err(|_| AuthError::Random)?;
        let dummy = hash_with(&params, unknown.as_slice())?;
        Ok(Self { inner: Arc::new(Inner { params, dummy, slots: Arc::new(Semaphore::new(slots)) }) })
    }

    /// Calcula o hash com sal aleatório de 16 bytes (CSPRNG do sistema).
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-002` para senha vazia ou longa demais; `RORS-AUTH-003` se o cálculo falhar.
    pub fn hash(&self, password: &Password) -> Result<PasswordHash, AuthError> {
        hash_with(&self.inner.params, password.checked()?)
    }

    /// Confere a senha em tempo constante. Hashes Argon2 com outros parâmetros, versão ou
    /// formato continuam válidos, mas pedem um novo hash ([`Verification::ValidNeedsRehash`]).
    ///
    /// Recusa sem calcular (`Invalid`) hashes `argon2d` e hashes cujo custo passe de 4 vezes o
    /// atual (memória ou iterações) ou de 16 vias.
    pub fn verify(&self, password: &Password, hash: &PasswordHash) -> Verification {
        let Ok(bytes) = password.checked() else { return Verification::Invalid };
        let Ok(parsed) = phc::PasswordHash::new(hash.as_str()) else { return Verification::Invalid };
        let Ok(stored) = Params::try_from(&parsed) else { return Verification::Invalid };
        if !self.affordable(parsed.algorithm.as_str(), &stored) {
            tracing::warn!(
                code = "RORS-AUTH-003",
                algorithm = parsed.algorithm.as_str(),
                m = stored.m_cost(),
                t = stored.t_cost(),
                p = stored.p_cost(),
                "hash de senha guardado recusado sem cálculo: algoritmo ou custo fora do permitido"
            );
            return Verification::Invalid;
        }
        // Verifica com os parâmetros do próprio hash (o `Argon2` lê o PHC).
        if Argon2::default().verify_password(bytes, &parsed).is_err() {
            return Verification::Invalid;
        }
        let current = &self.inner.params;
        let up_to_date = parsed.algorithm.as_str() == "argon2id"
            && parsed.version == Some(Version::V0x13.into())
            && stored.m_cost() == current.m_cost()
            && stored.t_cost() == current.t_cost()
            && stored.p_cost() == current.p_cost()
            && stored.keyid().is_empty()
            && stored.data().is_empty()
            && parsed.salt.is_some_and(|s| s.len() >= 16)
            && parsed.hash.is_some_and(|h| h.len() == Params::DEFAULT_OUTPUT_LEN);
        if up_to_date { Verification::Valid } else { Verification::ValidNeedsRehash }
    }

    /// O hash guardado pode ser calculado sem risco de esgotar CPU ou memória?
    fn affordable(&self, algorithm: &str, stored: &Params) -> bool {
        let current = &self.inner.params;
        matches!(algorithm, "argon2id" | "argon2i")
            && stored.m_cost() <= current.m_cost().saturating_mul(STORED_COST_FACTOR)
            && stored.t_cost() <= current.t_cost().saturating_mul(STORED_COST_FACTOR)
            && stored.p_cost() <= 16
    }

    /// Gasta o mesmo tempo de uma verificação e devolve [`Verification::Invalid`]. Use quando
    /// o usuário não existe, para que o tempo de resposta não revele quais contas existem.
    pub fn verify_unknown_user(&self, password: &Password) -> Verification {
        // O resultado é descartado de propósito: só o tempo gasto importa.
        let _ = self.verify(password, &self.inner.dummy);
        Verification::Invalid
    }

    /// Roda `f` numa thread bloqueante, dentro do limite de `max_concurrent`. A vaga só é
    /// devolvida quando o cálculo termina, mesmo que a requisição seja cancelada antes.
    async fn blocking<T: Send + 'static>(&self, f: impl FnOnce(&Self) -> T + Send + 'static) -> Option<T> {
        let permit = Arc::clone(&self.inner.slots).acquire_owned().await.ok()?;
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let out = f(&this);
            drop(permit);
            out
        })
        .await
        .ok()
    }

    /// [`Passwords::hash`] fora das threads assíncronas (`spawn_blocking`).
    ///
    /// # Errors
    ///
    /// Os de [`Passwords::hash`], e `RORS-AUTH-003` se a tarefa for interrompida.
    pub async fn hash_async(&self, password: Password) -> Result<PasswordHash, AuthError> {
        self.blocking(move |p| p.hash(&password))
            .await
            .unwrap_or_else(|| Err(AuthError::Hash("cálculo do hash interrompido".into())))
    }

    /// [`Passwords::verify`] fora das threads assíncronas. Uma tarefa interrompida conta como
    /// [`Verification::Invalid`].
    pub async fn verify_async(&self, password: Password, hash: PasswordHash) -> Verification {
        self.blocking(move |p| p.verify(&password, &hash)).await.unwrap_or(Verification::Invalid)
    }

    /// [`Passwords::verify_unknown_user`] fora das threads assíncronas.
    pub async fn verify_unknown_user_async(&self, password: Password) -> Verification {
        self.blocking(move |p| p.verify_unknown_user(&password)).await.unwrap_or(Verification::Invalid)
    }
}

/// Argon2id v19 com sal de 16 bytes do CSPRNG do sistema (`getrandom`).
fn hash_with(params: &Params, password: &[u8]) -> Result<PasswordHash, AuthError> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone())
        .hash_password(password)
        .map(|h| PasswordHash(h.to_string()))
        .map_err(|e| AuthError::Hash(format!("falha ao calcular o hash da senha: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Senha fictícia gerada na execução (128 bits do CSPRNG, em hexadecimal): nenhum valor
    /// fixo chega ao hash, e cada teste usa uma senha diferente.
    fn secret() -> String {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).unwrap();
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Senha fictícia de `len` bytes, para os limites de tamanho.
    fn secret_of_len(len: usize) -> String {
        secret().chars().cycle().take(len).collect()
    }

    /// Parâmetros mínimos: testes rápidos (o padrão OWASP leva dezenas de ms por hash).
    fn fast() -> Passwords {
        let mut s = PasswordSection::default();
        s.memory_kib = 64;
        s.iterations = 1;
        Passwords::new(s).unwrap()
    }

    #[test]
    fn hashes_are_salted_argon2id_and_verify() {
        let p = fast();
        let pw = secret();
        let a = p.hash(&Password::new(pw.clone())).unwrap();
        let b = p.hash(&Password::new(pw.clone())).unwrap();
        assert_ne!(a, b, "sal aleatório");
        assert!(a.as_str().starts_with("$argon2id$v=19$m=64,t=1,p=1$"), "{}", a.as_str());
        assert_eq!(p.verify(&Password::new(pw.clone()), &a), Verification::Valid);
        assert_eq!(p.verify(&Password::new(pw.to_uppercase()), &a), Verification::Invalid);
        assert!(!p.verify(&Password::new(String::new()), &a).is_valid());
    }

    #[test]
    fn old_parameters_ask_for_a_rehash() {
        let old = fast();
        let x = secret();
        let hash = old.hash(&Password::new(x.clone())).unwrap();
        let mut s = PasswordSection::default();
        s.memory_kib = 128;
        s.iterations = 1;
        let new = Passwords::new(s).unwrap();
        assert_eq!(new.verify(&Password::new(x.clone()), &hash), Verification::ValidNeedsRehash);
        assert_eq!(new.verify(&Password::new(secret()), &hash), Verification::Invalid);
        // Argon2i (outro algoritmo da família) também é aceito e pede rehash.
        let argon2i = Argon2::new(Algorithm::Argon2i, Version::V0x13, Params::new(64, 1, 1, None).unwrap())
            .hash_password(x.as_bytes())
            .unwrap()
            .to_string();
        assert_eq!(
            old.verify(&Password::new(x.clone()), &PasswordHash::parse(argon2i).unwrap()),
            Verification::ValidNeedsRehash
        );
    }

    #[test]
    fn length_limits_and_secrets_stay_hidden() {
        let p = fast();
        let long = Password::new(secret_of_len(MAX_PASSWORD_BYTES + 1));
        let err = p.hash(&long).unwrap_err();
        assert!(err.to_string().contains("RORS-AUTH-002"));
        let class = rors_core::error_class::classify(&err).expect("classificado para 422");
        assert_eq!(class.code, "RORS-AUTH-002");
        assert!(p.hash(&Password::new(String::new())).is_err());
        assert!(p.hash(&Password::new(secret_of_len(MAX_PASSWORD_BYTES))).is_ok());

        let pw = secret();
        assert_eq!(format!("{:?}", Password::new(pw.clone())), "Password([oculta])");
        let hash = p.hash(&Password::new(pw)).unwrap();
        assert_eq!(format!("{hash:?}"), "PasswordHash($argon2id$…)");
    }

    #[test]
    fn serde_reads_passwords_and_round_trips_hashes() {
        #[derive(Deserialize)]
        struct Login {
            password: Password,
        }
        let login: Login = serde_json::from_str(r#"{"password":"abc"}"#).unwrap();
        assert_eq!(login.password.expose(), "abc");
        let too_long = format!(r#"{{"password":"{}"}}"#, "a".repeat(MAX_PASSWORD_BYTES + 1));
        assert!(serde_json::from_str::<Login>(&too_long).is_err());

        let hash = fast().hash(&Password::new(secret())).unwrap();
        let json = serde_json::to_string(&hash).unwrap();
        assert_eq!(serde_json::from_str::<PasswordHash>(&json).unwrap(), hash);
        assert!(serde_json::from_str::<PasswordHash>(r#""md5:abc""#).is_err());
        assert!(PasswordHash::parse("$2b$12$bcrypt").is_err());
    }

    #[test]
    fn unknown_users_cost_a_verification_and_never_pass() {
        let p = fast();
        assert_eq!(p.verify_unknown_user(&Password::new(secret())), Verification::Invalid);
        // O hash de referência é calculado na construção, com os parâmetros atuais: a chamada
        // custa exatamente uma verificação, como a de um usuário existente.
        assert!(p.inner.dummy.as_str().starts_with("$argon2id$v=19$m=64,t=1,p=1$"), "{:?}", p.inner.dummy);
        assert_ne!(fast().inner.dummy, p.inner.dummy, "cada construção tem o próprio hash de referência");
    }

    /// O PHC de `hash` com o parâmetro `from` trocado por `to`.
    fn tampered(hash: &PasswordHash, from: &str, to: &str) -> PasswordHash {
        PasswordHash::parse(hash.as_str().replacen(from, to, 1)).unwrap()
    }

    #[test]
    fn stored_hashes_with_excessive_cost_or_argon2d_are_refused_without_computing() {
        let p = fast();
        let x = secret();
        let hash = p.hash(&Password::new(x.clone())).unwrap();
        // Com t = u32::MAX o cálculo levaria horas: a recusa precisa vir antes dele.
        let start = std::time::Instant::now();
        assert_eq!(p.verify(&Password::new(x.clone()), &tampered(&hash, "t=1", "t=4294967295")), Verification::Invalid);
        assert_eq!(p.verify(&Password::new(x.clone()), &tampered(&hash, "m=64", "m=4194304")), Verification::Invalid);
        assert_eq!(p.verify(&Password::new(x.clone()), &tampered(&hash, "p=1", "p=17")), Verification::Invalid);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        // Até 4 vezes o custo atual ainda é verificado (parâmetros reduzidos depois).
        let older = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(256, 4, 1, None).unwrap())
            .hash_password(x.as_bytes())
            .unwrap()
            .to_string();
        assert_eq!(
            p.verify(&Password::new(x.clone()), &PasswordHash::parse(older).unwrap()),
            Verification::ValidNeedsRehash
        );
        let argon2d = Argon2::new(Algorithm::Argon2d, Version::V0x13, Params::new(64, 1, 1, None).unwrap())
            .hash_password(x.as_bytes())
            .unwrap()
            .to_string();
        assert_eq!(p.verify(&Password::new(x.clone()), &PasswordHash::parse(argon2d).unwrap()), Verification::Invalid);
    }

    #[test]
    fn hashes_with_short_output_or_salt_ask_for_a_rehash() {
        let p = fast();
        let x = secret();
        let short_output = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(64, 1, 1, Some(16)).unwrap())
            .hash_password(x.as_bytes())
            .unwrap()
            .to_string();
        assert_eq!(
            p.verify(&Password::new(x.clone()), &PasswordHash::parse(short_output).unwrap()),
            Verification::ValidNeedsRehash
        );
        let salt = phc::Salt::from_b64("c2FsdHNhbHQ").unwrap(); // 8 bytes
        let short_salt = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(64, 1, 1, None).unwrap())
            .hash_password_with_salt(x.as_bytes(), salt.as_ref())
            .unwrap()
            .to_string();
        assert_eq!(
            p.verify(&Password::new(x.clone()), &PasswordHash::parse(short_salt).unwrap()),
            Verification::ValidNeedsRehash
        );
    }

    #[tokio::test]
    async fn concurrent_hashes_wait_for_a_slot() {
        let mut s = PasswordSection::default();
        s.memory_kib = 64;
        s.iterations = 1;
        s.max_concurrent = 1;
        let p = Passwords::new(s).unwrap();
        let x = secret();
        assert_eq!(p.inner.slots.available_permits(), 1);
        let tasks: Vec<_> = (0..4)
            .map(|_| {
                let (p, x) = (p.clone(), x.clone());
                tokio::spawn(async move { p.hash_async(Password::new(x.clone())).await })
            })
            .collect();
        for t in tasks {
            assert!(t.await.unwrap().is_ok());
        }
        assert_eq!(p.inner.slots.available_permits(), 1, "as vagas voltam depois do cálculo");
        let mut auto = PasswordSection::default();
        auto.memory_kib = 64;
        auto.iterations = 1;
        assert!(Passwords::new(auto).unwrap().inner.slots.available_permits() >= 1, "0 = número de CPUs");
        auto.max_concurrent = 1025;
        assert!(matches!(Passwords::new(auto), Err(AuthError::Params(_))));
    }

    #[test]
    fn parameters_are_range_checked() {
        let mut s = PasswordSection::default();
        s.parallelism = 0;
        assert!(matches!(Passwords::new(s), Err(AuthError::Params(_))));
        let mut s = PasswordSection::default();
        s.memory_kib = 4;
        assert!(Passwords::new(s).is_err());
        assert!(PasswordSection::default().meets_owasp_minimum());
        let mut weak = PasswordSection::default();
        weak.iterations = 1;
        assert!(!weak.meets_owasp_minimum(), "19 MiB × 1 está abaixo do mínimo");
        weak.memory_kib = 47_104;
        assert!(weak.meets_owasp_minimum(), "47 MiB × 1 é uma das combinações da OWASP");
    }

    #[tokio::test]
    async fn async_variants_run_off_the_runtime_threads() {
        let p = fast();
        let x = secret();
        let hash = p.hash_async(Password::new(x.clone())).await.unwrap();
        assert!(p.verify_async(Password::new(x.clone()), hash.clone()).await.is_valid());
        assert!(!p.verify_unknown_user_async(Password::new(x.clone())).await.is_valid());
    }
}
