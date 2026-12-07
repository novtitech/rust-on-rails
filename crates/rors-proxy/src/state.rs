//! O upstream ativo de cada app, gravado em disco para sobreviver a reinícios.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct State {
    pub version: u32,
    pub apps: BTreeMap<String, SocketAddr>,
}

/// Arquivo de estado maior que isto é ignorado.
const MAX_STATE: u64 = 1024 * 1024;

/// Lê o estado; ausente é vazio. Ilegível ou inválido também é vazio, com aviso: um arquivo
/// corrompido não pode derrubar o proxy, e o `proxy.toml` diz o upstream inicial.
pub(crate) fn load(path: &Path) -> State {
    let read = || -> Result<Option<State>, String> {
        let meta = match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        if meta.len() > MAX_STATE {
            return Err("arquivo grande demais".into());
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map(Some).map_err(|e| e.to_string())
    };
    match read() {
        Ok(state) => state.unwrap_or_default(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "estado do proxy ignorado; usando os upstreams do proxy.toml");
            State::default()
        }
    }
}

/// Grava o estado de forma atômica e durável: arquivo temporário novo (sem seguir link
/// simbólico), `fsync`, `rename` e `fsync` da pasta. Uma queda de energia depois de um `switch`
/// confirmado não desfaz a troca.
pub(crate) async fn save(path: &Path, state: &State) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(state).map_err(std::io::Error::other)?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || save_blocking(&path, &json)).await.map_err(std::io::Error::other)?
}

fn save_blocking(path: &Path, json: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state.json");
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    // Um temporário de uma gravação interrompida (ou um link plantado no lugar) é apagado;
    // `create_new` não segue links.
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&tmp)?;
    file.write_all(json)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    std::fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn state_round_trips_and_bad_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        assert_eq!(load(&path), State::default(), "ausente");

        let mut state = State { version: 1, apps: BTreeMap::new() };
        state.apps.insert("loja".into(), "127.0.0.1:3001".parse().unwrap());
        save(&path, &state).await.unwrap();
        assert_eq!(load(&path), state);
        assert!(!dir.path().join(".state.json.tmp").exists(), "o temporário vira o arquivo");

        std::fs::write(&path, "{ não é json").unwrap();
        assert_eq!(load(&path), State::default(), "corrompido");
    }

    #[tokio::test]
    async fn a_link_planted_at_the_temporary_name_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let victim = dir.path().join("vitima.txt");
        std::fs::write(&victim, "intacto").unwrap();
        std::os::unix::fs::symlink(&victim, dir.path().join(".state.json.tmp")).unwrap();

        save(&path, &State { version: 1, apps: BTreeMap::new() }).await.unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intacto");
        assert_eq!(load(&path).version, 1);
    }
}
