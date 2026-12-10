//! Ferramenta `mail_preview` (docs/14 §14.5): os e-mails que a entrega `file` gravou em
//! `mailer.file_dir`, lidos das cópias `.json` sem compilar nem rodar o app.

use std::path::Path;

use rors_core::admin::CapturedMail;
use serde_json::{Value, json};

use super::tools::ToolError;

/// Mais e-mails listados.
const MAX_LISTED: usize = 50;
/// Maior cópia `.json` lida.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// A pasta de `mailer.file_dir` (padrão `tmp/mails`), confinada à raiz.
fn mail_dir(root: &Path) -> Result<std::path::PathBuf, ToolError> {
    let config = rors_core::config::ConfigLoader::new(root)
        .load()
        .map_err(|e| ToolError::args(format!("configuração inválida: {e}")))?;
    let dir = config.framework().mailer.file_dir.clone();
    super::confined(root, &dir).map_err(|e| ToolError::args(format!("`mailer.file_dir = \"{dir}\"`: {e}")))
}

fn read(dir: &Path, id: &str) -> Option<CapturedMail> {
    let path = dir.join(format!("{id}.json"));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mail: CapturedMail = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    (mail.id == id).then_some(mail)
}

/// Sem `id`, a lista (do mais novo ao mais antigo, sem corpo); com `id`, o e-mail inteiro.
pub(crate) fn preview(root: &Path, id: Option<&str>) -> Result<Value, ToolError> {
    let dir = mail_dir(root)?;
    if let Some(id) = id {
        if !CapturedMail::is_valid_id(id) {
            return Err(ToolError::args(format!(
                "`id` inválido: `{id}`; use um id da lista (32 caracteres hexadecimais)"
            )));
        }
        let mail = read(&dir, id).ok_or_else(|| ToolError::args(format!("o e-mail `{id}` não existe")))?;
        return Ok(json!({ "status": "ok", "mail": mail, "untrusted_data": true }));
    }
    let mut ids: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_owned))
            .filter(|id| CapturedMail::is_valid_id(id))
            .collect(),
        // Nenhum e-mail entregue ainda.
        Err(_) => Vec::new(),
    };
    // UUID v7: a ordem do nome é a da entrega.
    ids.sort_unstable_by(|a, b| b.cmp(a));
    let total = ids.len();
    let mails: Vec<Value> = ids
        .iter()
        .filter_map(|id| read(&dir, id))
        .take(MAX_LISTED)
        .map(|m| json!({ "id": m.id, "at_ms": m.at_ms, "from": m.from, "to": m.to, "subject": m.subject }))
        .collect();
    Ok(json!({
        "status": "ok",
        "dir": dir.strip_prefix(root).unwrap_or(&dir).display().to_string().replace('\\', "/"),
        "total": total,
        "mails": mails,
        "untrusted_data": true
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(root: &Path, id: &str, subject: &str) {
        let dir = root.join("tmp/mails");
        std::fs::create_dir_all(&dir).unwrap();
        let mail = CapturedMail::new(
            id,
            1,
            "Loja <nao-responda@exemplo.invalid>",
            vec!["cliente@exemplo.invalid".into()],
            None,
            subject,
            "Corpo do e-mail.",
            None,
        );
        std::fs::write(dir.join(format!("{id}.json")), serde_json::to_vec(&mail).unwrap()).unwrap();
    }

    #[test]
    fn lists_newest_first_without_bodies_and_reads_one_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(preview(root, None).unwrap()["total"], 0);
        let old = "0190a0b0c0d070008000000000000001";
        let new = "0190a0b0c0d070008000000000000002";
        capture(root, old, "Bem-vindo");
        capture(root, new, "Redefina sua senha");
        std::fs::write(root.join("tmp/mails/x.json"), "{}").unwrap();

        let list = preview(root, None).unwrap();
        assert_eq!(list["total"], 2);
        assert_eq!(list["mails"][0]["subject"], "Redefina sua senha");
        assert!(list["mails"][0].get("text").is_none(), "a lista não traz o corpo");
        assert_eq!(list["untrusted_data"], true);

        let one = preview(root, Some(old)).unwrap();
        assert_eq!(one["mail"]["text"], "Corpo do e-mail.");
        assert!(preview(root, Some("../../etc/passwd")).unwrap_err().message.contains("`id` inválido"));
        assert!(preview(root, Some(&"f".repeat(32))).unwrap_err().message.contains("não existe"));
    }

    #[test]
    fn file_dir_outside_the_project_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/default.toml"), "[mailer]\nfile_dir = \"../fora\"\n").unwrap();
        let err = preview(dir.path(), None).unwrap_err().message;
        assert!(err.contains("mailer.file_dir"), "{err}");
    }
}
