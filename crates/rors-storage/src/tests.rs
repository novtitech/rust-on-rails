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
        ("RORS__STORAGE__SERVICE", "gcs", "use `disk`, `s3` ou `memory`"),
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

/// Uma origem de pedaços para `put_stream`: entrega `chunks` em ordem e, com `then_hang`,
/// fica pendente para sempre depois deles (cliente que parou de mandar).
struct Chunks {
    chunks: std::collections::VecDeque<Result<Bytes, std::io::Error>>,
    then_hang: bool,
}

impl Chunks {
    fn ok(parts: &[&'static str]) -> Self {
        Self { chunks: parts.iter().map(|p| Ok(Bytes::from_static(p.as_bytes()))).collect(), then_hang: false }
    }
}

impl futures_core::Stream for Chunks {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        match self.chunks.pop_front() {
            Some(item) => std::task::Poll::Ready(Some(item)),
            None if self.then_hang => std::task::Poll::Pending,
            None => std::task::Poll::Ready(None),
        }
    }
}

/// Espera o `spawn_blocking` da guarda apagar o temporário, com teto de 2 s.
async fn tmp_entries_settle(dir: &tempfile::TempDir) -> usize {
    let tmp = dir.path().join("storage/.rors-tmp");
    for _ in 0..200 {
        if std::fs::read_dir(&tmp).unwrap().count() == 0 {
            return 0;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    std::fs::read_dir(&tmp).unwrap().count()
}

#[tokio::test]
async fn put_stream_writes_the_chunks_in_order_and_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("uploads/a.csv");
    assert_eq!(store.put_stream(&k, Chunks::ok(&["nome,", "total\n", "bia,3\n"])).await.unwrap(), 17);
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"nome,total\nbia,3\n"[..]));
    assert_eq!(tmp_entries_settle(&dir).await, 0);
}

#[tokio::test]
async fn put_stream_stops_at_the_limit_and_keeps_the_previous_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![("RORS__STORAGE__MAX_OBJECT_BYTES", "8".to_owned())]).unwrap();
    let k = key("a.bin");
    store.put(&k, "antigo").await.unwrap();

    let err = store.put_stream(&k, Chunks::ok(&["12345", "6789", "nunca lido"])).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003") && err.contains("9 bytes"), "para no pedaço que estoura: {err}");
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"antigo"[..]), "o arquivo anterior fica");
    assert_eq!(tmp_entries_settle(&dir).await, 0, "o temporário sai");
}

#[tokio::test]
async fn a_failing_source_writes_nothing_and_keeps_its_error_out_of_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("a.bin");
    let source = Chunks {
        chunks: [Ok(Bytes::from_static(b"meio")), Err(std::io::Error::other("detalhe interno 10.0.0.7"))].into(),
        then_hang: false,
    };
    let err = store.put_stream(&k, source).await.unwrap_err();
    let text = err.to_string();
    assert!(text.contains("RORS-STOR-006") && !text.contains("10.0.0.7"), "{text}");
    let cause = std::error::Error::source(&err).map(ToString::to_string);
    assert_eq!(cause.as_deref(), Some("detalhe interno 10.0.0.7"), "a causa fica para o log");
    assert!(!store.exists(&k).await.unwrap());
    assert_eq!(tmp_entries_settle(&dir).await, 0);
}

#[tokio::test]
async fn a_put_stream_dropped_midway_leaves_no_leftover() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("a.bin");
    let hanging = Chunks { chunks: [Ok(Bytes::from_static(b"metade"))].into(), then_hang: true };
    let cut = tokio::time::timeout(std::time::Duration::from_millis(50), store.put_stream(&k, hanging)).await;
    assert!(cut.is_err(), "a origem nunca termina");
    assert!(!store.exists(&k).await.unwrap());
    assert_eq!(tmp_entries_settle(&dir).await, 0, "a guarda apaga o temporário do future descartado");
}

#[tokio::test]
async fn put_stream_in_memory_honours_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let vars =
        vec![("RORS__STORAGE__SERVICE", "memory".to_owned()), ("RORS__STORAGE__MAX_OBJECT_BYTES", "4".to_owned())];
    let store = storage(&dir, "test", vars).unwrap();
    let k = key("a");
    assert_eq!(store.put_stream(&k, Chunks::ok(&["ab", "cd"])).await.unwrap(), 4);
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"abcd"[..]));
    let err = store.put_stream(&k, Chunks::ok(&["abc", "de"])).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"abcd"[..]), "o anterior fica");
}

/// Junta os pedaços de um `ObjectStream`, guardando o tamanho de cada um.
async fn drain(mut stream: ObjectStream) -> (Vec<usize>, Vec<u8>, Option<std::io::ErrorKind>) {
    let (mut sizes, mut all) = (Vec::new(), Vec::new());
    loop {
        let next = std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_next(cx)).await;
        match next {
            None => return (sizes, all, None),
            Some(Ok(chunk)) => {
                sizes.push(chunk.len());
                all.extend_from_slice(&chunk);
            }
            Some(Err(e)) => return (sizes, all, Some(e.kind())),
        }
    }
}

use futures_core::Stream as _;

#[tokio::test]
async fn open_reads_the_file_in_bounded_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("grande.bin");
    let content: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    store.put(&k, content.clone()).await.unwrap();

    let file = store.open(&k).await.unwrap().expect("existe");
    assert_eq!(file.len(), 150_000);
    let (sizes, all, err) = drain(file.into_stream()).await;
    assert_eq!(err, None);
    assert_eq!(sizes, [65_536, 65_536, 18_928], "pedaços de 64 KiB, nunca o arquivo inteiro");
    assert_eq!(all, content);
    assert!(store.open(&key("nao/existe")).await.unwrap().is_none());
}

#[tokio::test]
async fn a_put_during_a_read_does_not_change_what_the_read_returns() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("a.txt");
    store.put(&k, "versão antiga").await.unwrap();
    let file = store.open(&k).await.unwrap().unwrap();
    store.put(&k, "versão nova, mais longa").await.unwrap();
    let (_, all, err) = drain(file.into_stream()).await;
    assert_eq!((all.as_slice(), err), ("versão antiga".as_bytes(), None));
}

#[tokio::test]
async fn a_file_cut_short_from_outside_ends_in_an_error_not_in_success() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("a.bin");
    store.put(&k, vec![7u8; 100_000]).await.unwrap();
    let file = store.open(&k).await.unwrap().unwrap();
    std::fs::OpenOptions::new().write(true).open(dir.path().join("storage/a.bin")).unwrap().set_len(10).unwrap();
    let (_, all, err) = drain(file.into_stream()).await;
    assert_eq!(err, Some(std::io::ErrorKind::UnexpectedEof), "{} bytes lidos", all.len());
}

#[tokio::test]
async fn open_honours_the_limit_and_works_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![("RORS__STORAGE__MAX_OBJECT_BYTES", "4".to_owned())]).unwrap();
    std::fs::write(dir.path().join("storage/externo.bin"), "123456").unwrap();
    let err = store.open(&key("externo.bin")).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");

    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    memory.put(&key("m"), "oi").await.unwrap();
    let file = memory.open(&key("m")).await.unwrap().unwrap();
    assert_eq!(file.len(), 2);
    assert_eq!(drain(file.into_stream()).await.1, b"oi");
    memory.put(&key("vazio"), "").await.unwrap();
    let empty = memory.open(&key("vazio")).await.unwrap().unwrap();
    assert!(empty.is_empty());
    assert_eq!(drain(empty.into_stream()).await.0, Vec::<usize>::new(), "sem pedaço vazio");
}

#[tokio::test]
async fn open_reports_when_the_file_was_last_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    store.put(&key("a"), "x").await.unwrap();
    let on_disk = std::fs::metadata(dir.path().join("storage/a")).unwrap().modified().unwrap();
    assert_eq!(store.open(&key("a")).await.unwrap().unwrap().modified(), Some(on_disk));

    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    let before = std::time::SystemTime::now();
    memory.put(&key("m"), "x").await.unwrap();
    let modified = memory.open(&key("m")).await.unwrap().unwrap().modified().expect("hora do put");
    assert!(modified >= before && modified <= std::time::SystemTime::now());
}

#[tokio::test]
async fn a_range_reads_only_its_bytes_on_disk_and_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let content: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let disk = storage(&dir, "production", vec![]).unwrap();
    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    for store in [&disk, &memory] {
        store.put(&key("a.bin"), content.clone()).await.unwrap();
        for (start, end) in [(0u64, 0u64), (150_000, 199_999), (65_530, 65_545), (7, 131_080)] {
            let file = store.open(&key("a.bin")).await.unwrap().unwrap();
            let (_, all, err) = drain(file.into_range(start..=end).await.unwrap()).await;
            assert_eq!(err, None);
            let expected = content.get(usize::try_from(start).unwrap()..=usize::try_from(end).unwrap()).unwrap();
            assert_eq!(all, expected, "{start}..={end}");
        }
    }
}

/// Pedaços que chegam um de cada vez, com uma espera (`Pending`) antes de cada um, como na
/// rede: o `multer` lê adiante só o que já chegou.
struct Trickle {
    chunks: std::collections::VecDeque<Bytes>,
    waited: bool,
}

impl futures_core::Stream for Trickle {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        if !self.waited {
            self.waited = true;
            cx.waker().wake_by_ref();
            return std::task::Poll::Pending;
        }
        self.waited = false;
        std::task::Poll::Ready(self.chunks.pop_front().map(Ok))
    }
}

/// Um formulário com o campo `file` de `size` bytes, em pedaços de 64 KiB que chegam aos
/// poucos e sem `Content-Length`: o limite de corpo só aparece no meio do arquivo.
async fn streamed_form(size: usize) -> rors_web::Multipart {
    use axum::extract::FromRequest as _;
    let mut body = b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.bin\"\r\n\r\n".to_vec();
    body.extend(std::iter::repeat_n(b'x', size));
    body.extend_from_slice(b"\r\n--b--\r\n");
    let chunks = Trickle { chunks: body.chunks(64 * 1024).map(Bytes::copy_from_slice).collect(), waited: false };
    let req = axum::http::Request::post("/")
        .header("content-type", "multipart/form-data; boundary=b")
        .body(axum::body::Body::from_stream(chunks))
        .unwrap();
    rors_web::Multipart::from_request(req, &()).await.unwrap()
}

#[tokio::test]
async fn put_upload_turns_a_body_over_the_limit_mid_file_into_413() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    // 2,2 MB: acima dos 2 MiB padrão do corpo, abaixo dos 25 MiB de `storage.max_object_bytes`.
    let mut form = streamed_form(2_200_000).await;
    let part = form.next_part().await.unwrap().expect("a parte do arquivo");
    let err = store.put_upload("uploads", part).await.unwrap_err();
    assert_eq!((err.status().as_u16(), err.code()), (413, "RORS-WEB-413"));
    assert!(err.detail().contains("corpo"), "{}", err.detail());
    let stored = std::fs::read_dir(dir.path().join("storage/uploads")).map_or(0, Iterator::count);
    assert_eq!(stored, 0, "nada foi gravado");
    assert_eq!(tmp_entries_settle(&dir).await, 0, "nem sobra em `.rors-tmp/`");

    let mut small = streamed_form(10).await;
    let upload = store.put_upload("uploads", small.next_part().await.unwrap().unwrap()).await.unwrap();
    assert_eq!((upload.size, upload.file_name.as_deref()), (10, Some("a.bin")));
    assert!(upload.key.as_str().starts_with("uploads/"));
}

