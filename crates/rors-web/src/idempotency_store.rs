//! Porta do armazenamento compartilhado da `Idempotency-Key` (ADR 0202): com ela, a repetição
//! que cai em outra instância também recebe a resposta guardada. O padrão continua em memória,
//! por processo; `web.idempotency.store = "database"` usa o `DbIdempotencyStore` do
//! `rors::idempotency`, e a aplicação pode registrar outro com
//! `.provide::<dyn IdempotencyStore>(..)`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// Resultado assíncrono do armazenamento.
pub type IdempotencyFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, IdempotencyStoreError>> + Send + 'a>>;

/// Falha do armazenamento (banco fora do ar, tabela ausente). Vai para o log; o cliente recebe
/// `503` (`RORS-WEB-009`) e repete depois.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyStoreError(String);

impl IdempotencyStoreError {
    /// Erro com a descrição `message` (vai para o log, não para a resposta).
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for IdempotencyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for IdempotencyStoreError {}

/// Uma resposta guardada: status, cabeçalhos (sem `Set-Cookie`) e corpo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub status: u16,
    /// Nome e valor de cada cabeçalho, na ordem da resposta.
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}

/// O que o armazenamento encontrou para a chave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// A chave era livre (ou tinha vencido) e agora é desta requisição: ela executa.
    Claimed,
    /// Outra requisição com a chave está executando (`409`, `RORS-WEB-006`).
    Running,
    /// A chave foi usada com outro corpo (`422`, `RORS-WEB-007`).
    Mismatch,
    /// A resposta guardada, devolvida sem executar.
    Done(StoredResponse),
}

/// Onde as chaves e as respostas ficam quando são compartilhadas entre instâncias.
///
/// `scope` e `request` são SHA-256 em hexadecimal: o do método, caminho, chave e credenciais do
/// cliente, e o do corpo. O armazenamento nunca vê a chave nem as credenciais.
pub trait IdempotencyStore: fmt::Debug + Send + Sync + 'static {
    /// Reserva `scope` para esta requisição, de forma atômica entre instâncias. Uma reserva em
    /// execução vale por `lease` (uma instância que caiu no meio não trava a chave); uma
    /// resposta guardada, até o prazo dado em [`complete`](Self::complete).
    fn claim<'a>(&'a self, scope: &'a str, request: &'a str, lease: Duration) -> IdempotencyFuture<'a, Claim>;
    /// Guarda a resposta de `scope` por `ttl`.
    fn complete<'a>(&'a self, scope: &'a str, response: &'a StoredResponse, ttl: Duration)
    -> IdempotencyFuture<'a, ()>;
    /// Libera `scope` se ainda estiver em execução (a requisição foi cortada ou deu `5xx`).
    fn release<'a>(&'a self, scope: &'a str) -> IdempotencyFuture<'a, ()>;
}
