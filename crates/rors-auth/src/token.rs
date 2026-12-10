//! Tokens de uso único (reset de senha, confirmação de e-mail): o link leva o token, o banco
//! guarda só o hash.

use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::AuthError;

/// Bytes aleatórios de um token: 256 bits.
const TOKEN_BYTES: usize = 32;

/// Token de uso único com 256 bits do gerador do sistema operacional, em hexadecimal.
///
/// Vai para o usuário só por um canal fora da requisição (o link de um e-mail). O banco guarda
/// apenas o [`hash`](Self::hash) (SHA-256): quem lê o banco não consegue usar o token. Como o
/// token tem 256 bits aleatórios, um hash rápido basta, sem Argon2.
///
/// O `Debug` não mostra o token, e ele é apagado da memória quando sai de escopo.
///
/// ```
/// use rors_auth::OneTimeToken;
///
/// # fn main() -> Result<(), rors_auth::AuthError> {
/// let token = OneTimeToken::generate()?;
/// // guarde `token.hash()` e envie `token.as_str()` por e-mail
/// assert_eq!(OneTimeToken::hash_of(token.as_str()).as_deref(), Some(token.hash()));
/// assert_eq!(OneTimeToken::hash_of("não é um token"), None);
/// # Ok(())
/// # }
/// ```
pub struct OneTimeToken {
    token: Zeroizing<String>,
    hash: String,
}

impl OneTimeToken {
    /// Gera um token novo.
    ///
    /// # Errors
    ///
    /// `RORS-AUTH-008` se o gerador de números aleatórios do sistema falhar.
    pub fn generate() -> Result<Self, AuthError> {
        let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut_slice()).map_err(|_| AuthError::Random)?;
        let token = Zeroizing::new(encode_hex(bytes.as_slice()));
        let hash = digest(&token);
        Ok(Self { token, hash })
    }

    /// O token, para o link enviado ao usuário. Nunca grave no banco nem no log.
    pub fn as_str(&self) -> &str {
        &self.token
    }

    /// SHA-256 do token em hexadecimal (64 caracteres), para guardar no banco.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Hash de um token recebido do usuário, para procurar no banco. `None` quando o texto não
    /// tem o formato de um token (64 dígitos hexadecimais minúsculos), sem consultar nada.
    pub fn hash_of(token: &str) -> Option<String> {
        let valid = token.len() == TOKEN_BYTES * 2 && token.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| digest(token))
    }
}

impl std::fmt::Debug for OneTimeToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OneTimeToken").field("token", &"****").field("hash", &self.hash).finish()
    }
}

fn digest(token: &str) -> String {
    encode_hex(&Sha256::digest(token.as_bytes()))
}

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Escrever numa `String` não falha.
        let _infallible = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_64_lowercase_hex_digits_and_never_repeat() {
        let a = OneTimeToken::generate().unwrap();
        let b = OneTimeToken::generate().unwrap();
        assert_eq!(a.as_str().len(), 64);
        assert!(a.as_str().bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
        assert_ne!(a.as_str(), b.as_str());
        assert_ne!(a.hash(), a.as_str());
    }

    #[test]
    fn hash_of_matches_the_stored_hash_and_rejects_other_shapes() {
        let token = OneTimeToken::generate().unwrap();
        assert_eq!(OneTimeToken::hash_of(token.as_str()).as_deref(), Some(token.hash()));
        let upper = token.as_str().to_uppercase();
        let short = &token.as_str()[..63];
        let long = format!("{}0", token.as_str());
        for bad in ["", "abc", upper.as_str(), short, long.as_str(), &"g".repeat(64), &"é".repeat(32)] {
            assert_eq!(OneTimeToken::hash_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn sha256_of_a_known_token() {
        let token = "0".repeat(64);
        assert_eq!(
            OneTimeToken::hash_of(&token).unwrap(),
            "60e05bd1b195af2f94112fa7197a5c88289058840ce7c6df9693756bc6250f55"
        );
    }

    #[test]
    fn debug_never_shows_the_token() {
        let token = OneTimeToken::generate().unwrap();
        let shown = format!("{token:?}");
        assert!(!shown.contains(token.as_str()) && shown.contains("****"), "{shown}");
    }
}