/// Um formulário com o campo `file` (`file_name`, `content_type` e `content`), em pedaços de 3
/// bytes: os primeiros bytes do arquivo chegam em vários pedaços.
async fn file_form(file_name: &str, content_type: &str, content: &[u8]) -> rors_web::Multipart {
    use axum::extract::FromRequest as _;
    let mut body = format!(
        "--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {content_type}\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(content);
    body.extend_from_slice(b"\r\n--b--\r\n");
    let chunks = Trickle { chunks: body.chunks(3).map(Bytes::copy_from_slice).collect(), waited: false };
    let req = axum::http::Request::post("/")
        .header("content-type", "multipart/form-data; boundary=b")
        .body(axum::body::Body::from_stream(chunks))
        .unwrap();
    rors_web::Multipart::from_request(req, &()).await.unwrap()
}

const PDF: &[u8] = b"%PDF-1.7\n%ficticio\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0conteudo ficticio";

#[tokio::test]
async fn put_upload_as_takes_only_the_accepted_kinds_by_their_first_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let both = [FileKind::Pdf, FileKind::Png];

    // O conteúdo vence o nome e o tipo declarados: a chave leva a extensão do tipo real.
    let mut form = file_form("Contrato.PNG", "image/png", PDF).await;
    let upload = store.put_upload_as("contratos", form.next_part().await.unwrap().unwrap(), &both).await.unwrap();
    assert!(upload.key.as_str().starts_with("contratos/") && upload.key.as_str().ends_with(".pdf"), "{:?}", upload.key);
    assert_eq!((upload.kind, upload.size), (Some(FileKind::Pdf), PDF.len() as u64));
    assert_eq!(upload.content_type.as_deref(), Some("image/png"), "o declarado fica, só para mostrar");
    assert_eq!(store.get(&upload.key).await.unwrap().unwrap().as_ref(), PDF, "o arquivo inteiro, sem perder a cabeça");

    // Um SVG que se diz PNG, um JPEG e um arquivo vazio: `415`, sem gravar nada.
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
    for (name, content, accept, message) in [
        ("foto.png", &svg[..], &[FileKind::Png][..], "O conteúdo do arquivo não é PNG: envie um arquivo PNG."),
        ("foto.pdf", JPEG, &both[..], "O conteúdo do arquivo não é de um tipo aceito: envie PDF ou PNG."),
        ("vazio.pdf", b"", &both[..], "envie PDF ou PNG"),
        ("x.gif", JPEG, &[FileKind::Pdf, FileKind::Png, FileKind::Gif][..], "envie PDF, PNG ou GIF."),
    ] {
        let mut form = file_form(name, "image/png", content).await;
        let err = store.put_upload_as("fotos", form.next_part().await.unwrap().unwrap(), accept).await.unwrap_err();
        assert_eq!((err.status().as_u16(), err.code()), (415, "RORS-WEB-415"), "{name}");
        assert!(err.detail().contains(message) && !err.detail().contains(name), "{name}: {}", err.detail());
    }
    assert!(!dir.path().join("storage/fotos").exists(), "nada foi gravado");

    // Sem lista, o `put_upload` aceita tudo, mantém a extensão do nome e informa o tipo real.
    let mut form = file_form("foto.bin", "application/octet-stream", JPEG).await;
    let upload = store.put_upload("fotos", form.next_part().await.unwrap().unwrap()).await.unwrap();
    assert!(upload.key.as_str().ends_with(".bin"));
    assert_eq!(upload.kind, Some(FileKind::Jpeg));
    assert_eq!(store.get(&upload.key).await.unwrap().unwrap().as_ref(), JPEG);
    let mut form = file_form("vazio.txt", "text/plain", b"").await;
    let upload = store.put_upload("fotos", form.next_part().await.unwrap().unwrap()).await.unwrap();
    assert_eq!((upload.size, upload.kind), (0, None));
}

/// Um formulário a partir do corpo bruto: `lead` num pedaço só e `body` em pedaços de 1 byte.
async fn raw_form(lead: Vec<u8>, body: Vec<u8>) -> rors_web::Multipart {
    use axum::extract::FromRequest as _;
    let mut pieces: std::collections::VecDeque<Bytes> = body.chunks(1).map(Bytes::copy_from_slice).collect();
    if !lead.is_empty() {
        pieces.push_front(Bytes::from(lead));
    }
    let chunks = Trickle { chunks: pieces, waited: false };
    let req = axum::http::Request::post("/")
        .header("content-type", "multipart/form-data; boundary=b")
        .body(axum::body::Body::from_stream(chunks))
        .unwrap();
    rors_web::Multipart::from_request(req, &()).await.unwrap()
}

/// A parte que falha antes de completar os primeiros 12 bytes: `400` se o corpo foi cortado,
/// `413` se passou do limite da action, e nada é gravado (ADR 0456).
#[tokio::test]
async fn a_part_that_fails_inside_its_first_bytes_keeps_the_status_and_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let header = b"--b\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.pdf\"\r\n\r\n".to_vec();

    let mut cut = header.clone();
    cut.extend_from_slice(b"%PD");
    let mut form = raw_form(Vec::new(), cut).await;
    let err =
        store.put_upload_as("cortes", form.next_part().await.unwrap().unwrap(), &[FileKind::Pdf]).await.unwrap_err();
    assert_eq!((err.status().as_u16(), err.code()), (400, "RORS-WEB-400"), "{}", err.detail());

    // Um preâmbulo antes da primeira fronteira empurra o arquivo para perto do limite de 2 MiB:
    // ele estoura 5 bytes depois do começo do arquivo.
    let limit = 2 * 1024 * 1024;
    let preamble = vec![b'p'; limit - 5 - 2 - header.len()];
    let mut body = b"\r\n".to_vec();
    body.extend_from_slice(&header);
    body.extend_from_slice(b"%PDF-1.7 e mais um pouco do arquivo");
    body.extend_from_slice(b"\r\n--b--\r\n");
    let mut form = raw_form(preamble, body).await;
    let part = form.next_part().await.unwrap().unwrap();
    let err = store.put_upload_as("cortes", part, &[FileKind::Pdf]).await.unwrap_err();
    assert_eq!((err.status().as_u16(), err.code()), (413, "RORS-WEB-413"), "{}", err.detail());
    assert!(!dir.path().join("storage/cortes").exists(), "nada foi gravado");
}

/// Um stream que entra em pânico se for lido depois do fim, como o contrato de `Stream` permite.
struct EndsOnce {
    chunks: std::collections::VecDeque<Bytes>,
    ended: bool,
}

impl futures_core::Stream for EndsOnce {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        assert!(!self.ended, "o stream foi lido depois do fim");
        let next = self.chunks.pop_front();
        self.ended = next.is_none();
        std::task::Poll::Ready(next.map(Ok))
    }
}

/// Um arquivo menor que a assinatura termina na leitura da cabeça: os pedaços lidos voltam
/// inteiros, na ordem, sem cópia, e o resto não é lido de novo depois do fim (ADR 0456).
#[tokio::test]
async fn the_head_returns_its_chunks_and_never_reads_past_the_end() {
    let pieces = [&b"ab"[..], b"", b"c"].map(Bytes::from_static);
    let source = EndsOnce { chunks: pieces.into_iter().collect(), ended: false };
    let mut source = std::pin::pin!(source);
    let head = read_head(source.as_mut()).await.unwrap();
    assert!(head.eof);
    assert_eq!(head.signature(), b"abc");
    assert_eq!(head.chunks, [&b"ab"[..], b"c"].map(Bytes::from_static), "o pedaço vazio não entra");
    let mut all = Prefixed { head: head.chunks.into(), eof: head.eof, rest: source.as_mut() };
    let mut out = Vec::new();
    while let Some(chunk) = std::future::poll_fn(|cx| std::pin::Pin::new(&mut all).poll_next(cx)).await {
        out.extend_from_slice(&chunk.unwrap());
    }
    assert_eq!(out, b"abc");

    // Maior que a assinatura: a cabeça para em 12 bytes, e a assinatura copia só eles.
    let big = Bytes::from(vec![7u8; 100_000]);
    let source = EndsOnce { chunks: [big.clone()].into_iter().collect(), ended: false };
    let head = read_head(std::pin::pin!(source).as_mut()).await.unwrap();
    assert!(!head.eof);
    assert_eq!(head.signature().len(), FileKind::SIGNATURE_BYTES);
    assert_eq!(head.chunks[0].as_ptr(), big.as_ptr(), "o primeiro pedaço não é copiado");
}

#[tokio::test]
async fn discard_removes_the_file_and_never_fails() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "production", vec![]).unwrap();
    let k = key("leases/contract/a.pdf");
    store.put(&k, "contrato").await.unwrap();
    store.discard("leases/contract/a.pdf").await;
    assert!(!store.exists(&k).await.unwrap(), "o arquivo saiu");
    // Sem arquivo, com chave inválida ou vazia: nada acontece, e nada entra em pânico.
    store.discard("leases/contract/a.pdf").await;
    store.discard("../fora").await;
    store.discard("").await;
    assert!(dir.path().join("storage").is_dir(), "a raiz continua lá");
}

// ---------------------------------------------------------------------------------------------
// Serviço `s3` (ADR 0443)
// ---------------------------------------------------------------------------------------------

/// Credenciais fictícias do bucket falso.
const S3_KEY_ID: &str = "AKIDEXEMPLO";
const S3_SECRET: &str = "segredo-ficticio-do-teste";

/// O que o bucket falso guarda e o que recebeu: método e caminho de cada requisição.
#[derive(Clone, Default)]
struct FakeBucket {
    objects: std::sync::Arc<Mutex<BTreeMap<String, Bytes>>>,
    requests: std::sync::Arc<Mutex<Vec<String>>>,
    uploads: std::sync::Arc<Mutex<BTreeMap<String, OpenUpload>>>,
    /// Para testes de falha: a próxima cópia ignora o `x-amz-copy-source-if-match` e copia
    /// estes bytes, como um serviço sem a pré-condição em que o cliente enviou de novo entre a
    /// leitura do tipo e a cópia.
    careless_copy: std::sync::Arc<Mutex<Option<Bytes>>>,
}

/// Um envio em partes aberto no bucket falso: o caminho e as partes (número → `ETag` e bytes).
type OpenUpload = (String, BTreeMap<usize, (String, Bytes)>);

impl FakeBucket {
    /// As requisições recebidas que começam com `prefix`.
    fn seen(&self, prefix: &str) -> Vec<String> {
        self.requests.lock().unwrap().iter().filter(|r| r.starts_with(prefix)).cloned().collect()
    }
}

