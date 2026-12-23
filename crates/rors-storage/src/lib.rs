//! Arquivos guardados pela aplicação (ADR 0431): `.storage()` no boot, `ctx.storage()` nas
//! actions e nos jobs, chaves validadas ([`StorageKey`]) e os serviços `disk` e `memory`.
//!
//! ```ignore
//! use rors::storage::{CtxStorageExt as _, StorageKey};
//!
//! let key = StorageKey::generate("relatorios")?;
//! ctx.storage().put(&key, csv.into_bytes()).await?;
//! let de_volta = ctx.storage().get(&key).await?; // Option<Bytes>
//! ```

mod disk;
mod key;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use bytes::Bytes;
use rors_core::{Config, Ctx, Services};

pub use key::{MAX_KEY_BYTES, StorageKey};

/// Maior valor aceito em `storage.max_object_bytes`: 5 GiB.
pub const MAX_OBJECT_BYTES_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

/// Erro do serviço de arquivos.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StorageError {
    /// `[storage]` inválida (`RORS-STOR-001`); a aplicação não sobe.
    #[error("[RORS-STOR-001] {0}")]
    Config(String),
    /// Chave fora do formato (`RORS-STOR-002`).
    #[error(
        "[RORS-STOR-002] chave de arquivo inválida: {0}; use `StorageKey::generate(\"prefixo\")` ou segmentos com \
         letras ASCII, dígitos, `.`, `_` e `-`"
    )]
    InvalidKey(String),
    /// Arquivo acima de `storage.max_object_bytes` (`RORS-STOR-003`).
    #[error("[RORS-STOR-003] o arquivo `{key}` tem {size} bytes, acima de `storage.max_object_bytes` ({limit})")]
    TooLarge { key: String, size: u64, limit: u64 },
    /// O serviço falhou (`RORS-STOR-004`). A mensagem leva a chave, nunca o caminho no disco.
    #[error("[RORS-STOR-004] não foi possível {action} o arquivo `{key}`: {kind}")]
    Io { action: &'static str, key: String, kind: std::io::ErrorKind },
}

/// O serviço de arquivos registrado por `.storage()`.
pub struct Storage {
    backend: Backend,
    max_object_bytes: u64,
}

enum Backend {
    Disk(disk::Disk),
    Memory(Mutex<BTreeMap<StorageKey, Bytes>>),
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let service = match self.backend {
            Backend::Disk(_) => "disk",
            Backend::Memory(_) => "memory",
        };
        f.debug_struct("Storage").field("service", &service).field("max_object_bytes", &self.max_object_bytes).finish()
    }
}

impl Storage {
    /// Monta o serviço de `[storage]`, criando a pasta do `disk`.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-001`: serviço desconhecido, `memory` fora de `development` e `test`, `root`
    /// vazia ou com `..`, pasta que não pode ser criada ou limite fora da faixa.
    pub fn from_config(config: &Config) -> Result<Self, StorageError> {
        let section = &config.framework().storage;
        if !(1..=MAX_OBJECT_BYTES_LIMIT).contains(&section.max_object_bytes) {
            return Err(StorageError::Config(format!(
                "`storage.max_object_bytes = {}` precisa ficar entre 1 e {MAX_OBJECT_BYTES_LIMIT} (5 GiB)",
                section.max_object_bytes
            )));
        }
        let backend = match section.service.as_str() {
            "disk" => Backend::Disk(disk::Disk::open(config.root(), &section.root)?),
            "memory" if matches!(config.env(), "development" | "test") => Backend::Memory(Mutex::default()),
            "memory" => {
                return Err(StorageError::Config(format!(
                    "`storage.service = \"memory\"` perde os arquivos ao reiniciar e só vale em `development` e `test` \
                     (ambiente `{}`); use `disk`",
                    config.env()
                )));
            }
            other => {
                return Err(StorageError::Config(format!(
                    "`storage.service = \"{other}\"` não existe; use `disk` ou `memory`"
                )));
            }
        };
        Ok(Self { backend, max_object_bytes: section.max_object_bytes })
    }

    /// O maior arquivo aceito, em bytes.
    pub fn max_object_bytes(&self) -> u64 {
        self.max_object_bytes
    }

    /// Guarda `bytes` em `key`, substituindo o que houver. A gravação é atômica: quem lê vê o
    /// arquivo antigo ou o novo inteiro, nunca um pedaço. Devolve o tamanho gravado.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` acima de `storage.max_object_bytes`, sem gravar nada; `RORS-STOR-004` se
    /// o serviço falhar.
    pub async fn put(&self, key: &StorageKey, bytes: impl Into<Bytes>) -> Result<u64, StorageError> {
        let bytes = bytes.into();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.check_size(key, size)?;
        match &self.backend {
            Backend::Disk(disk) => disk.put(key, &bytes).await?,
            Backend::Memory(map) => {
                map.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone(), bytes);
            }
        }
        Ok(size)
    }

    /// O conteúdo de `key`, ou `None` se não existe.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-003` para um arquivo acima de `storage.max_object_bytes`; `RORS-STOR-004` se o
    /// serviço falhar.
    pub async fn get(&self, key: &StorageKey) -> Result<Option<Bytes>, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.get(key, self.max_object_bytes).await,
            Backend::Memory(map) => Ok(map.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned()),
        }
    }

    /// Apaga `key`. Devolve `false` se não existia.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-004` se o serviço falhar.
    pub async fn delete(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.delete(key).await,
            Backend::Memory(map) => Ok(map.lock().unwrap_or_else(PoisonError::into_inner).remove(key).is_some()),
        }
    }

    /// Se `key` existe.
    ///
    /// # Errors
    ///
    /// `RORS-STOR-004` se o serviço falhar.
    pub async fn exists(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match &self.backend {
            Backend::Disk(disk) => disk.exists(key).await,
            Backend::Memory(map) => Ok(map.lock().unwrap_or_else(PoisonError::into_inner).contains_key(key)),
        }
    }

    fn check_size(&self, key: &StorageKey, size: u64) -> Result<(), StorageError> {
        if size > self.max_object_bytes {
            return Err(StorageError::TooLarge { key: key.to_string(), size, limit: self.max_object_bytes });
        }
        Ok(())
    }
}

/// Gancho de boot de `.storage()`: confere `[storage]` e registra o [`Storage`].
///
/// # Errors
///
/// `RORS-STOR-001`; o boot falha.
pub fn install(config: &Config, services: &mut Services) -> Result<(), StorageError> {
    services.insert(Arc::new(Storage::from_config(config)?));
    Ok(())
}

/// Acesso ao serviço de arquivos a partir do contexto: `ctx.storage()`.
pub trait CtxStorageExt {
    /// O [`Storage`] registrado por `.storage()` no boot.
    ///
    /// # Panics
    ///
    /// Se a aplicação não chamou `.storage()` em `App::builder()` (`RORS-STOR-005`).
    fn storage(&self) -> Arc<Storage>;
}

impl CtxStorageExt for Ctx {
    #[expect(clippy::panic, reason = "contrato documentado em # Panics, como `Ctx::get`")]
    fn storage(&self) -> Arc<Storage> {
        self.try_get::<Storage>().unwrap_or_else(|| panic!("{MISSING}"))
    }
}

const MISSING: &str = "[RORS-STOR-005] `ctx.storage()` sem o serviço: chame `.storage()` em `App::builder()`";

#[cfg(test)]
mod tests;
