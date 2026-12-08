---
name: rors-i18n
description: Textos traduzidos num projeto Rust on Rails - mensagens Fluent em config/locales, t! conferido na compilação, plural, todos os idiomas e rors check i18n. Use ao criar ou mudar qualquer texto que o usuário final lê.
---

# Textos e traduções no RoRs

As mensagens ficam em arquivos Fluent (`config/locales/<idioma>/*.ftl`), embutidos no binário por `rors::locales!()` e registrados com `.i18n(..)` no `src/lib.rs`. O idioma padrão é `i18n.default_locale` (padrão `pt-BR`).

## 1. Chave e mensagem em todos os idiomas

Use chaves no formato `<fatia>-<contexto>-<mensagem>` e escreva a mensagem em **todos** os idiomas de `config/locales/`, não só no padrão:

```ftl
# config/locales/pt-BR/app.ftl
orders-checkout-total = Total: { $total }
orders-items = { $count ->
    [0] Nenhum item
    [one] { $count } item
   *[other] { $count } itens
}
```

- Plural e variações ficam na mensagem (seletores do Fluent), nunca em `if` no código.
- Não concatene pedaços de frases traduzidas: a ordem das palavras muda entre idiomas. Uma frase é uma mensagem, com argumentos.
- Arquivo `.ftl` novo só é visto com `cargo::rerun-if-changed=config/locales` no `build.rs`, que o `rors new` já cria.

## 2. Use com `t!`

```rust
#[action(GET "/pedidos/{id}", name = "orders.show")]
pub async fn show(locale: Locale, Path(id): Path<i64>) -> Result<Json<Value>> {
    Ok(Json(json!({ "items": t!(locale, "orders-items", count = 3) })))
}
```

- `t!` confere na compilação que a chave existe em todos os idiomas e que os argumentos são exatamente as variáveis da mensagem. O erro de compilação diz o que falta: corrija o `.ftl` ou os argumentos, não troque por texto fixo.
- O extrator `Locale` escolhe o idioma por `?locale=`, pela preferência gravada com `locale.remember(&session)` e pelo `Accept-Language`. Fora de requisições (jobs, e-mails), use `ctx.i18n().locale("en")`.
- `t!` devolve `String` sem escapar HTML. Em HTML montado à mão, use `rors::html::escape`.
- No React (preset `fullstack`), rode `rors contracts`, que gera o `i18n.ts` com `t("chave", { arg })` tipado.

## 3. Confira

```bash
rors check i18n --json        # MCP: check { kind: "i18n" }
```

- `RORS-I18N-006`: a mensagem falta em algum idioma. Escreva a tradução, não a apague do outro.
- `RORS-I18N-007` (aviso): uma chave sem uso. Apague-a, ou confirme que a chave é montada em tempo de execução.
- Explique qualquer código com `rors explain <código>` (MCP: `explain`).

## 4. Teste

Teste a resposta em mais de um idioma (`?locale=en` e o padrão) e o caso de plural com 0, 1 e vários.

## 5. Pronto

```bash
rors check i18n
rors verify --impact
```