/// Um bucket S3 falso em `127.0.0.1`, em memória, que recalcula a assinatura SigV4 de cada
/// requisição com o segredo fictício e recusa com `403` a que não bate, como o S3. Responde
/// `ETag`, atende `Range` (`206`) e `If-Match` (`412`) e, para testes de falha, mente no
/// tamanho de `/curto/…` e para no meio do corpo de `/pausa/…`.
async fn fake_bucket() -> (String, FakeBucket) {
    use axum::body::Bytes as Body;
    use axum::http::{HeaderMap, Method, StatusCode, Uri, header};

    async fn handle(
        axum::extract::State(bucket): axum::extract::State<FakeBucket>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Body,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
        let (date, payload) = (text("x-amz-date"), text("x-amz-content-sha256"));
        let raw_query = uri.query().unwrap_or_default().to_owned();
        // A consulta decodificada, como o S3 a lê e a assina (`prefix=users%2Favatar%2F`).
        let decoded: Vec<(String, String)> = raw_query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| p.split_once('=').unwrap_or((p, "")))
            .map(|(k, v)| (percent_decode(k), percent_decode(v)))
            .collect();
        let query: Vec<(&str, &str)> = decoded.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let param = |name: &str| query.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned());
        if param("X-Amz-Signature").is_some() {
            return presigned(&bucket, &method, &uri, &headers, body);
        }
        // Os cabeçalhos que a requisição diz ter assinado, com os valores que chegaram.
        let authorization = text("authorization");
        let names = authorization.split("SignedHeaders=").nth(1).and_then(|r| r.split(',').next()).unwrap_or_default();
        let values: Vec<(String, String)> = names.split(';').map(|n| (n.to_owned(), text(n))).collect();
        let signed: Vec<(&str, &str)> = values.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        for required in ["host", "x-amz-content-sha256", "x-amz-date"] {
            if !signed.iter().any(|(n, _)| *n == required) {
                return StatusCode::FORBIDDEN.into_response();
            }
        }
        // Um `x-amz-*` fora da assinatura é recusado, como no S3.
        if headers.keys().any(|h| h.as_str().starts_with("x-amz-") && !signed.iter().any(|(n, _)| *n == h.as_str())) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let expected = crate::sigv4::authorization(
            &crate::sigv4::Credentials { access_key_id: S3_KEY_ID, secret_access_key: S3_SECRET },
            &crate::sigv4::Scope { region: "us-east-1", service: "s3" },
            &date,
            &crate::sigv4::SignedRequest {
                method: method.as_str(),
                path: uri.path(),
                query: &query,
                headers: &signed,
                payload_sha256: &payload,
            },
        );
        if text("authorization") != expected {
            return StatusCode::FORBIDDEN.into_response();
        }
        if payload != crate::sigv4::sha256_hex(&body) {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let range = text("range");
        let seen = if range.is_empty() { String::new() } else { format!(" {range}") };
        let shown_query = if raw_query.is_empty() { String::new() } else { format!("?{raw_query}") };
        bucket.requests.lock().unwrap().push(format!("{method} {}{shown_query}{seen}", uri.path()));
        let path = uri.path().to_owned();
        // O `ListObjectsV2` na raiz do bucket: as chaves com o prefixo, depois do `start-after`,
        // em ordem, até `max-keys`, com a chave codificada como o S3 faz com `encoding-type=url`
        // (ou só escapada no XML, sem ele). Os prefixos `lista-…` imitam um bucket defeituoso: XML
        // sem o tamanho, cursor que não avança, chave fora do prefixo e itens além de `max-keys`.
        if method == Method::GET && param("list-type").as_deref() == Some("2") {
            let (prefix, after) = (param("prefix").unwrap_or_default(), param("start-after").unwrap_or_default());
            let max: usize = param("max-keys").unwrap().parse().unwrap();
            let entry = |k: &str| format!("<Contents><Key>{k}</Key><Size>1</Size></Contents>");
            let broken = match prefix.as_str() {
                "lista-ruim/" => Some("<Contents><Key>lista-ruim/a</Key></Contents>".to_owned()),
                "lista-parada/" => Some(format!("<IsTruncated>true</IsTruncated>{}", entry("lista-parada/a"))),
                "lista-fora/" => Some(entry("z/fora")),
                "lista-demais/" => Some(["1", "2", "3"].map(|n| entry(&format!("lista-demais/{n}"))).concat()),
                _ => None,
            };
            if let Some(body) = broken {
                return format!("<ListBucketResult>{body}</ListBucketResult>").into_response();
            }
            let url_encoded = param("encoding-type").as_deref() == Some("url");
            let shown = |k: &str| -> String {
                if !url_encoded {
                    return k.replace('&', "&amp;").replace('<', "&lt;");
                }
                k.bytes()
                    .map(|b| match b {
                        b' ' => "+".to_owned(),
                        b if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) => char::from(b).to_string(),
                        b => format!("%{b:02X}"),
                    })
                    .collect()
            };
            let root = format!("{path}/");
            let objects = bucket.objects.lock().unwrap();
            let matching: Vec<(String, usize)> = objects
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix(&root)?.to_owned(), v.len())))
                .filter(|(k, _)| k.starts_with(&prefix) && *k > after)
                .collect();
            let contents: String = matching
                .iter()
                .take(max)
                .map(|(k, len)| {
                    format!(
                        "<Contents><Key>{}</Key><LastModified>2026-12-24T10:30:00.000Z</LastModified>\
                         <ETag>\"x\"</ETag><Size>{len}</Size></Contents>",
                        shown(k)
                    )
                })
                .collect();
            let truncated = matching.len() > max;
            return format!("<ListBucketResult><IsTruncated>{truncated}</IsTruncated>{contents}</ListBucketResult>")
                .into_response();
        }
        if path.contains("/lento/") {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
        // Um bucket que demora a juntar as partes, sem segurar a trava dos envios na espera.
        if method == Method::POST && param("uploadId").is_some() && path.contains("/juntar-devagar/") {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            return "<CompleteMultipartUploadResult></CompleteMultipartUploadResult>".into_response();
        }
        // O envio em partes: abrir, cada parte, juntar e cancelar.
        let mut uploads = bucket.uploads.lock().unwrap();
        match (&method, param("uploads"), param("uploadId"), param("partNumber")) {
            (&Method::POST, Some(_), _, _) => {
                let id = format!("envio{}", bucket.requests.lock().unwrap().len());
                uploads.insert(id.clone(), (path, BTreeMap::new()));
                let xml =
                    format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>");
                return xml.into_response();
            }
            (&Method::PUT, None, Some(id), Some(number)) => {
                let Some((_, parts)) = uploads.get_mut(&id) else { return StatusCode::NOT_FOUND.into_response() };
                let number: usize = number.parse().unwrap();
                let etag = format!("\"etag-{number}-{}\"", body.len());
                parts.insert(number, (etag.clone(), body));
                return ([(header::ETAG, etag)], ()).into_response();
            }
            (&Method::POST, None, Some(id), None) => {
                let Some((target, parts)) = uploads.remove(&id) else { return StatusCode::NOT_FOUND.into_response() };
                if target.contains("/erro-200/") {
                    return "<Error><Code>InternalError</Code></Error>".into_response();
                }
                if target.contains("/resposta-cortada/") {
                    return "<CompleteMultipartUploadResult><ETag>".into_response();
                }

                // As partes da lista, na ordem e com o `ETag` de cada uma, como o S3 confere.
                let xml = std::str::from_utf8(&body).unwrap();
                let mut whole = Vec::new();
                for (i, (etag, bytes)) in parts.values().enumerate() {
                    let expected = format!("<Part><ETag>{etag}</ETag><PartNumber>{}</PartNumber></Part>", i + 1);
                    if !xml.contains(&expected) {
                        return StatusCode::BAD_REQUEST.into_response();
                    }
                    whole.extend_from_slice(bytes);
                }
                bucket.objects.lock().unwrap().insert(target, Bytes::from(whole));
                return "<CompleteMultipartUploadResult><ETag>\"x\"</ETag></CompleteMultipartUploadResult>"
                    .into_response();
            }
            (&Method::DELETE, None, Some(id), None) => {
                uploads.remove(&id);
                return StatusCode::NO_CONTENT.into_response();
            }
            _ => {}
        }
        drop(uploads);
        let mut objects = bucket.objects.lock().unwrap();
        // A cópia (`PUT` com `x-amz-copy-source`), presa à versão da origem pelo `If-Match`.
        let copy_source = text("x-amz-copy-source");
        if method == Method::PUT && !copy_source.is_empty() {
            let source = percent_decode(copy_source.strip_prefix("/loja-arquivos").unwrap_or(&copy_source));
            let source = format!("/loja-arquivos{source}");
            let Some(bytes) = objects.get(&source).cloned() else { return StatusCode::NOT_FOUND.into_response() };
            if let Some(swapped) = bucket.careless_copy.lock().unwrap().take() {
                objects.insert(path, swapped);
                return "<CopyObjectResult><ETag>\"x\"</ETag></CopyObjectResult>".into_response();
            }
            let etag = format!("\"{}\"", crate::sigv4::sha256_hex(&bytes).get(..16).unwrap());
            if text("x-amz-copy-source-if-match") != etag {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            objects.insert(path, bytes);
            return "<CopyObjectResult><ETag>\"x\"</ETag></CopyObjectResult>".into_response();
        }
        match method {
            Method::PUT => {
                objects.insert(path, body);
                StatusCode::OK.into_response()
            }
            Method::GET | Method::HEAD => match objects.get(&path) {
                Some(bytes) => {
                    let etag = format!("\"{}\"", crate::sigv4::sha256_hex(bytes).get(..16).unwrap());
                    let if_match = text("if-match");
                    if !if_match.is_empty() && if_match != etag {
                        return StatusCode::PRECONDITION_FAILED.into_response();
                    }
                    let mut response = if method == Method::HEAD {
                        // O tamanho do objeto, sem corpo; o de `/curto/` é maior que o real.
                        let lie = if path.contains("/curto/") { 5 } else { 0 };
                        let len = (bytes.len() + lie).to_string();
                        ([(header::CONTENT_LENGTH, len)], axum::body::Body::empty()).into_response()
                    } else if let Some(r) = range.strip_prefix("bytes=") {
                        let (a, b) = r.split_once('-').unwrap();
                        let part = bytes.slice(a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap());
                        (StatusCode::PARTIAL_CONTENT, part).into_response()
                    } else if path.contains("/pausa/") {
                        // O primeiro pedaço e depois silêncio, com a conexão aberta.
                        let len = bytes.len().to_string();
                        let first = Ok(bytes.slice(..1));
                        let body = Chunks { chunks: [first].into(), then_hang: true };
                        ([(header::CONTENT_LENGTH, len)], axum::body::Body::from_stream(body)).into_response()
                    } else {
                        bytes.clone().into_response()
                    };
                    let headers = response.headers_mut();
                    headers.insert(header::LAST_MODIFIED, "Fri, 24 May 2013 00:00:00 GMT".parse().unwrap());
                    headers.insert(header::ETAG, etag.parse().unwrap());
                    response
                }
                None => StatusCode::NOT_FOUND.into_response(),
            },
            Method::DELETE => {
                objects.remove(&path);
                StatusCode::NO_CONTENT.into_response()
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    }

    /// Uma URL pré-assinada: refaz a URL inteira com o segredo fictício e os parâmetros que não
    /// são `X-Amz-*` e recusa com `403` a que não bate; atende com os cabeçalhos `response-*`.
    ///
    /// Um `PUT` pré-assinado grava só se o corpo tem o `Content-Length` assinado e, com
    /// `If-None-Match: *`, só se a chave ainda não existe (`412`), como o S3.
    fn presigned(
        bucket: &FakeBucket,
        method: &Method,
        uri: &Uri,
        request_headers: &HeaderMap,
        body: Body,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        let raw_query = uri.query().unwrap_or_default();
        let decoded: Vec<(String, String)> = raw_query
            .split('&')
            .map(|p| p.split_once('=').unwrap_or((p, "")))
            .map(|(k, v)| (percent_decode(k), percent_decode(v)))
            .collect();
        let value = |name: &str| decoded.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default();
        let extra: Vec<(&str, &str)> =
            decoded.iter().filter(|(k, _)| !k.starts_with("X-Amz-")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let header = |name: &str| request_headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
        let host = header("host");
        // Os cabeçalhos assinados, além do `host`, com os valores que chegaram.
        let signed_names = value("X-Amz-SignedHeaders");
        let signed: Vec<(&str, &str)> =
            signed_names.split(';').filter(|n| *n != "host").map(|n| (n, header(n))).collect();
        let expected = crate::sigv4::presign(
            &crate::sigv4::Credentials { access_key_id: S3_KEY_ID, secret_access_key: S3_SECRET },
            &crate::sigv4::Scope { region: "us-east-1", service: "s3" },
            &value("X-Amz-Date"),
            &crate::sigv4::Presigned {
                method: method.as_str(),
                host,
                path: uri.path(),
                expires_secs: value("X-Amz-Expires").parse().unwrap_or(0),
                headers: &signed,
                extra: &extra,
            },
        );
        if expected != format!("{}?{raw_query}", uri.path()) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if method == Method::PUT {
            bucket.requests.lock().unwrap().push(format!("PUT {} pré-assinada", uri.path()));
            if header("content-length").parse::<usize>().ok() != Some(body.len()) {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let mut objects = bucket.objects.lock().unwrap();
            if header("if-none-match") == "*" && objects.contains_key(uri.path()) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            objects.insert(uri.path().to_owned(), body);
            return StatusCode::OK.into_response();
        }
        bucket.requests.lock().unwrap().push(format!("{method} {} pré-assinada", uri.path()));
        let Some(bytes) = bucket.objects.lock().unwrap().get(uri.path()).cloned() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut response = bytes.into_response();
        for (param, name) in [
            ("response-content-disposition", header::CONTENT_DISPOSITION),
            ("response-cache-control", header::CACHE_CONTROL),
        ] {
            if let Ok(v) = value(param).parse() {
                response.headers_mut().insert(name, v);
            }
        }
        response
    }

    let bucket = FakeBucket::default();
    // Partes de 5 MiB passam do limite padrão de corpo do axum (2 MiB).
    let app = axum::Router::new()
        .fallback(handle)
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(bucket.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (endpoint, bucket)
}

/// `%XX` de volta para os bytes (a consulta que o bucket falso recebe).
fn percent_decode(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex: String = bytes.by_ref().take(2).map(char::from).collect();
            out.push(u8::from_str_radix(&hex, 16).unwrap());
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).unwrap()
}

/// Um `GET` cru de `url` (`http://host/caminho?consulta`), com o caminho e a consulta enviados
/// exatamente como vieram: o status, os cabeçalhos (nomes em minúsculas) e o corpo.
async fn raw_get(url: &str) -> (u16, Vec<(String, String)>, String) {
    raw_request("GET", url, &[], "").await
}

/// Como o [`raw_get`], com outro método, cabeçalhos a mais e um corpo (com `Content-Length`).
async fn raw_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: impl AsRef<[u8]>,
) -> (u16, Vec<(String, String)>, String) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let body = body.as_ref();
    let rest = url.strip_prefix("http://").unwrap();
    let (authority, path) = rest.split_at(rest.find('/').unwrap());
    let mut stream = tokio::net::TcpStream::connect(authority).await.unwrap();
    let extra: String = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    let length = if method == "GET" { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
    let request = format!("{method} {path} HTTP/1.1\r\nHost: {authority}\r\n{extra}{length}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    let (head, body) = reply.split_once("\r\n\r\n").unwrap();
    let mut lines = head.lines();
    let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers =
        lines.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_ascii_lowercase(), v.to_owned())).collect();
    (status, headers, body.to_owned())
}

/// `vars` com `name` trocado por `value` (a primeira ocorrência de uma variável é a que vale).
fn set(mut vars: Vec<(&'static str, String)>, name: &'static str, value: &str) -> Vec<(&'static str, String)> {
    vars.retain(|(n, _)| *n != name);
    vars.push((name, value.to_owned()));
    vars
}

/// As variáveis de um `Storage` no serviço `s3` apontado para `endpoint`, com o bucket no caminho.
fn s3_vars(endpoint: &str) -> Vec<(&'static str, String)> {
    vec![
        ("RORS__STORAGE__SERVICE", "s3".into()),
        ("RORS__STORAGE__S3__BUCKET", "loja-arquivos".into()),
        ("RORS__STORAGE__S3__ENDPOINT", endpoint.into()),
        ("RORS__STORAGE__S3__PATH_STYLE", "true".into()),
        ("RORS__STORAGE__S3__ACCESS_KEY_ID", S3_KEY_ID.into()),
        ("RORS__STORAGE__S3__SECRET_ACCESS_KEY", S3_SECRET.into()),
    ]
}

/// Um terminador TLS em `localhost` na frente do bucket falso, com o certificado de uma CA criada
/// no teste. Devolve o endpoint `https://localhost:<porta>` e o PEM da CA.
async fn tls_front(plain: &str) -> (String, String) {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params.distinguished_name.push(rcgen::DnType::CommonName, "CA de teste do rors-storage");
    let ca = params.self_signed(&ca_key).unwrap();
    let issuer = rcgen::Issuer::new(params, ca_key);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_owned()]).unwrap().signed_by(&key, &issuer).unwrap();
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let private = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], private.into())
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let target = plain.trim_start_matches("http://").to_owned();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, target) = (acceptor.clone(), target.clone());
            tokio::spawn(async move {
                let Ok(mut tls) = acceptor.accept(tcp).await else { return };
                let Ok(mut back) = tokio::net::TcpStream::connect(&target).await else { return };
                // O fim da conexão de qualquer lado encerra a cópia; o resultado não importa.
                let _ = tokio::io::copy_bidirectional(&mut tls, &mut back).await;
            });
        }
    });
    (format!("https://localhost:{port}"), ca.pem())
}

