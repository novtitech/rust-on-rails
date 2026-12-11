//! Escape de HTML para quem monta HTML à mão (`Html(format!(..))`).

/// Escapa `&`, `<`, `>`, `"` e `'`: o resultado é seguro como texto e como valor de atributo
/// entre aspas. Use em todo valor vindo de usuário, de dados ou de `t!`.
///
/// ```
/// assert_eq!(rors_web::html::escape("<b>Ana & \"Bia\"</b>"), "&lt;b&gt;Ana &amp; &quot;Bia&quot;&lt;/b&gt;");
/// ```
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
