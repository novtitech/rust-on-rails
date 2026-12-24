//! `rors generate layout <pasta>` (ADR 0447): o `layout.tsx` de uma pasta de páginas, que
//! envolve as páginas da pasta e das subpastas dentro do `AppLayout`.

use std::path::Path;

use anyhow::{Result, bail};
use heck::ToUpperCamelCase as _;

use super::Plan;

/// O código do `@rors/react`, que só o preset `fullstack` tem.
const RORS_REACT: &str = "web/src/rors/index.ts";
/// O boot do React, que passa os layouts por pasta ao `createBridgeApp`.
const MAIN_TSX: &str = "web/src/main.tsx";
/// Mais fundo que isto, a pasta é quase certamente um engano.
const MAX_DEPTH: usize = 8;

/// O plano e os avisos.
#[derive(Debug)]
pub struct LayoutPlan {
    pub plan: Plan,
    pub warnings: Vec<String>,
}

/// O componente gerado: só a moldura, com o lembrete de que o acesso não se decide aqui.
const LAYOUT_TSX: &str = r#"import type { ReactNode } from "react";

/**
 * Layout das páginas de `src/pages/__DIR__/` e das subpastas (ADR 0447): envolve cada uma
 * dentro do `AppLayout` e não remonta entre as navegações da pasta.
 *
 * É só visual. Quem decide o acesso é a action no servidor (`Current<User>`, policy e
 * `authorize!`); uma checagem aqui não protege nada, porque o navegador é do usuário.
 */
export default function __NAME__Layout({ children }: { children: ReactNode }) {
  return <section className="mx-auto max-w-5xl p-4">{children}</section>;
}
"#;

/// Planeja `web/src/pages/<dir>/layout.tsx`.
///
/// # Errors
///
/// Projeto sem `web/`, pasta inválida ou layout que já existe.
pub fn layout(root: &Path, dir: &str) -> Result<LayoutPlan> {
    if !root.join(RORS_REACT).is_file() {
        bail!("este projeto não tem frontend ({RORS_REACT} não existe): layouts de páginas vêm do preset `fullstack`");
    }
    let dir = dir.trim_matches('/');
    let segments: Vec<&str> = dir.split('/').collect();
    let valid = |s: &&str| {
        !s.is_empty()
            && s.len() <= 64
            && s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    };
    if dir.is_empty() || segments.len() > MAX_DEPTH || !segments.iter().all(valid) {
        bail!(
            "pasta de páginas inválida `{dir}`: use de 1 a {MAX_DEPTH} partes separadas por `/`, cada uma em minúsculas \
             ASCII, dígitos, `_` ou `-`, como `admin` ou `admin/reports`. O layout global é o `web/src/layouts/AppLayout.tsx`"
        );
    }
    let name = segments.join("_").to_upper_camel_case();
    let content = LAYOUT_TSX.replace("__DIR__", dir).replace("__NAME__", &name);
    let mut plan = Plan::default();
    plan.create(root, &format!("web/src/pages/{dir}/layout.tsx"), content)?;

    let mut warnings = Vec::new();
    // Projetos de antes do ADR 0447 não passam os layouts ao `createBridgeApp`.
    let main = std::fs::read_to_string(root.join(MAIN_TSX)).unwrap_or_default();
    if !main.contains("layout.tsx") {
        warnings.push(format!(
            "{MAIN_TSX} não passa os layouts por pasta ao `createBridgeApp`, e este layout não vai aparecer. Acrescente \
             `layouts: import.meta.glob(\"./pages/**/layout.tsx\", {{ eager: true }})`, tire os layouts das páginas com \
             `pages: import.meta.glob([\"./pages/**/*.tsx\", \"!./pages/**/layout.tsx\"])` e traga o \
             `web/src/rors/layouts.ts` e o `app.tsx` de um projeto novo (ADR 0447)"
        ));
    }
    Ok(LayoutPlan { plan, warnings })
}