/// ADR 0475: com `storage.s3.ca_file`, o cliente confia só nas CAs do arquivo. Sem ele, as
/// raízes públicas não conhecem uma CA própria, e nada passa. O arquivo é conferido no boot.
#[tokio::test]
async fn s3_over_https_trusts_only_the_cas_of_ca_file() {
    let (plain, bucket) = fake_bucket().await;
    let (endpoint, ca_pem) = tls_front(&plain).await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::write(dir.path().join("config/ca.pem"), &ca_pem).unwrap();
    let with_ca = |file: &str| {
        let mut vars = s3_vars(&endpoint);
        vars.push(("RORS__STORAGE__S3__CA_FILE", file.to_owned()));
        vars
    };

    let k = key("notas/1.txt");
    let store = storage(&dir, "production", with_ca("config/ca.pem")).expect("https com a CA própria");
    assert_eq!(store.put(&k, "oi").await.unwrap(), 2);
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"oi"[..]));
    assert_eq!(bucket.seen("PUT ").len(), 1, "o pedido passou pelo TLS até o bucket");

    let public = storage(&dir, "production", s3_vars(&endpoint)).expect("as raízes públicas");
    assert!(public.get(&k).await.is_err(), "a CA própria não está entre as raízes públicas");
    assert_eq!(bucket.seen("GET ").len(), 1, "sem a CA, o pedido não chega ao bucket");

    std::fs::write(dir.path().join("config/vazio.pem"), "nada aqui\n").unwrap();
    let garbage = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    std::fs::write(dir.path().join("config/lixo.pem"), garbage).unwrap();
    for (file, expected) in [
        ("config/nao-existe.pem", "não pôde ser lido"),
        ("config/vazio.pem", "não tem nenhum certificado"),
        ("config/lixo.pem", "não serve como CA"),
    ] {
        let err = storage(&dir, "production", with_ca(file)).unwrap_err();
        assert!(err.contains("storage.s3.ca_file") && err.contains(expected), "{file}: {err}");
        assert!(!err.contains("nada aqui") && !err.contains("AAAA"), "o conteúdo do arquivo fica fora: {err}");
    }

    let mut vars = s3_vars(&plain);
    vars.push(("RORS__STORAGE__S3__CA_FILE", "config/ca.pem".to_owned()));
    let err = storage(&dir, "test", vars).unwrap_err();
    assert!(err.contains("só vale com um `storage.s3.endpoint` `https://`"), "{err}");
}

#[tokio::test]
async fn s3_round_trips_objects_through_signed_requests() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_vars(&endpoint)).expect("serviço s3");
    assert!(format!("{store:?}").contains("\"s3\""), "{store:?}");
    let k = key("relatorios/2026/vendas.csv");
    assert!(!store.exists(&k).await.unwrap());
    assert_eq!(store.get(&k).await.unwrap(), None);

    assert_eq!(store.put(&k, "a,b\n1,2\n").await.unwrap(), 8);
    assert!(store.exists(&k).await.unwrap());
    assert_eq!(store.get(&k).await.unwrap().as_deref(), Some(&b"a,b\n1,2\n"[..]));
    let file = store.open(&k).await.unwrap().expect("o objeto existe");
    assert_eq!(file.len(), 8);
    let modified = file.modified().expect("o `Last-Modified` do bucket");
    assert_eq!(modified, std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_369_353_600));

    assert_eq!(store.put_stream(&key("uploads/b.txt"), Chunks::ok(&["par", "tes"])).await.unwrap(), 6);
    assert_eq!(store.get(&key("uploads/b.txt")).await.unwrap().as_deref(), Some(&b"partes"[..]));

    assert!(store.delete(&k).await.unwrap());
    assert!(!store.delete(&k).await.unwrap(), "apagar de novo devolve `false`");
    store.discard("uploads/b.txt").await;
    assert!(bucket.objects.lock().unwrap().is_empty(), "o bucket ficou vazio");
    let requests = bucket.requests.lock().unwrap().clone();
    assert!(requests.contains(&"PUT /loja-arquivos/relatorios/2026/vendas.csv".to_owned()), "{requests:?}");
    assert!(requests.contains(&"DELETE /loja-arquivos/uploads/b.txt".to_owned()), "{requests:?}");
}

#[tokio::test]
async fn s3_failures_become_storage_errors_without_leaking_the_secret() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();

    // Outro segredo: o bucket recusa a assinatura com `403`.
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__S3__SECRET_ACCESS_KEY", "outro-segredo");
    let store = storage(&dir, "test", vars).unwrap();
    let err = store.put(&key("a.txt"), "x").await.unwrap_err();
    assert!(matches!(err, StorageError::Io { kind: std::io::ErrorKind::PermissionDenied, .. }), "{err:?}");
    assert!(err.to_string().contains("RORS-STOR-004") && !err.to_string().contains("outro-segredo"), "{err}");

    // Um objeto acima do limite não é lido.
    bucket.objects.lock().unwrap().insert("/loja-arquivos/grande.bin".into(), Bytes::from(vec![0; 10]));
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__MAX_OBJECT_BYTES", "4");
    let store = storage(&dir, "test", vars).unwrap();
    let err = store.get(&key("grande.bin")).await.unwrap_err();
    assert!(matches!(err, StorageError::TooLarge { size: 10, limit: 4, .. }), "{err:?}");

    // O prazo vale para a operação inteira.
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__S3__TIMEOUT", "1s");
    let store = storage(&dir, "test", vars).unwrap();
    let err = store.get(&key("lento/a.txt")).await.unwrap_err();
    assert!(matches!(err, StorageError::Io { kind: std::io::ErrorKind::TimedOut, .. }), "{err:?}");

    // Ninguém escutando: falha de conexão, não pânico.
    let store = storage(&dir, "test", s3_vars("http://127.0.0.1:9")).unwrap();
    assert!(matches!(store.exists(&key("a.txt")).await, Err(StorageError::Io { .. })));
}

// ---------------------------------------------------------------------------------------------
// Leitura do `s3` aos pedaços (ADR 0444)
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn s3_reads_stream_from_the_bucket_and_a_range_asks_it_for_only_those_bytes() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_vars(&endpoint)).unwrap();
    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    store.put(&key("videos/aula.bin"), content.clone()).await.unwrap();
    bucket.requests.lock().unwrap().clear();

    // Abrir só consulta (`HEAD`); o `GET` sai na primeira leitura.
    let file = store.open(&key("videos/aula.bin")).await.unwrap().unwrap();
    assert_eq!(file.len(), 300_000);
    assert_eq!(bucket.requests.lock().unwrap().clone(), ["HEAD /loja-arquivos/videos/aula.bin"]);
    let (sizes, all, err) = drain(file.into_stream()).await;
    assert_eq!(err, None);
    assert_eq!(all, content);
    assert!(sizes.len() > 1, "o corpo chega aos pedaços, não juntado: {sizes:?}");

    // Um trecho é pedido ao bucket com `Range`: só ele atravessa a rede.
    bucket.requests.lock().unwrap().clear();
    let file = store.open(&key("videos/aula.bin")).await.unwrap().unwrap();
    let (_, all, err) = drain(file.into_range(100_000..=100_009).await.unwrap()).await;
    assert_eq!(err, None);
    assert_eq!(all, content.get(100_000..=100_009).unwrap());
    let requests = bucket.requests.lock().unwrap().clone();
    assert_eq!(requests.last().unwrap(), "GET /loja-arquivos/videos/aula.bin bytes=100000-100009", "{requests:?}");

    // O limite de `storage.max_object_bytes` vale já no `HEAD`, sem baixar nada.
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__MAX_OBJECT_BYTES", "4");
    let small = storage(&dir, "test", vars).unwrap();
    bucket.requests.lock().unwrap().clear();
    let err = small.open(&key("videos/aula.bin")).await.unwrap_err();
    assert!(matches!(err, StorageError::TooLarge { size: 300_000, limit: 4, .. }), "{err:?}");
    assert_eq!(bucket.requests.lock().unwrap().clone(), ["HEAD /loja-arquivos/videos/aula.bin"]);
}

