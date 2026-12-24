//! O serviço `disk`: um arquivo por chave sob `storage.root`, gravado por renomeação atômica.

use std::collections::BinaryHeap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::{StorageError, StorageKey, StoredFile};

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
        let mut pending = self.begin(key).await?;
        pending.write(bytes).await?;
        pending.commit().await
    }

    /// Abre a gravação de `key` num arquivo de `.rors-tmp/`; nada aparece em `key` até o
    /// [`Pending::commit`].
    pub(crate) async fn begin<'k>(&self, key: &'k StorageKey) -> Result<Pending<'k>, StorageError> {
        let target = self.path(key);
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| write_error(key, &e))?;
        }
        let tmp = self.root.join(TMP_DIR).join(uuid::Uuid::now_v7().to_string());
        let file = tokio::fs::File::create(&tmp).await.map_err(|e| write_error(key, &e))?;
        Ok(Pending { key, target, file, tmp: TmpGuard(Some(tmp)) })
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

    /// Abre `key` para ler em pedaços. O tamanho vem do arquivo aberto, não do caminho: um
    /// `put` na mesma chave depois disso não muda o que esta leitura entrega.
    pub(crate) async fn open_file(&self, key: &StorageKey, limit: u64) -> Result<Option<StoredFile>, StorageError> {
        let io = |kind| StorageError::Io { action: "ler", key: key.to_string(), kind };
        let file = match tokio::fs::File::open(self.path(key)).await {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e.kind())),
        };
        let meta = file.metadata().await.map_err(|e| io(e.kind()))?;
        if !meta.is_file() {
            return Ok(None);
        }
        if meta.len() > limit {
            return Err(StorageError::TooLarge { key: key.to_string(), size: meta.len(), limit });
        }
        Ok(Some(StoredFile::disk(file, meta.len(), meta.modified().ok())))
    }

    pub(crate) async fn delete(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match tokio::fs::remove_file(self.path(key)).await {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StorageError::Io { action: "apagar", key: key.to_string(), kind: e.kind() }),
        }
    }

    /// Os arquivos sob `prefix` (os segmentos de uma chave válida, ou nenhum para a raiz) com
    /// chave depois de `after`, em ordem, até `limit` (ADR 0460). Os links simbólicos dentro da
    /// pasta não são seguidos (o caminho até ela segue, como no `get`), um nome que não forma
    /// chave válida (como `.rors-tmp/`) fica de fora, e um arquivo apagado durante a listagem
    /// também.
    pub(crate) async fn list(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<crate::StoredEntry>, StorageError> {
        self.scan(prefix, after, limit, crate::MAX_LIST_SCAN).await
    }

    /// [`Disk::list`] com o teto de entradas percorridas explícito, para os testes.
    pub(crate) async fn scan(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
        max_scan: usize,
    ) -> Result<Vec<crate::StoredEntry>, StorageError> {
        let failed = |e: &std::io::Error| StorageError::List { prefix: prefix.to_owned(), kind: e.kind() };
        let mut start = self.root.clone();
        start.extend(prefix.split('/').filter(|s| !s.is_empty()));
        // As `limit` menores chaves depois de `after`, com a maior no topo: a memória e as
        // consultas de tamanho ficam proporcionais à página, não à pasta.
        let mut best: BinaryHeap<(String, PathBuf)> = BinaryHeap::new();
        let (mut pending, mut scanned) = (vec![(start, prefix.to_owned())], 0_usize);
        while let Some((dir, key_prefix)) = pending.pop() {
            let mut entries = match tokio::fs::read_dir(&dir).await {
                Ok(entries) => entries,
                // A pasta sumiu, ou o prefixo é um arquivo: nada sob ele, como nos outros serviços.
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => continue,
                Err(e) => return Err(failed(&e)),
            };
            while let Some(entry) = entries.next_entry().await.map_err(|e| failed(&e))? {
                scanned += 1;
                if scanned > max_scan {
                    return Err(StorageError::ListTooLarge { prefix: prefix.to_owned() });
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
                let key = if key_prefix.is_empty() { name } else { format!("{key_prefix}/{name}") };
                let file_type = match entry.file_type().await {
                    Ok(file_type) => file_type,
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(failed(&e)),
                };
                if file_type.is_dir() {
                    // Uma pasta que não forma chave (`.rors-tmp/`, `.rors-uploads/`) não tem
                    // arquivos da aplicação; uma pasta cujas chaves ficam todas antes do cursor,
                    // ou depois da maior guardada com a página cheia, não muda a página.
                    let under = format!("{key}/");
                    let before_cursor = after.is_some_and(|after| under.as_str() < after && !after.starts_with(&under));
                    let past_page =
                        best.len() >= limit && best.peek().is_some_and(|(max, _)| under.as_str() > max.as_str());
                    if StorageKey::check(&key).is_ok() && !before_cursor && !past_page {
                        pending.push((entry.path(), key));
                    }
                } else if file_type.is_file()
                    && after.is_none_or(|after| key.as_str() > after)
                    && StorageKey::check(&key).is_ok()
                    && (best.len() < limit || best.peek().is_some_and(|(max, _)| key < *max))
                {
                    best.push((key, entry.path()));
                    if best.len() > limit {
                        best.pop();
                    }
                }
            }
            tokio::task::yield_now().await;
        }
        let mut found = Vec::with_capacity(best.len());
        for (key, path) in best.into_sorted_vec() {
            let meta = match tokio::fs::symlink_metadata(&path).await {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(failed(&e)),
            };
            if let Ok(key) = StorageKey::new(&key) {
                found.push(crate::StoredEntry { key, size: meta.len(), modified: meta.modified().ok() });
            }
        }
        Ok(found)
    }

    pub(crate) async fn exists(&self, key: &StorageKey) -> Result<bool, StorageError> {
        match tokio::fs::metadata(self.path(key)).await {
            Ok(meta) => Ok(meta.is_file()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(StorageError::Io { action: "consultar", key: key.to_string(), kind: e.kind() }),
        }
    }
}

fn write_error(key: &StorageKey, e: &std::io::Error) -> StorageError {
    StorageError::Io { action: "gravar", key: key.to_string(), kind: e.kind() }
}

/// Uma gravação aberta por [`Disk::begin`].
pub(crate) struct Pending<'k> {
    key: &'k StorageKey,
    target: PathBuf,
    file: tokio::fs::File,
    tmp: TmpGuard,
}

impl Pending<'_> {
    pub(crate) async fn write(&mut self, chunk: &[u8]) -> Result<(), StorageError> {
        use tokio::io::AsyncWriteExt as _;
        self.file.write_all(chunk).await.map_err(|e| write_error(self.key, &e))
    }

    /// Fecha o arquivo e o renomeia para o destino: só aqui ele passa a existir em `key`.
    pub(crate) async fn commit(mut self) -> Result<(), StorageError> {
        use tokio::io::AsyncWriteExt as _;
        self.file.flush().await.map_err(|e| write_error(self.key, &e))?;
        let Some(tmp) = self.tmp.0.as_deref() else {
            return Ok(());
        };
        tokio::fs::rename(tmp, &self.target).await.map_err(|e| write_error(self.key, &e))?;
        self.tmp.0 = None;
        Ok(())
    }
}

/// Apaga o arquivo temporário de uma gravação que não chegou ao `commit`: erro, limite
/// estourado, origem que falhou ou o future descartado no meio (timeout, cliente que saiu).
struct TmpGuard(Option<PathBuf>);

impl Drop for TmpGuard {
    fn drop(&mut self) {
        let Some(tmp) = self.0.take() else { return };
        // Fora de um runtime Tokio não há onde apagar sem bloquear; a sobra sai na limpeza do
        // boot (ADR 0432).
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            // Melhor esforço: o arquivo pode já ter sumido, e uma falha aqui também cai na
            // limpeza do boot.
            drop(runtime.spawn_blocking(move || std::fs::remove_file(tmp)));
        }
    }
}
