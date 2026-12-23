use rors_core::config::ConfigLoader;

use super::*;

/// O `Config` de um projeto em `dir`, no ambiente `env`, com as variáveis dadas.
fn config(dir: &tempfile::TempDir, env: &str, vars: Vec<(&str, String)>) -> Result<Config, String> {
    ConfigLoader::new(dir.path()).env(env).env_vars(vars).load().map_err(|e| e.to_string())
}

fn storage(dir: &tempfile::TempDir, env: &str, vars: Vec<(&str, String)>) -> Result<Storage, String> {
    Storage::from_config(&config(dir, env, vars)?).map_err(|e| e.to_string())
}

fn key(text: &str) -> StorageKey {
    StorageKey::new(text).expect("chave de teste")
}

#[tokio::test]
async fn disk_keeps_files_under_the_root_and_round_trips_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).expect("disk por padrão");
    let k = key("relatorios/2026/vendas.csv");
    assert!(!store.exists(&k).await.unwrap());
    assert_eq!(store.get(&k).await.unwrap(), None);

    assert_eq!(store.put(&k, "a,b\n1,2\n").await.unwrap(), 8);
    assert!(dir.path().join("storage/relatorios/2026/vendas.csv").is_file(), "sob `storage.root`");
    assert!(store.exists(&k).await.unwrap());
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"a,b\n1,2\n"[..]));

    store.put(&k, Bytes::from_static(b"novo")).await.unwrap();
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"novo"[..]), "substitui");
    let leftovers = std::fs::read_dir(dir.path().join("storage/.rors-tmp")).unwrap().count();
    assert_eq!(leftovers, 0, "nenhuma gravação pela metade fica para trás");

    assert!(store.delete(&k).await.unwrap());
    assert!(!store.delete(&k).await.unwrap(), "apagar de novo devolve `false`");
    assert!(!store.exists(&k).await.unwrap());
}

#[tokio::test]
async fn an_absolute_root_is_used_as_is() {
    let project = tempfile::tempdir().unwrap();
    let volume = tempfile::tempdir().unwrap();
    let root = volume.path().join("arquivos").to_string_lossy().into_owned();
    let store = storage(&project, "production", vec![("RORS__STORAGE__ROOT", root.clone())]).unwrap();
    store.put(&key("a.txt"), "x").await.unwrap();
    assert!(std::path::Path::new(&root).join("a.txt").is_file());
}

#[tokio::test]
async fn objects_above_the_limit_are_refused_before_writing_and_on_reading() {
    let dir = tempfile::tempdir().unwrap();
    let vars = || vec![("RORS__STORAGE__MAX_OBJECT_BYTES", "4".to_owned())];
    let store = storage(&dir, "production", vars()).unwrap();
    let err = store.put(&key("grande.bin"), "12345").await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003") && err.contains("5 bytes"), "{err}");
    assert!(!dir.path().join("storage/grande.bin").exists(), "nada foi gravado");

    std::fs::write(dir.path().join("storage/externo.bin"), "123456").unwrap();
    let err = store.get(&key("externo.bin")).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
}

#[tokio::test]
async fn memory_works_only_in_local_environments() {
    let dir = tempfile::tempdir().unwrap();
    let memory = || vec![("RORS__STORAGE__SERVICE", "memory".to_owned())];
    let store = storage(&dir, "test", memory()).unwrap();
    let k = key("a/b");
    store.put(&k, "oi").await.unwrap();
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"oi"[..]));
    assert!(store.exists(&k).await.unwrap() && store.delete(&k).await.unwrap());
    assert!(!dir.path().join("storage/a").exists(), "a memória não toca o disco");

    let err = storage(&dir, "production", memory()).unwrap_err();
    assert!(err.contains("RORS-STOR-001") && err.contains("memory"), "{err}");
}

#[test]
fn invalid_settings_stop_the_boot() {
    let dir = tempfile::tempdir().unwrap();
    for (key, value, expected) in [
        ("RORS__STORAGE__SERVICE", "s3", "não existe"),
        ("RORS__STORAGE__ROOT", "", "vazia"),
        ("RORS__STORAGE__ROOT", "../fora", "`..`"),
        ("RORS__STORAGE__MAX_OBJECT_BYTES", "0", "entre 1"),
        ("RORS__STORAGE__MAX_OBJECT_BYTES", "6000000000", "entre 1"),
    ] {
        let err = storage(&dir, "production", vec![(key, value.to_owned())]).unwrap_err();
        assert!(err.contains("RORS-STOR-001") && err.contains(expected), "{key}={value}: {err}");
    }
}

#[test]
fn errors_name_the_key_never_the_path_on_disk() {
    let err = StorageError::Io { action: "gravar", key: "a/b".into(), kind: std::io::ErrorKind::PermissionDenied };
    let text = err.to_string();
    assert!(text.contains("RORS-STOR-004") && text.contains("`a/b`") && text.contains("permission denied"), "{text}");
    assert!(!text.contains("storage/") && !text.contains(".rors-tmp"), "{text}");
}

#[test]
fn the_boot_sweeps_only_stale_leftovers_of_interrupted_writes() {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path().join("storage/.rors-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let day_ago = std::time::SystemTime::now() - disk::STALE_TMP_AFTER - std::time::Duration::from_secs(60);
    let stale = std::fs::File::create(tmp.join("velha")).unwrap();
    stale.set_modified(day_ago).unwrap();
    std::fs::write(tmp.join("em-andamento"), "outro processo grava agora").unwrap();
    std::fs::create_dir(tmp.join("pasta")).unwrap();
    std::fs::write(dir.path().join("storage/guardado.txt"), "fica").unwrap();

    storage(&dir, "production", vec![]).expect("boot");

    assert!(!tmp.join("velha").exists(), "a sobra de mais de um dia sai");
    assert!(tmp.join("em-andamento").exists(), "a recente pode ser de outro processo");
    assert!(tmp.join("pasta").is_dir(), "só arquivos");
    assert!(dir.path().join("storage/guardado.txt").exists(), "fora de `.rors-tmp/` nada muda");
}