#[tokio::test]
async fn s3_reads_fail_instead_of_serving_a_short_stale_or_stalled_body() {
    let (endpoint, _bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__S3__TIMEOUT", "1s");
    let store = storage(&dir, "test", vars).unwrap();

    // O corpo termina antes do tamanho do `HEAD`: erro, nunca sucesso com menos bytes.
    store.put(&key("curto/a.txt"), "abcdef").await.unwrap();
    let file = store.open(&key("curto/a.txt")).await.unwrap().unwrap();
    let (_, _, err) = drain(file.into_stream()).await;
    assert_eq!(err, Some(std::io::ErrorKind::UnexpectedEof));

    // Gravado de novo entre o `HEAD` e o `GET`: o `If-Match` recusa e a leitura falha, em vez
    // de servir a versão nova com o tamanho e a data da antiga.
    store.put(&key("doc.txt"), "versao-1").await.unwrap();
    let file = store.open(&key("doc.txt")).await.unwrap().unwrap();
    store.put(&key("doc.txt"), "versao-2-maior").await.unwrap();
    let (_, all, err) = drain(file.into_stream()).await;
    assert_eq!((all.len(), err), (0, Some(std::io::ErrorKind::Interrupted)));

    // O bucket para no meio do corpo: o prazo de inatividade encerra a leitura.
    store.put(&key("pausa/b.bin"), vec![7u8; 64]).await.unwrap();
    let file = store.open(&key("pausa/b.bin")).await.unwrap().unwrap();
    let started = std::time::Instant::now();
    let (_, all, err) = drain(file.into_stream()).await;
    assert_eq!((all, err), (vec![7u8], Some(std::io::ErrorKind::TimedOut)));
    assert!(started.elapsed() < std::time::Duration::from_secs(4), "{:?}", started.elapsed());
}

// ---------------------------------------------------------------------------------------------
// Envio em partes do `s3` (ADR 0448)
// ---------------------------------------------------------------------------------------------

/// 5 MiB, a menor parte que o S3 aceita.
const PART: usize = 5 * 1024 * 1024;

/// `content` em pedaços de 64 KiB, seguidos de `tail` (um erro, ou nada) e, com `hang`, de uma
/// espera sem fim.
fn pieces(content: &[u8], tail: Option<std::io::Error>, hang: bool) -> Chunks {
    let mut chunks: std::collections::VecDeque<_> =
        content.chunks(64 * 1024).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
    chunks.extend(tail.map(Err));
    Chunks { chunks, then_hang: hang }
}

fn s3_parts_vars(endpoint: &str) -> Vec<(&'static str, String)> {
    let vars = set(s3_vars(endpoint), "RORS__STORAGE__S3__PART_SIZE", &PART.to_string());
    set(vars, "RORS__STORAGE__MAX_OBJECT_BYTES", &(64 * 1024 * 1024).to_string())
}

#[tokio::test]
async fn presigned_urls_of_an_internal_bucket_are_signed_for_the_public_host() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    // O bucket na rede interna em produção, e o domínio que o proxy repassa a ele (ADR 0472).
    let (endpoint, _bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__S3__ALLOW_INSECURE_HTTP", "true");
    let vars = set(vars, "RORS__STORAGE__S3__PUBLIC_ENDPOINT", "https://arquivos.loja.com");
    let store = storage(&dir, "production", vars).unwrap();
    store.put(&key("contratos/1.pdf"), "%PDF-1.7").await.unwrap();
    let url = store
        .presigned_download(&key("contratos/1.pdf"), "1.pdf", std::time::Duration::from_secs(60))
        .unwrap()
        .expect("com o endereço público, há URL assinada");
    let path = url.strip_prefix("https://arquivos.loja.com").expect("a URL leva ao domínio público");

    // O proxy entrega ao bucket com o `Host` público: a assinatura vale; com outro, não.
    let internal = endpoint.strip_prefix("http://").unwrap().to_owned();
    let get = |host: String| {
        let (internal, path) = (internal.clone(), path.to_owned());
        async move {
            let mut stream = tokio::net::TcpStream::connect(&internal).await.unwrap();
            let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            response
        }
    };
    let through_proxy = get("arquivos.loja.com".into()).await;
    assert!(through_proxy.starts_with("HTTP/1.1 200") && through_proxy.ends_with("%PDF-1.7"), "{through_proxy}");
    let direct = get(internal.clone()).await;
    assert!(direct.starts_with("HTTP/1.1 403"), "assinada para o host público: {direct}");
}

#[tokio::test]
async fn s3_presigned_downloads_are_accepted_by_the_bucket_and_name_the_file() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_vars(&endpoint)).unwrap();
    store.put(&key("relatorios/2026.csv"), "a,b\n1,2\n").await.unwrap();

    let five_minutes = std::time::Duration::from_secs(300);
    let url =
        store.presigned_download(&key("relatorios/2026.csv"), "relatório 2026.csv", five_minutes).unwrap().unwrap();
    assert!(url.starts_with(&format!("{endpoint}/loja-arquivos/relatorios/2026.csv?X-Amz-Algorithm=")), "{url}");
    assert!(url.contains("&X-Amz-Expires=300&") && !url.contains(S3_SECRET), "{url}");
    let (status, headers, body) = raw_get(&url).await;
    assert_eq!((status, body.as_str()), (200, "a,b\n1,2\n"), "o bucket aceita a assinatura");
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    assert_eq!(
        header("content-disposition"),
        Some("attachment; filename=\"relat_rio 2026.csv\"; filename*=UTF-8''relat%C3%B3rio%202026.csv")
    );
    assert_eq!(header("cache-control"), Some("no-store"));
    assert_eq!(bucket.seen("GET /loja-arquivos/relatorios/2026.csv pré-assinada").len(), 1);

    // Trocar o arquivo na URL derruba a assinatura.
    let other = url.replace("/2026.csv?", "/2025.csv?");
    assert_eq!(raw_get(&other).await.0, 403);

    // Um nome hostil não injeta parâmetros nem caminhos no cabeçalho que o bucket devolve.
    let url = store
        .presigned_download(&key("relatorios/2026.csv"), "../../x\"; filename=y.exe\r\nSet-Cookie: a=b", five_minutes)
        .unwrap()
        .unwrap();
    let (status, headers, _) = raw_get(&url).await;
    assert_eq!(status, 200);
    let disposition = headers.iter().find(|(k, _)| k == "content-disposition").map(|(_, v)| v.clone()).unwrap();
    assert!(disposition.starts_with("attachment; filename=\"x_; filename=y.exeSet-Cookie: a=b\""), "{disposition}");
    assert!(!headers.iter().any(|(k, _)| k == "set-cookie"), "{headers:?}");
}

#[tokio::test]
async fn s3_direct_uploads_take_exactly_the_signed_size_once_and_are_confirmed() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__MAX_OBJECT_BYTES", "8");
    let store = storage(&dir, "test", vars).unwrap();
    let minutes = std::time::Duration::from_secs(900);

    let upload = store.presigned_upload("avatars", Some("Foto.PNG"), 5, minutes).unwrap().unwrap();
    assert!(upload.key.as_str().starts_with("avatars/") && upload.key.as_str().ends_with(".png"), "{:?}", upload.key);
    assert_eq!((upload.method, upload.size), ("PUT", 5));
    let headers: Vec<(&str, &str)> = upload.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(headers, [("content-type", "application/octet-stream"), ("if-none-match", "*")]);
    assert!(upload.url.contains("&X-Amz-SignedHeaders=content-length%3Bcontent-type%3Bhost%3Bif-none-match&"));
    assert!(!format!("{upload:?}").contains("X-Amz-Signature"), "o `Debug` não entrega a URL");
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), None, "ainda não enviado");

    // Outro tamanho, sem o tipo fixo ou sem o `If-None-Match` derrubam a assinatura.
    assert_eq!(raw_request("PUT", &upload.url, &headers, "123456").await.0, 403);
    assert_eq!(raw_request("PUT", &upload.url, &headers[1..], "12345").await.0, 403);
    assert_eq!(raw_request("PUT", &upload.url, &headers[..1], "12345").await.0, 403);
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), None);

    // O navegador grava na área dos pendentes, que o app não endereça; a chave final ainda não existe.
    assert_eq!(raw_request("PUT", &upload.url, &headers, "12345").await.0, 200);
    let pending = format!("/loja-arquivos/.rors-uploads/{}", upload.key);
    assert!(bucket.objects.lock().unwrap().contains_key(&pending));
    assert_eq!(store.get(&upload.key).await.unwrap(), None);
    // Antes da confirmação, a mesma URL não grava de novo (`If-None-Match: *`).
    assert_eq!(raw_request("PUT", &upload.url, &headers, "abcde").await.0, 412);

    // A confirmação copia para a chave final, presa à versão conferida, e tira o pendente.
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), Some(5));
    assert_eq!(store.get(&upload.key).await.unwrap().unwrap().as_ref(), b"12345");
    assert!(!bucket.objects.lock().unwrap().contains_key(&pending), "o pendente saiu");
    assert_eq!(bucket.seen("PUT /loja-arquivos/avatars/").len(), 1, "uma cópia: {:?}", bucket.seen("PUT"));

    // Depois de confirmado, a URL só cria outro pendente: o arquivo da chave final não muda,
    // mesmo num serviço que ignorasse o `If-None-Match`, e confirmar de novo devolve o dele.
    assert_eq!(raw_request("PUT", &upload.url, &headers, "abcde").await.0, 200);
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), Some(5));
    assert_eq!(store.get(&upload.key).await.unwrap().unwrap().as_ref(), b"12345");

    // Acima de `storage.max_object_bytes`, nem a URL sai.
    let err = store.presigned_upload("avatars", None, 9, minutes).unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
    let err = store.presigned_upload("../fora", None, 1, minutes).unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-002"), "{err}");
    let err = store.presigned_upload("avatars", None, 1, std::time::Duration::ZERO).unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-007"), "{err}");

    // Acima do limite (só chegaria por outro caminho): o pendente é apagado na confirmação; a
    // chave final é recusada, mas fica, porque não veio deste envio.
    let big = key("avatars/grande.bin");
    let big_pending = "/loja-arquivos/.rors-uploads/avatars/grande.bin";
    bucket.objects.lock().unwrap().insert(big_pending.into(), Bytes::from_static(b"0123456789"));
    let err = store.confirm_upload(&big).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
    assert!(!bucket.objects.lock().unwrap().contains_key(big_pending), "o pendente foi apagado");
    assert!(!bucket.objects.lock().unwrap().contains_key("/loja-arquivos/avatars/grande.bin"), "nada copiado");
    bucket
        .objects
        .lock()
        .unwrap()
        .insert("/loja-arquivos/avatars/grande.bin".into(), Bytes::from_static(b"0123456789"));
    let err = store.confirm_upload(&big).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
}

#[tokio::test]
async fn direct_upload_actions_answer_with_the_status_of_each_case() {
    use axum::http::StatusCode;
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let vars = set(s3_vars(&endpoint), "RORS__STORAGE__MAX_OBJECT_BYTES", "8");
    let store = storage(&dir, "test", vars).unwrap();
    let minutes = std::time::Duration::from_secs(300);
    let prefix = "leases/contract";
    let confirm = |key: &str| UploadConfirmation { key: key.to_owned() };

    let request = UploadRequest { file_name: Some("Contrato.PDF".into()), size: 5 };
    let upload = store.start_direct_upload(prefix, &request, minutes).unwrap().unwrap();
    assert!(upload.key.as_str().starts_with("leases/contract/") && upload.key.as_str().ends_with(".pdf"));
    // Antes do envio: `409`, e o cliente pode enviar e confirmar de novo.
    let err = store.finish_direct_upload(prefix, &confirm(upload.key.as_str())).await.unwrap_err();
    assert_eq!((err.status(), err.code()), (StatusCode::CONFLICT, "RORS-WEB-409"), "{}", err.detail());
    let headers: Vec<(&str, &str)> = upload.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(raw_request("PUT", &upload.url, &headers, "12345").await.0, 200);
    let done = store.finish_direct_upload(prefix, &confirm(upload.key.as_str())).await.unwrap();
    assert_eq!(done, Upload { key: upload.key.clone(), size: 5, file_name: None, content_type: None, kind: None });

    // Só chaves deste campo: nem de outro prefixo, nem da área dos pendentes, nem fora do formato.
    for other in
        ["leases/photo/a.pdf", ".rors-uploads/leases/contract/a.pdf", "leases/contract", "leases/contract/../a"]
    {
        let err = store.finish_direct_upload(prefix, &confirm(other)).await.unwrap_err();
        assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY, "{other}");
        let message = err.fields().get("key").and_then(|m| m.first()).cloned().unwrap_or_default();
        assert!(
            !message.is_empty() && (other == prefix || !message.contains(other)),
            "sem a chave: {other}: {message}"
        );
    }

    // Acima do limite: `413` ao começar, e na confirmação de um pendente grande, que sai do bucket.
    let big = UploadRequest { file_name: None, size: 9 };
    let err = store.start_direct_upload(prefix, &big, minutes).unwrap_err();
    assert_eq!((err.status(), err.code()), (StatusCode::PAYLOAD_TOO_LARGE, "RORS-WEB-413"));
    let pending = "/loja-arquivos/.rors-uploads/leases/contract/grande.bin";
    bucket.objects.lock().unwrap().insert(pending.into(), Bytes::from_static(b"0123456789"));
    let err = store.finish_direct_upload(prefix, &confirm("leases/contract/grande.bin")).await.unwrap_err();
    assert_eq!((err.status(), err.code()), (StatusCode::PAYLOAD_TOO_LARGE, "RORS-WEB-413"));
    assert!(!bucket.objects.lock().unwrap().contains_key(pending));
    // Um prefixo inválido é erro do programa: `500`, sem detalhe na resposta.
    let err = store.start_direct_upload("../fora", &request, minutes).unwrap_err();
    assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // Campos desconhecidos no corpo são recusados (sem *mass assignment*).
    assert!(toml::from_str::<UploadRequest>("size = 1\nprefix = \"outro\"").is_err());
    assert!(toml::from_str::<UploadConfirmation>("key = \"a\"\nsize = 1").is_err());
    assert_eq!(toml::from_str::<UploadRequest>("size = 1").unwrap(), UploadRequest { file_name: None, size: 1 });

    // Fora do `s3`: `None` ao começar, e a confirmação de um arquivo já enviado pela action.
    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    assert_eq!(memory.start_direct_upload(prefix, &request, minutes).unwrap(), None);
    memory.put(&key("leases/contract/a.pdf"), "abc").await.unwrap();
    assert_eq!(memory.finish_direct_upload(prefix, &confirm("leases/contract/a.pdf")).await.unwrap().size, 3);
}

