//! O serviço `disk`: um arquivo por chave sob `storage.root`, gravado por renomeação atômica.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::{StorageError, StorageKey};

/// Pasta das gravações em andamento, dentro da raiz (a renomeação precisa do mesmo disco).
const TMP_DIR: &str = ".rors-tmp";

/// Idade a partir da qual uma sobra em `.rors-tmp/` não pode ser gravação em andamento: nem o
/// maior arquivo aceito leva um dia para ser escrito. Outro processo com a mesma raiz (a troca
/// blue/green do `rors-proxy`, várias instâncias num volume) pode estar gravando agora, por isso
/// as recentes ficam.
pub(crate) const STALE_TMP_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Teto de entradas examinadas por boot, para uma pasta enorme não atrasar a subida; o que
/// sobrar fica para o próximo boot.
pub(crate) const MAX_TMP_SWEEP: usize = 10_000;

pub(crate) struct Disk {
    root: PathBuf,
}

impl Disk {
    /// Confere `root` (relativa a `project` ou absoluta, sem `..`) e cria a pasta.
    pub(crate) fn open(project: &Path, root: &str) -> Result<Self, StorageError> {
        let invalid = |msg: &str| StorageError::Config(format!("`storage.root = \"{root}\"` {msg}"));
        if root.trim().is_empty() {
            return Err(invalid("está vazia; use uma pasta como `storage`"));
        }
        let path = Path::new(root);
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(invalid("não pode ter `..`; use um caminho absoluto para sair do projeto"));
        }
        let root = if path.is_absolute() { path.to_path_buf() } else { project.join(path) };
        std::fs::create_dir_all(root.join(TMP_DIR))
            .map_err(|e| invalid(&format!("não pôde ser criada ({:?}); confira as permissões", e.kind())))?;
        let disk = Self { root };
        let removed = disk.sweep_stale_tmp(SystemTime::now());
        if removed > 0 {
            tracing::info!(removed, "storage: sobras de gravações interrompidas removidas de `.rors-tmp/`");
        }
        Ok(disk)
    }

    /// Apaga de `.rors-tmp/` os arquivos mais velhos que [`STALE_TMP_AFTER`], sobras de um
    /// processo que caiu no meio de um `put`. Melhor esforço: o que não puder ser lido ou apagado
    /// fica, sem impedir o boot. Devolve quantos apagou.
    pub(crate) fn sweep_stale_tmp(&self, now: SystemTime) -> usize {
        let Ok(entries) = std::fs::read_dir(self.root.join(TMP_DIR)) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.take(MAX_TMP_SWEEP).flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let age = meta.modified().ok().and_then(|at| now.duration_since(at).ok());
            if meta.is_file()
                && age.is_some_and(|age| age >= STALE_TMP_AFTER)
                && std::fs::remove_file(entry.path()).is_ok()
            {
                removed += 1;
            }
        }
        removed
    }

    fn path(&self, key: &StorageKey) -> PathBuf {
        let mut path = self.root.clone();
        path.extend(key.segments());
        path
    }

    pub(crate) async fn put(&self, key: &StorageKey, bytes: &[u8]) -> Result<(), StorageError> {
        let io = |kind| StorageError::Io { action: "gravar", key: key.to_string(), kind };
        let target = self.path(key);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| io(e.kind()))?;
        }
        let tmp = self.root.join(TMP_DIR).join(uuid::Uuid::now_v7().to_string());
        if let Err(e) = tokio::fs::write(&tmp, bytes).await {
            // Sem o arquivo temporário, nada a desfazer além de tentar apagá-lo.
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io(e.kind()));
        }
        if let Err(e) = tokio::fs::rename(&tmp, &target).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io(e.kind()));
        }
        Ok(())
    }

    pub(crate) async fn get(&self, key: &StorageKey, limit: u64) -> Result<Option<bytes::Bytes>, StorageError> {
        let io = |kind| StorageError::Io { action: "ler", key: key.to_string(), kind };
        let path = self.path(key);
        let meta = match tokio::fs::metadata(&path).await {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e.kind())),
        };
        if meta.len() > limit {
            return Err(StorageError::TooLarge { key: key.to_string(), size: meta.len(), limit });
        }
        match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(Some(bytes.into())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e.kind())),
        }
    }

    pub(crate) async fn delete(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match tokio::fs::remove_file(self.path(key)).await {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StorageError::Io { action: "apagar", key: key.to_string(), kind: e.kind() }),
        }
    }

    pub(crate) async fn exists(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match tokio::fs::metadata(self.path(key)).await {
            Ok(meta) => Ok(meta.is_file()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StorageError::Io { action: "consultar", key: key.to_string(), kind: e.kind() }),
        }
    }
}
