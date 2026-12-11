//! `rors generate decision "<título>"` (ADR 0214): o ADR seguinte em `docs/decisions/`, a pasta
//! que a memória dos agentes (`memory_search`) e o recurso `rors://decisions/{id}` já leem.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::Plan;

/// Pasta dos ADRs do projeto.
pub(crate) const DIR: &str = "docs/decisions";
/// Tamanho máximo do título, em caracteres.
const MAX_TITLE: usize = 120;
/// Tamanho máximo do trecho do nome do arquivo que vem do título.
const MAX_SLUG: usize = 60;
/// O maior número de ADR (quatro dígitos).
const MAX_NUMBER: u32 = 9999;

/// `rors generate decision "<título>"`: `docs/decisions/NNNN-<título>.md` com o modelo de ADR,
/// numerado depois do maior que já existe. `now` são os segundos Unix, para a data.
pub fn decision(root: &Path, title: &str, now: u64) -> Result<Plan> {
    let title = check_title(title)?;
    let slug = slug(title);
    if slug.is_empty() {
        bail!("o título `{title}` não tem letras nem dígitos para o nome do arquivo; use um título descritivo");
    }
    let number = next_number(root)?;
    let file = format!("{DIR}/{number:04}-{slug}.md");
    let mut plan = Plan::default();
    plan.create(root, &file, body(number, title, &date(now)?))?;
    Ok(plan)
}

/// O título sem espaços nas pontas: de 1 a [`MAX_TITLE`] caracteres, sem quebra de linha nem
/// caracteres de controle (ele vira a primeira linha do Markdown).
fn check_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() {
        bail!("o título da decisão está vazio; ex.: rors g decision \"Filas no PostgreSQL\"");
    }
    if title.chars().count() > MAX_TITLE {
        bail!("o título da decisão passa de {MAX_TITLE} caracteres; resuma e deixe o resto para o Contexto");
    }
    if title.chars().any(char::is_control) {
        bail!("o título da decisão tem quebra de linha ou caractere de controle; use uma linha só");
    }
    Ok(title)
}

/// Minúsculas ASCII e `-`: acentos do português viram a letra base, o resto separa palavras.
fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        let c = fold(c);
        if c.is_ascii_alphanumeric() {
            if out.len() >= MAX_SLUG {
                break;
            }
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn fold(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    }
}

/// O número seguinte ao maior `NNNN-*.md` da pasta (1 se não há nenhum).
fn next_number(root: &Path) -> Result<u32> {
    let dir = root.join(DIR);
    if !dir.is_dir() {
        return Ok(1);
    }
    let mut highest = 0;
    for entry in fs::read_dir(&dir).with_context(|| format!("lendo {}", dir.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let Some(digits) = name.strip_suffix(".md").and_then(|n| n.get(..4)) else { continue };
        if name.as_bytes().get(4) != Some(&b'-') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        highest = highest.max(digits.parse::<u32>().unwrap_or(0));
    }
    if highest >= MAX_NUMBER {
        bail!("{DIR} já chegou ao ADR {MAX_NUMBER}; o número tem quatro dígitos");
    }
    Ok(highest + 1)
}

/// `AAAA-MM-DD` em UTC.
fn date(now: u64) -> Result<String> {
    let secs = i64::try_from(now).context("data fora do intervalo")?;
    let date = time::OffsetDateTime::from_unix_timestamp(secs).context("data fora do intervalo")?.date();
    Ok(format!("{:04}-{:02}-{:02}", date.year(), u8::from(date.month()), date.day()))
}

fn body(number: u32, title: &str, date: &str) -> String {
    format!(
        "# {number:04}. {title}

- **Status:** Proposta
- **Data:** {date}
- **Autores:**

## Contexto

<!-- O problema, as forças em jogo e o que acontece se nada mudar. -->

## Decisão

<!-- O que foi decidido, em frases curtas e verificáveis. -->

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
|  |  |

## Consequências

<!-- O que fica mais fácil, o que fica mais difícil e o que precisa ser acompanhado. -->
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-09 12:00:00 UTC.
    const NOW: u64 = 1_796_817_600;

    fn write(root: &Path, rel: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "# x\n").unwrap();
    }

    #[test]
    fn the_first_decision_is_0001_with_the_template() {
        let dir = tempfile::tempdir().unwrap();
        let plan = decision(dir.path(), "  Filas no PostgreSQL  ", NOW).unwrap();
        let text = plan.content("docs/decisions/0001-filas-no-postgresql.md").expect("o ADR");
        assert!(text.starts_with("# 0001. Filas no PostgreSQL\n\n- **Status:** Proposta\n- **Data:** 2026-12-09\n"));
        for section in ["## Contexto", "## Decisão", "## Alternativas consideradas", "## Consequências"] {
            assert!(text.contains(section), "{section}: {text}");
        }
    }

    #[test]
    fn the_number_follows_the_highest_existing_one() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "docs/decisions/0002-a.md");
        write(dir.path(), "docs/decisions/0017-b.md");
        write(dir.path(), "docs/decisions/README.md");
        write(dir.path(), "docs/decisions/9999.md");
        write(dir.path(), "docs/decisions/12345-c.md");
        write(dir.path(), "docs/decisions/0099-rascunho.txt");
        let plan = decision(dir.path(), "Cache de sessão", NOW).unwrap();
        assert!(plan.content("docs/decisions/0018-cache-de-sessao.md").is_some(), "{:?}", plan.preview());
    }

    #[test]
    fn the_slug_folds_accents_and_is_short() {
        assert_eq!(slug("Autorização: ABAC com Cedar (v2)!"), "autorizacao-abac-com-cedar-v2");
        assert_eq!(slug("Ação/reação — Ñandú"), "acao-reacao-nandu");
        assert_eq!(slug(&"palavra ".repeat(20)).len(), MAX_SLUG);
        assert!(!slug(&"palavra ".repeat(20)).ends_with('-'));
        assert_eq!(slug("日本語"), "");
    }

    #[test]
    fn invalid_titles_and_a_full_folder_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        for (title, expected) in [
            ("   ", "vazio"),
            ("linha\noutra", "quebra de linha"),
            (&"a".repeat(MAX_TITLE + 1), "120"),
            ("日本語", "letras nem dígitos"),
        ] {
            let err = decision(dir.path(), title, NOW).unwrap_err().to_string();
            assert!(err.contains(expected), "{title:?}: {err}");
        }
        assert!(decision(dir.path(), &"á".repeat(MAX_TITLE), NOW).is_ok(), "conta caracteres, não bytes");

        write(dir.path(), "docs/decisions/9999-ultima.md");
        assert!(decision(dir.path(), "Outra", NOW).unwrap_err().to_string().contains("9999"));
    }
}