/// Os arquivos sob um prefixo, em ordem de chave e aos poucos, nos três serviços: o prefixo vale
/// por segmento (`a` não lista `ab/`), o cursor continua de onde parou, e o limite fica entre 1 e
/// [`MAX_LIST_PAGE`] (ADR 0460).
#[tokio::test]
async fn list_pages_through_the_files_under_a_prefix_on_every_service() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let services = [
        ("disk", storage(&dir, "test", vec![]).unwrap()),
        ("memory", storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap()),
        ("s3", storage(&dir, "test", s3_vars(&endpoint)).unwrap()),
    ];
    let keys = |page: &Listing| page.entries.iter().map(|e| e.key.to_string()).collect::<Vec<_>>();
    for (name, store) in services {
        for (k, body) in [("a/1", "um"), ("a/2", "dois"), ("a/b/3", "tres"), ("ab/4", "quatro"), ("z/5", "cinco")] {
            store.put(&key(k), body).await.unwrap();
        }
        let first = store.list("a", None, 2).await.unwrap();
        assert_eq!(keys(&first), ["a/1", "a/2"], "{name}");
        assert_eq!(first.next.as_deref(), Some("a/2"), "{name}");
        assert_eq!(first.entries.iter().map(|e| e.size).collect::<Vec<_>>(), [2, 4], "{name}");
        assert!(first.entries.iter().all(|e| e.modified.is_some()), "{name}");
        let rest = store.list("a", first.next.as_deref(), 2).await.unwrap();
        assert_eq!((keys(&rest), rest.next), (vec!["a/b/3".to_owned()], None), "{name}");
        if name == "disk" {
            // As sobras de gravação e o que não é chave da aplicação ficam de fora.
            for odd in [".rors-tmp/sobra", ".rors-uploads/a/9", "a/com espaco"] {
                let path = dir.path().join("storage").join(odd);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "x").unwrap();
            }
        }
        let all = store.list("", None, MAX_LIST_PAGE + 5).await.unwrap();
        assert_eq!(keys(&all), ["a/1", "a/2", "a/b/3", "ab/4", "z/5"], "{name}: sem `.rors-tmp/`");
        assert!(store.list("a/1", None, 10).await.unwrap().entries.is_empty(), "{name}: o prefixo é um arquivo");
        let after_b = store.list("", Some("a/b"), 10).await.unwrap();
        assert_eq!(keys(&after_b), ["a/b/3", "ab/4", "z/5"], "{name}: a pasta do cursor ainda é lida");
        assert_eq!(keys(&store.list("", None, 0).await.unwrap()), ["a/1"], "{name}: o limite 0 vale 1");
        assert!(store.list("nada", None, 10).await.unwrap().entries.is_empty(), "{name}");
        let err = store.list("a/", None, 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-STOR-002") && err.contains("o prefixo de `list`"), "{name}: {err}");
        for bad in ["..", "a/../b", ".rors-uploads", ".rors-tmp", "a b"] {
            let err = store.list(bad, None, 10).await.unwrap_err().to_string();
            assert!(err.contains("RORS-STOR-002"), "{name}: {bad}: {err}");
        }
        let err = store.list("a", Some(&"x".repeat(1025)), 10).await.unwrap_err().to_string();
        assert!(err.contains("RORS-STOR-002"), "{name}: {err}");
        assert!(store.list("a", Some(&"a".repeat(1024)), 10).await.is_ok(), "{name}: 1024 bytes cabem");
    }

    // No `s3`: a consulta pede o prefixo com a barra, e o que não é chave da aplicação (o envio
    // direto pendente, um nome com espaço) fica de fora.
    let listing = bucket.seen("GET /loja-arquivos?");
    assert!(listing.iter().any(|r| r.contains("max-keys=2") && r.contains("prefix=a%2F")), "{listing:?}");
    assert!(listing.iter().all(|r| r.contains("encoding-type=url")), "{listing:?}");
    for odd in [
        "/loja-arquivos/.rors-uploads/a/9",
        "/loja-arquivos/a/com espaco",
        "/loja-arquivos/a/x&y",
        "/loja-arquivos/a/2+",
    ] {
        bucket.objects.lock().unwrap().insert(odd.to_owned(), Bytes::from_static(b"x"));
    }
    let s3 = storage(&dir, "test", s3_vars(&endpoint)).unwrap();
    assert_eq!(keys(&s3.list("", None, 100).await.unwrap()), ["a/1", "a/2", "a/b/3", "ab/4", "z/5"]);
    // De um em um, o cursor passa pelos objetos que não são chaves (a página vem vazia, com
    // `next`) e a varredura termina.
    let (mut after, mut seen, mut pages) = (None::<String>, Vec::new(), 0);
    loop {
        pages += 1;
        assert!(pages < 20, "o cursor não avança: {after:?}");
        let page = s3.list("", after.as_deref(), 1).await.unwrap();
        seen.extend(keys(&page));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, ["a/1", "a/2", "a/b/3", "ab/4", "z/5"]);
    assert_eq!(pages, 9, "um objeto por página, válido ou não");

    // Um bucket defeituoso não prende a varredura nem devolve o que não foi pedido.
    let err = s3.list("lista-ruim", None, 10).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-004") && err.contains("listar os arquivos de"), "{err}");
    let err = s3.list("lista-parada", Some("lista-parada/a"), 10).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-004"), "{err}");
    assert!(s3.list("lista-fora", None, 10).await.unwrap().entries.is_empty());
    let page = s3.list("lista-demais", None, 2).await.unwrap();
    assert_eq!(
        (keys(&page), page.next.as_deref()),
        (vec!["lista-demais/1".to_owned(), "lista-demais/2".to_owned()], Some("lista-demais/2"))
    );
}

/// No `disk`, a pasta com mais entradas que o teto é recusada com uma mensagem que diz o que
/// fazer, e um nome que não é UTF-8 fica de fora.
#[tokio::test]
async fn disk_listing_refuses_a_folder_above_the_scan_limit() {
    let dir = tempfile::tempdir().unwrap();
    let disk = crate::disk::Disk::open(dir.path(), "storage").unwrap();
    for n in 0..5 {
        std::fs::write(dir.path().join(format!("storage/{n}")), "x").unwrap();
    }
    // Seis entradas: os cinco arquivos e a `.rors-tmp/` que o `open` cria.
    assert_eq!(disk.scan("", None, 2, 6).await.unwrap().len(), 2);
    let err = disk.scan("", None, 2, 5).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-004") && err.contains("passou de 1000000 entradas"), "{err}");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        std::fs::write(dir.path().join("storage").join(std::ffi::OsStr::from_bytes(b"\xff")), "x").unwrap();
        assert_eq!(disk.scan("", None, 10, 100).await.unwrap().len(), 5);
    }
}

/// No `disk`, a listagem não segue links simbólicos: um link para fora da raiz não expõe nada.
#[cfg(unix)]
#[tokio::test]
async fn disk_listing_does_not_follow_symbolic_links() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("segredo"), "fora da raiz").unwrap();
    let store = storage(&dir, "test", vec![]).unwrap();
    store.put(&key("docs/a"), "a").await.unwrap();
    let docs = dir.path().join("storage/docs");
    std::os::unix::fs::symlink(outside.path(), docs.join("fora")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("segredo"), docs.join("link")).unwrap();
    let page = store.list("docs", None, 10).await.unwrap();
    assert_eq!(page.entries.iter().map(|e| e.key.to_string()).collect::<Vec<_>>(), ["docs/a"]);
}

/// O envio direto com tipos aceitos: o pedido é conferido pela extensão, e a confirmação, pelos
/// primeiros bytes do pendente, lidos com `Range` antes da cópia; o recusado sai do bucket e a
/// chave final nunca o recebe (ADR 0457).
#[tokio::test]
async fn s3_direct_uploads_check_the_kind_of_the_pending_file_before_the_copy() {
    use axum::http::StatusCode;
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_vars(&endpoint)).unwrap();
    let minutes = std::time::Duration::from_secs(300);
    let (prefix, images) = ("users/avatar", [FileKind::Png, FileKind::Jpeg]);
    let request = |name: Option<&str>, size| UploadRequest { file_name: name.map(str::to_owned), size };
    let confirm = |key: &str| UploadConfirmation { key: key.to_owned() };
    let send = async |upload: &DirectUpload, body: &'static [u8]| {
        let headers: Vec<(&str, &str)> = upload.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        raw_request("PUT", &upload.url, &headers, body).await.0
    };

    // O pedido: a extensão do nome precisa ser de um tipo aceito, e a chave leva a do tipo.
    let jpeg =
        store.start_direct_upload_as(prefix, &request(Some("Foto.JPEG"), 19), minutes, &images).unwrap().unwrap();
    assert!(jpeg.key.as_str().starts_with("users/avatar/") && jpeg.key.as_str().ends_with(".jpg"), "{:?}", jpeg.key);
    for name in [Some("foto.svg"), Some("foto"), None, Some("contrato.pdf")] {
        let err = store.start_direct_upload_as(prefix, &request(name, 10), minutes, &images).unwrap_err();
        assert_eq!((err.status(), err.code()), (StatusCode::UNSUPPORTED_MEDIA_TYPE, "RORS-WEB-415"), "{name:?}");
        assert_eq!(err.detail(), "O nome do arquivo precisa terminar com .png ou .jpg.");
    }

    // O conteúdo bate: confirmado com o tipo, lendo só os primeiros bytes do pendente.
    assert_eq!(send(&jpeg, b"\xff\xd8\xff\xe0\0\x10JFIF\0ficticio").await, 200);
    bucket.requests.lock().unwrap().clear();
    let done = store.finish_direct_upload_as(prefix, &confirm(jpeg.key.as_str()), &images).await.unwrap();
    assert_eq!((done.kind, done.size), (Some(FileKind::Jpeg), 19));
    let pending = format!("GET /loja-arquivos/.rors-uploads/{} bytes=0-11", jpeg.key);
    let copied = format!("GET /loja-arquivos/{} bytes=0-11", jpeg.key);
    assert_eq!(bucket.seen("GET "), [pending, copied], "só os primeiros bytes, antes e depois da cópia");

    // Um PNG com o conteúdo de um SVG: `415`, o pendente sai do bucket, e nada é copiado.
    let fake = store.start_direct_upload_as(prefix, &request(Some("a.png"), 22), minutes, &images).unwrap().unwrap();
    assert_eq!(send(&fake, b"<svg><script></script>").await, 200);
    let err = store.finish_direct_upload_as(prefix, &confirm(fake.key.as_str()), &images).await.unwrap_err();
    assert_eq!((err.status(), err.code()), (StatusCode::UNSUPPORTED_MEDIA_TYPE, "RORS-WEB-415"));
    assert_eq!(err.detail(), "O conteúdo do arquivo não é de um tipo aceito: envie PNG ou JPEG.");
    let objects = bucket.objects.lock().unwrap().keys().cloned().collect::<Vec<_>>();
    assert!(!objects.iter().any(|k| k.contains(fake.key.as_str())), "nem pendente nem final: {objects:?}");

    // Um JPEG numa chave `.png`: o conteúdo precisa ser o tipo da extensão da chave.
    let other = store.start_direct_upload_as(prefix, &request(Some("b.png"), 19), minutes, &images).unwrap().unwrap();
    assert_eq!(send(&other, b"\xff\xd8\xff\xe0\0\x10JFIF\0ficticio").await, 200);
    let err = store.finish_direct_upload_as(prefix, &confirm(other.key.as_str()), &images).await.unwrap_err();
    assert_eq!(err.code(), "RORS-WEB-415");
    // Uma chave com a extensão de um tipo fora da lista nem chega ao bucket.
    let err = store.finish_direct_upload_as(prefix, &confirm("users/avatar/x.gif"), &images).await.unwrap_err();
    assert_eq!(err.code(), "RORS-WEB-415");

    // Um serviço que ignora as pré-condições copia outro conteúdo, enviado entre a leitura do
    // tipo e a cópia: a chave final é conferida de novo e apagada com o pendente.
    let raced = store.start_direct_upload_as(prefix, &request(Some("c.png"), 12), minutes, &images).unwrap().unwrap();
    assert_eq!(send(&raced, b"\x89PNG\r\n\x1a\n\0\0\0\r").await, 200);
    *bucket.careless_copy.lock().unwrap() = Some(Bytes::from_static(b"<svg></svg>!"));
    let err = store.finish_direct_upload_as(prefix, &confirm(raced.key.as_str()), &images).await.unwrap_err();
    assert_eq!(err.code(), "RORS-WEB-415");
    let objects = bucket.objects.lock().unwrap().keys().cloned().collect::<Vec<_>>();
    assert!(!objects.iter().any(|k| k.contains(raced.key.as_str())), "nem pendente nem final: {objects:?}");

    // Sem lista, a confirmação aceita tudo e informa o tipo; um arquivo vazio não tem tipo.
    let any = store.start_direct_upload(prefix, &request(Some("v.bin"), 0), minutes).unwrap().unwrap();
    assert_eq!(send(&any, b"").await, 200);
    let done = store.finish_direct_upload(prefix, &confirm(any.key.as_str())).await.unwrap();
    assert_eq!((done.kind, done.size), (None, 0));

    // Fora do `s3`, a chave já é o arquivo final: o de outro tipo é recusado e fica.
    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    assert_eq!(memory.start_direct_upload_as(prefix, &request(Some("a.png"), 3), minutes, &images).unwrap(), None);
    let k = key("users/avatar/a.png");
    memory.put(&k, "<svg/>").await.unwrap();
    let err = memory.finish_direct_upload_as(prefix, &confirm(k.as_str()), &images).await.unwrap_err();
    assert_eq!(err.code(), "RORS-WEB-415");
    assert!(memory.exists(&k).await.unwrap(), "o arquivo final não é apagado pela confirmação");
    memory.put(&k, &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..]).await.unwrap();
    let done = memory.finish_direct_upload_as(prefix, &confirm(k.as_str()), &images).await.unwrap();
    assert_eq!(done.kind, Some(FileKind::Png));
}

