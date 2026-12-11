//! Paridade entre o servidor (`Locale::text`, o mesmo do `t!`) e o `i18n.ts` gerado (ADR 0047):
//! o mesmo `.ftl`, as mesmas chaves e argumentos, o mesmo texto.
//!
//! Roda o TypeScript com o `node` (22.18 ou mais novo remove os tipos sozinho). Sem `node` no
//! `PATH`, o teste avisa e não compara.

#![expect(clippy::unwrap_used, reason = "teste: falhar cedo é a asserção")]

use std::process::Command;
use std::sync::Arc;

use rors_i18n::{Arg, I18n, LocaleFile};
use serde_json::{Value, json};

const EN: &str = include_str!("fixtures/locales/en/app.ftl");
const PT: &str = include_str!("fixtures/locales/pt-BR/app.ftl");

fn files() -> Vec<LocaleFile> {
    vec![
        LocaleFile { locale: "en", path: "config/locales/en/app.ftl", source: EN },
        LocaleFile { locale: "pt-BR", path: "config/locales/pt-BR/app.ftl", source: PT },
    ]
}

/// Um caso: idioma, chave e argumentos.
type Case = (&'static str, &'static str, Vec<(&'static str, Value)>);

/// Casos: idioma, chave e argumentos (`n:` antes do nome faz do valor um número).
fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for locale in ["en", "pt-BR"] {
        cases.push((locale, "greeting", vec![("name", json!("Ana"))]));
        cases.push((locale, "greeting", vec![("name", json!("Ana\u{202E}lufitué"))]));
        cases.push((locale, "greeting", vec![]));
        for count in [0.0, 1.0, 2.0, 5.0, 1.5, 21.0, 100.0] {
            cases.push((locale, "items", vec![("count", json!(count))]));
        }
        cases.push((locale, "items", vec![("count", json!("1"))]));
        for n in [1.0, 2.0, 3.0, 4.0, 11.0, 12.0, 13.0, 21.0, 22.0, 23.0, 101.0, 111.0] {
            cases.push((locale, "place", vec![("n", json!(n))]));
        }
        for amount in [3.0, 3.5, 1.23456, 0.0, -2.0] {
            cases.push((locale, "price", vec![("amount", json!(amount))]));
        }
        cases.push((locale, "literal", vec![]));
        for gender in ["female", "male", "x", "1"] {
            cases.push((locale, "pronoun", vec![("gender", json!(gender))]));
        }
        cases.push((locale, "pronoun", vec![("gender", json!(1.0))]));
        cases.push((locale, "brand-upper", vec![]));
        cases.push((locale, "reference", vec![("name", json!("Bia")), ("count", json!(1.0))]));
        cases.push((locale, "uses-attribute", vec![("what", json!("tudo"))]));
        cases.push((locale, "multiline", vec![("name", json!("Caio"))]));
        cases.push((locale, "nested", vec![("name", json!("Duda"))]));
        cases.push((locale, "missing-ref", vec![]));
        cases.push((locale, "only-default", vec![]));
    }
    cases
}

fn server(i18n: &Arc<I18n>, locale: &str, key: &str, args: &[(&str, Value)]) -> String {
    let args: Vec<(&str, Arg)> = args
        .iter()
        .map(|(name, value)| {
            let arg = match value {
                Value::Number(n) => Arg::Number(n.as_f64().unwrap()),
                other => Arg::Text(other.as_str().unwrap().to_owned()),
            };
            (*name, arg)
        })
        .collect();
    i18n.locale(locale).text(key, &args).unwrap_or_else(|| key.to_owned())
}

#[test]
fn the_generated_typescript_formats_like_the_server() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("`node` não encontrado no PATH: a paridade do i18n.ts não foi conferida");
        return;
    }
    let sources: Vec<rors_contract::FtlSource<'_>> =
        files().iter().map(|f| rors_contract::FtlSource { locale: f.locale, path: f.path, source: f.source }).collect();
    let ts = rors_contract::i18n_ts(&sources, "en").expect("i18n.ts");
    let i18n = Arc::new(I18n::new(&files(), "en").unwrap());
    let cases = cases();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("i18n.ts"), &ts).unwrap();
    let input: Vec<Value> = cases
        .iter()
        .map(|(locale, key, args)| {
            let args: serde_json::Map<String, Value> = args.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
            json!({ "locale": locale, "key": key, "args": args })
        })
        .collect();
    std::fs::write(dir.path().join("cases.json"), serde_json::to_string(&input).unwrap()).unwrap();
    std::fs::write(
        dir.path().join("run.ts"),
        "import { readFileSync } from \"node:fs\";\n\
         import { setLocale, t } from \"./i18n.ts\";\n\
         const cases = JSON.parse(readFileSync(new URL(\"./cases.json\", import.meta.url), \"utf8\"));\n\
         const out = cases.map((c: { locale: string; key: string; args: object }) => {\n\
           setLocale(c.locale);\n\
           return (t as (k: string, a?: object) => string)(c.key, c.args);\n\
         });\n\
         process.stdout.write(JSON.stringify(out));\n",
    )
    .unwrap();
    let output = Command::new("node")
        .args(["--disable-warning=ExperimentalWarning", "run.ts"])
        .current_dir(dir.path())
        .output()
        .expect("node");
    assert!(output.status.success(), "{}\n{ts}", String::from_utf8_lossy(&output.stderr));
    let browser: Vec<String> = serde_json::from_slice(&output.stdout).expect("JSON do node");
    let mut differences = Vec::new();
    for ((locale, key, args), got) in cases.iter().zip(&browser) {
        let want = server(&i18n, locale, key, args);
        if &want != got {
            differences.push(format!("{locale} {key} {args:?}\n  servidor:   {want:?}\n  TypeScript: {got:?}"));
        }
    }
    assert!(differences.is_empty(), "{} diferença(s):\n{}", differences.len(), differences.join("\n"));
    assert_eq!(browser.len(), cases.len());
}