/// Fora do `s3` não há pendente: a confirmação de um arquivo acima do limite (gravado antes de o
/// limite baixar) o recusa sem apagá-lo, ou a action `/confirm` apagaria um arquivo já confirmado.
#[tokio::test]
async fn disk_confirmation_refuses_a_file_over_the_limit_without_deleting_it() {
    let dir = tempfile::tempdir().unwrap();
    let k = key("leases/contract/a.pdf");
    storage(&dir, "test", vec![]).unwrap().put(&k, "0123456789").await.unwrap();
    let lower = storage(&dir, "test", vec![("RORS__STORAGE__MAX_OBJECT_BYTES", "8".to_owned())]).unwrap();
    let err = lower.confirm_upload(&k).await.unwrap_err().to_string();
    assert!(err.contains("RORS-STOR-003"), "{err}");
    let err =
        lower.finish_direct_upload("leases/contract", &UploadConfirmation { key: k.to_string() }).await.unwrap_err();
    assert_eq!(err.status(), axum::http::StatusCode::PAYLOAD_TOO_LARGE);
    assert!(storage(&dir, "test", vec![]).unwrap().exists(&k).await.unwrap(), "o arquivo confirmado continua");
}

#[tokio::test]
async fn direct_uploads_need_a_bucket_and_confirmation_works_everywhere() {
    let dir = tempfile::tempdir().unwrap();
    let disk = storage(&dir, "test", vec![]).unwrap();
    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    for store in [disk, memory] {
        let minutes = std::time::Duration::from_secs(60);
        assert_eq!(store.presigned_upload("avatars", None, 3, minutes).unwrap(), None, "receba pela action");
        let k = key("avatars/a.txt");
        assert_eq!(store.confirm_upload(&k).await.unwrap(), None);
        store.put(&k, "abc").await.unwrap();
        assert_eq!(store.confirm_upload(&k).await.unwrap(), Some(3));
    }
}

#[tokio::test]
async fn presigned_downloads_need_a_bucket_and_a_bounded_expiry() {
    let (endpoint, _bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let s3 = storage(&dir, "test", s3_vars(&endpoint)).unwrap();
    let k = key("a.txt");
    let secs = std::time::Duration::from_secs;
    for expires in [secs(0), std::time::Duration::from_millis(999), secs(7 * 86_400 + 1)] {
        let err = s3.presigned_download(&k, "a.txt", expires).unwrap_err().to_string();
        assert!(err.contains("RORS-STOR-007") && err.contains("entre 1 segundo e 7 dias"), "{expires:?}: {err}");
    }
    assert!(s3.presigned_download(&k, "a.txt", secs(1)).unwrap().is_some());
    let week = s3.presigned_download(&k, "a.txt", secs(7 * 86_400)).unwrap().unwrap();
    assert!(week.contains("&X-Amz-Expires=604800&"), "{week}");

    // Sem bucket não há endereço próprio: `None`, e a action serve com `download_range`.
    let disk = storage(&dir, "test", vec![]).unwrap();
    let memory = storage(&dir, "test", vec![("RORS__STORAGE__SERVICE", "memory".to_owned())]).unwrap();
    for store in [disk, memory] {
        assert_eq!(store.presigned_download(&k, "a.txt", secs(60)).unwrap(), None);
        assert!(store.presigned_download(&k, "a.txt", secs(0)).is_err(), "o prazo vale para todo serviço");
    }
}

#[tokio::test]
async fn s3_streams_big_writes_in_parts_and_small_ones_in_a_single_put() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_parts_vars(&endpoint)).unwrap();

    // 11 MiB e 3 bytes: duas partes cheias e a última com o resto.
    let content: Vec<u8> = (0..2 * PART + 1024 * 1024 + 3).map(|i| (i % 251) as u8).collect();
    let written = store.put_stream(&key("videos/aula.bin"), pieces(&content, None, false)).await.unwrap();
    assert_eq!(written, u64::try_from(content.len()).unwrap());
    assert_eq!(bucket.objects.lock().unwrap().get("/loja-arquivos/videos/aula.bin").unwrap().as_ref(), &content[..]);
    assert_eq!(bucket.seen("POST /loja-arquivos/videos/aula.bin?uploads=").len(), 1);
    let parts = bucket.seen("PUT /loja-arquivos/videos/aula.bin?partNumber=");
    assert_eq!(parts.len(), 3, "{parts:?}");
    assert_eq!(bucket.seen("POST /loja-arquivos/videos/aula.bin?uploadId=").len(), 1);
    assert!(bucket.seen("PUT /loja-arquivos/videos/aula.bin ").is_empty(), "nenhum PUT do arquivo inteiro");
    assert!(bucket.uploads.lock().unwrap().is_empty(), "nenhum envio aberto");

    // Exatamente uma parte: um envio de uma parte só, concluído.
    let exact: Vec<u8> = vec![9; PART];
    store.put_stream(&key("exato.bin"), pieces(&exact, None, false)).await.unwrap();
    assert_eq!(bucket.objects.lock().unwrap().get("/loja-arquivos/exato.bin").unwrap().len(), PART);

    // Menor que uma parte: um `PUT` só, como antes.
    bucket.requests.lock().unwrap().clear();
    store.put_stream(&key("pequeno.txt"), Chunks::ok(&["a,b\n", "1,2\n"])).await.unwrap();
    assert_eq!(bucket.requests.lock().unwrap().clone(), ["PUT /loja-arquivos/pequeno.txt"]);
}

#[tokio::test]
async fn s3_failed_or_abandoned_part_uploads_are_aborted_and_keep_the_old_object() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_parts_vars(&endpoint)).unwrap();
    let big: Vec<u8> = vec![1; PART + 1024 * 1024];

    // A origem falha depois da primeira parte: o envio é cancelado e a versão antiga fica.
    store.put(&key("doc.bin"), "versao-antiga").await.unwrap();
    let failing = pieces(&big, Some(std::io::Error::other("conexão do cliente caiu")), false);
    let err = store.put_stream(&key("doc.bin"), failing).await.unwrap_err();
    assert!(matches!(err, StorageError::Source { .. }), "{err:?}");
    assert_eq!(bucket.seen("DELETE /loja-arquivos/doc.bin?uploadId=").len(), 1);
    assert_eq!(store.get(&key("doc.bin")).await.unwrap().as_deref(), Some(&b"versao-antiga"[..]));

    // O bucket responde `200` com um erro no corpo ao juntar: é falha, e o envio é cancelado.
    let err = store.put_stream(&key("erro-200/x.bin"), pieces(&big, None, false)).await.unwrap_err();
    assert!(matches!(err, StorageError::Io { action: "gravar", .. }), "{err:?}");
    assert!(!bucket.objects.lock().unwrap().contains_key("/loja-arquivos/erro-200/x.bin"));
    assert_eq!(bucket.seen("DELETE /loja-arquivos/erro-200/x.bin?uploadId=").len(), 1, "a recusa cancela");

    // A gravação abandonada no meio (o *future* descartado): o envio é cancelado em segundo plano.
    let abandoned_key = key("abandonado.bin");
    let abandoned = store.put_stream(&abandoned_key, pieces(&big, None, true));
    assert!(tokio::time::timeout(std::time::Duration::from_secs(2), abandoned).await.is_err());
    for _ in 0..50 {
        if !bucket.seen("DELETE /loja-arquivos/abandonado.bin?uploadId=").is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(bucket.seen("DELETE /loja-arquivos/abandonado.bin?uploadId=").len(), 1);
    assert!(bucket.uploads.lock().unwrap().is_empty(), "nenhuma parte esquecida no bucket");
}

#[tokio::test]
async fn s3_an_unclear_completion_is_reported_as_uncertain_and_never_aborted() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_parts_vars(&endpoint)).unwrap();
    let big: Vec<u8> = vec![2; PART + 1];

    // Resposta cortada ao juntar: o bucket pode ter juntado. Cancelar agora poderia valer depois
    // do objeto novo existir; o erro diz que o resultado é incerto.
    let err = store.put_stream(&key("resposta-cortada/a.bin"), pieces(&big, None, false)).await.unwrap_err();
    assert!(matches!(err, StorageError::Io { action: "confirmar se gravou", .. }), "{err:?}");
    assert!(err.to_string().contains("RORS-STOR-004") && err.to_string().contains("confirmar se gravou"), "{err}");
    assert!(bucket.seen("DELETE /loja-arquivos/resposta-cortada/").is_empty(), "nada cancelado");

    // A gravação abandonada enquanto o bucket junta: o `Drop` também não cancela.
    let slow_key = key("juntar-devagar/b.bin");
    let slow = store.put_stream(&slow_key, pieces(&big, None, false));
    assert!(tokio::time::timeout(std::time::Duration::from_secs(1), slow).await.is_err());
    assert_eq!(bucket.seen("POST /loja-arquivos/juntar-devagar/b.bin?uploadId=").len(), 1, "chegou a juntar");
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(bucket.seen("DELETE /loja-arquivos/juntar-devagar/").is_empty(), "nada cancelado");
}

#[test]
fn a_part_buffer_never_holds_more_than_one_part() {
    let part = 5 * 1024 * 1024 + 7;
    let mut buffer = PartBuffer::new(part);
    let mut parts = Vec::new();
    for _ in 0..200 {
        let mut chunk = Bytes::from(vec![3u8; 64 * 1024 + 1]);
        while !chunk.is_empty() {
            chunk = buffer.fill(chunk);
            assert!(buffer.bytes.capacity() <= part, "capacidade {} > parte {part}", buffer.bytes.capacity());
            if buffer.is_full() {
                parts.push(buffer.take().len());
            }
        }
    }
    assert_eq!(parts, [part, part], "duas partes cheias, do tamanho exato");
    assert_eq!(buffer.take().len(), 200 * (64 * 1024 + 1) - 2 * part, "o resto fica para a última parte");
    assert!(buffer.is_empty());
}

#[test]
fn s3_configuration_is_checked_at_boot() {
    let dir = tempfile::tempdir().unwrap();
    let refused = |env: &str, extra: Vec<(&'static str, String)>| {
        let vars = extra.into_iter().fold(s3_vars("http://127.0.0.1:9000"), |vars, (n, v)| set(vars, n, &v));
        storage(&dir, env, vars).unwrap_err()
    };
    let cases = [
        ("test", vec![("RORS__STORAGE__S3__BUCKET", "Loja_Arquivos".into())], "não é um nome de bucket"),
        ("test", vec![("RORS__STORAGE__S3__BUCKET", "".into())], "não é um nome de bucket"),
        ("test", vec![("RORS__STORAGE__S3__REGION", "US East".into())], "não é uma região"),
        ("test", vec![("RORS__STORAGE__S3__SECRET_ACCESS_KEY", "".into())], "RORS__STORAGE__S3__SECRET_ACCESS_KEY"),
        ("test", vec![("RORS__STORAGE__S3__TIMEOUT", "20m".into())], "entre 1s e 10m"),
        ("test", vec![("RORS__STORAGE__S3__PART_SIZE", "1048576".into())], "entre 5242880 (5 MiB"),
        ("production", vec![], "`http://` só vale em `development` e `test`"),
        ("test", vec![("RORS__STORAGE__S3__ENDPOINT", "ftp://bucket".into())], "precisa ser `https://`"),
        ("test", vec![("RORS__STORAGE__S3__ENDPOINT", "https://u:s3nh4@minio.local".into())], "usuário e senha"),
        ("test", vec![("RORS__STORAGE__S3__ENDPOINT", "https://minio.local/base".into())], "caminho"),
        ("test", vec![("RORS__STORAGE__S3__PATH_STYLE", "false".into())], "ligue `storage.s3.path_style`"),
    ];
    for (env, extra, expected) in cases {
        let err = refused(env, extra);
        assert!(err.contains("RORS-STOR-001") && err.contains(expected), "{expected}: {err}");
        assert!(!err.contains(S3_SECRET) && !err.contains("s3nh4"), "a mensagem não repete credenciais: {err}");
    }
    let vars = set(s3_vars("https://minio.local"), "RORS__STORAGE__S3__ENDPOINT", "");
    assert!(storage(&dir, "production", vars).is_ok(), "sem endpoint, o do AWS S3 com HTTPS");
    let vars = set(s3_vars("http://127.0.0.1:9000"), "RORS__STORAGE__S3__ALLOW_INSECURE_HTTP", "true");
    let internal = storage(&dir, "production", vars).expect("HTTP pela rede interna, ligado de propósito (ADR 0468)");
    let minute = std::time::Duration::from_secs(60);
    assert_eq!(
        internal.presigned_download(&key("a/b.pdf"), "b.pdf", minute).unwrap(),
        None,
        "o download passa pelo app"
    );
    assert!(internal.presigned_upload("a", Some("b.pdf"), 10, minute).unwrap().is_none(), "o envio passa pela action");
}

// O serviço `s3` contra um bucket de verdade (ADR 0465): roda só com `RORS_TEST_S3_ENDPOINT`
// e as demais `RORS_TEST_S3_*`, e é obrigatório com `RORS_TEST_REQUIRE_S3=1`. Grava num prefixo
// único por execução e apaga tudo no fim. Nenhuma mensagem mostra as chaves de acesso.

/// As variáveis do `Storage` no bucket de `RORS_TEST_S3_*`, ou `None` sem elas.
fn real_s3_vars() -> Option<Vec<(&'static str, String)>> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let Some(endpoint) = var("RORS_TEST_S3_ENDPOINT") else {
        assert!(
            std::env::var_os("RORS_TEST_REQUIRE_S3").is_none(),
            "RORS_TEST_REQUIRE_S3 está definida, mas RORS_TEST_S3_ENDPOINT não"
        );
        return None;
    };
    let required = |name: &str| var(name).unwrap_or_else(|| panic!("{name} é obrigatória com RORS_TEST_S3_ENDPOINT"));
    Some(vec![
        ("RORS__STORAGE__SERVICE", "s3".into()),
        ("RORS__STORAGE__S3__ENDPOINT", endpoint),
        ("RORS__STORAGE__S3__BUCKET", required("RORS_TEST_S3_BUCKET")),
        ("RORS__STORAGE__S3__REGION", var("RORS_TEST_S3_REGION").unwrap_or_else(|| "us-east-1".into())),
        ("RORS__STORAGE__S3__PATH_STYLE", var("RORS_TEST_S3_PATH_STYLE").unwrap_or_else(|| "true".into())),
        ("RORS__STORAGE__S3__ACCESS_KEY_ID", required("RORS_TEST_S3_ACCESS_KEY_ID")),
        ("RORS__STORAGE__S3__SECRET_ACCESS_KEY", required("RORS_TEST_S3_SECRET_ACCESS_KEY")),
        ("RORS__STORAGE__S3__PART_SIZE", PART.to_string()),
        ("RORS__STORAGE__MAX_OBJECT_BYTES", (64 * 1024 * 1024).to_string()),
    ])
}

/// Uma requisição HTTP/1.1 simples a `url` (só `http://`), para as URLs pré-assinadas.
async fn http_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &'static [u8],
) -> (u16, Vec<(String, String)>, Bytes) {
    use http_body_util::BodyExt as _;
    let parsed = url::Url::parse(url).expect("URL pré-assinada");
    assert_eq!(parsed.scheme(), "http", "o teste das URLs pré-assinadas fala só `http://`");
    let authority = format!("{}:{}", parsed.host_str().unwrap(), parsed.port_or_known_default().unwrap());
    let stream = tokio::net::TcpStream::connect(&authority).await.expect("conecta ao bucket");
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await.unwrap();
    tokio::spawn(connection);
    let path = &url[url.find(parsed.path()).unwrap()..];
    let mut request = hyper::Request::builder().method(method).uri(path).header("host", &authority);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if method != "GET" {
        request = request.header("content-length", body.len());
    }
    let response = sender.send_request(request.body(http_body_util::Full::new(Bytes::from_static(body))).unwrap());
    let response = response.await.expect("o bucket responde");
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or_default().to_owned()))
        .collect();
    (status, headers, response.into_body().collect().await.unwrap().to_bytes())
}

#[tokio::test]
async fn the_s3_service_works_against_a_real_bucket() {
    let Some(vars) = real_s3_vars() else { return };
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", vars).expect("serviço s3 do bucket real");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    bucket_contract(&store, &format!("rors-teste/{}-{nanos}", std::process::id())).await;
}

#[tokio::test]
async fn the_real_bucket_contract_passes_on_the_fake_bucket() {
    let (endpoint, bucket) = fake_bucket().await;
    let dir = tempfile::tempdir().unwrap();
    let store = storage(&dir, "test", s3_parts_vars(&endpoint)).unwrap();
    bucket_contract(&store, "rors-teste/falso").await;
    let left: Vec<String> = bucket.objects.lock().unwrap().keys().cloned().collect();
    assert!(left.is_empty(), "o roteiro apaga o que gravou: {left:?}");
}

/// O roteiro do serviço `s3` num bucket: tudo sob `run/`, apagado no fim.
async fn bucket_contract(store: &Storage, run: &str) {
    let at = |name: &str| key(&format!("{run}/{name}"));

    // Gravar, conferir, ler e abrir.
    assert!(!store.exists(&at("a.txt")).await.unwrap());
    assert_eq!(store.get(&at("a.txt")).await.unwrap(), None);
    assert_eq!(store.put(&at("a.txt"), "a,b\n1,2\n").await.unwrap(), 8);
    assert!(store.exists(&at("a.txt")).await.unwrap());
    assert_eq!(store.get(&at("a.txt")).await.unwrap().as_deref(), Some(&b"a,b\n1,2\n"[..]));
    let file = store.open(&at("a.txt")).await.unwrap().expect("o objeto existe");
    assert_eq!(file.len(), 8);
    assert!(file.modified().is_some(), "o bucket informa o `Last-Modified`");

    // Ler em pedaços e só um trecho (`Range`).
    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    store.put(&at("b.bin"), content.clone()).await.unwrap();
    let (_, all, err) = drain(store.open(&at("b.bin")).await.unwrap().unwrap().into_stream()).await;
    assert_eq!((err, all.len()), (None, content.len()));
    assert!(all == content, "o conteúdo volta igual");
    let file = store.open(&at("b.bin")).await.unwrap().unwrap();
    let (_, part, err) = drain(file.into_range(100_000..=100_009).await.unwrap()).await;
    assert_eq!(err, None);
    assert_eq!(part, content.get(100_000..=100_009).unwrap());

    // Envio em partes: mais que `storage.s3.part_size` (5 MiB) numa gravação em *streaming*.
    let big: Vec<u8> = (0..(2 * PART + 123_457)).map(|i| (i % 253) as u8).collect();
    assert_eq!(store.put_stream(&at("c.bin"), pieces(&big, None, false)).await.unwrap(), big.len() as u64);
    let stored = store.get(&at("c.bin")).await.unwrap().expect("o objeto em partes existe");
    assert!(stored.as_ref() == big.as_slice(), "as partes voltam na ordem");

    // Listar em páginas de dois.
    store.put(&at("d/e.txt"), "e").await.unwrap();
    let (mut keys, mut after) = (Vec::new(), None::<String>);
    loop {
        let page = store.list(run, after.as_deref(), 2).await.unwrap();
        assert!(page.entries.len() <= 2);
        keys.extend(page.entries.into_iter().map(|e| e.key.as_str().to_owned()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let expected: Vec<String> = ["a.txt", "b.bin", "c.bin", "d/e.txt"].iter().map(|n| format!("{run}/{n}")).collect();
    assert_eq!(keys, expected);

    // URL pré-assinada de download: o bucket aceita a assinatura, e outra chave não.
    let five_minutes = std::time::Duration::from_secs(300);
    let url = store.presigned_download(&at("a.txt"), "relatório.csv", five_minutes).unwrap().unwrap();
    let (status, headers, body) = http_request("GET", &url, &[], b"").await;
    assert_eq!((status, body.as_ref()), (200, &b"a,b\n1,2\n"[..]), "download pré-assinado");
    let disposition = headers.iter().find(|(k, _)| k == "content-disposition").map(|(_, v)| v.as_str());
    assert!(disposition.is_some_and(|d| d.starts_with("attachment;")), "{disposition:?}");
    let forged = url.replace("/a.txt?", "/b.bin?");
    assert_eq!(http_request("GET", &forged, &[], b"").await.0, 403, "trocar a chave derruba a assinatura");

    // Envio direto do navegador: tamanho errado é recusado; o certo grava e é confirmado.
    let upload = store.presigned_upload(&format!("{run}/diretos"), Some("Foto.PNG"), 5, five_minutes).unwrap().unwrap();
    let headers: Vec<(&str, &str)> = upload.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(http_request("PUT", &upload.url, &headers, b"123456").await.0, 403, "outro tamanho");
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), None, "ainda não enviado");
    assert_eq!(http_request("PUT", &upload.url, &headers, b"12345").await.0, 200, "envio direto");
    assert_eq!(store.confirm_upload(&upload.key).await.unwrap(), Some(5));
    assert_eq!(store.get(&upload.key).await.unwrap().as_deref(), Some(&b"12345"[..]));

    // Apagar: tudo o que este teste gravou sai do bucket.
    assert!(store.delete(&at("a.txt")).await.unwrap());
    assert!(!store.delete(&at("a.txt")).await.unwrap(), "apagar de novo devolve `false`");
    for name in ["b.bin", "c.bin", "d/e.txt"] {
        assert!(store.delete(&at(name)).await.unwrap(), "{name}");
    }
    assert!(store.delete(&upload.key).await.unwrap());
    let left = store.list(run, None, 10).await.unwrap();
    assert!(left.entries.is_empty() && left.next.is_none(), "{:?}", left.entries);
}

#[test]
fn the_real_bucket_test_is_required_only_when_asked() {
    // Sem `RORS_TEST_S3_ENDPOINT`, o teste do bucket real passa sem rodar, a menos que
    // `RORS_TEST_REQUIRE_S3` peça; com ela, falha dizendo o que falta.
    if std::env::var_os("RORS_TEST_S3_ENDPOINT").is_some() {
        return;
    }
    let required = std::env::var_os("RORS_TEST_REQUIRE_S3").is_some();
    let outcome = std::panic::catch_unwind(real_s3_vars);
    assert_eq!(outcome.is_err(), required);
}
