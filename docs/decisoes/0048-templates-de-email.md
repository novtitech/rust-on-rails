# 0048. Templates de e-mail com Askama (M5.11)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0024](0024-redefinicao-de-senha.md), [ADR 0037](0037-preview-de-emails-no-painel.md), [docs/03](../03-arquitetura-interna.md), [docs/06](../06-estrutura-de-pastas.md)

## Contexto

O ADR 0023 trouxe o `Mail` com corpo em texto e em HTML montados no código, e deixou para depois os templates Askama, com HTML e texto verificados na compilação. O docs/06 põe os templates de e-mail na fatia (`accounts/templates/`), e o docs/01 escolhe o Askama para templates de servidor.

Sem templates:
- o texto do e-mail fica num `format!` no meio da action ou do job, difícil de ler e de revisar;
- o HTML é montado à mão, e cada valor vindo do usuário precisa ser escapado à mão. Esquecer um escape é uma injeção de HTML no e-mail;
- uma variável renomeada só quebra quando alguém lê o e-mail.

## Decisão

1. **`#[derive(MailTemplate)]`** (`rors::mailer::MailTemplate`, também no `prelude`) num struct cujos campos são as variáveis dos templates:

   ```rust
   #[derive(MailTemplate)]
   #[mail(text = "templates/contact_message.txt", html = "templates/contact_message.html")]
   pub struct ContactMessage<'a> {
       pub email: &'a str,
       pub message: &'a str,
   }

   let mail = Mail::new(STORE_INBOX, "Contato pelo site")
       .with_template(&ContactMessage { email, message: &form.message })?;
   ```

   - O derive implementa o trait `MailTemplate` (`render_text` e `render_html`).
   - `Mail::with_template` põe os dois corpos e tira um HTML anterior quando o template não tem HTML.
   - Structs com tempos de vida e parâmetros genéricos são aceitos.
2. **Os caminhos são relativos ao arquivo `.rs` do struct**, como no docs/06: os templates ficam na fatia, ao lado do código que os usa.
   - O derive acha o arquivo pelo `Span::local_file` e passa ao Askama o caminho absoluto.
   - Template ausente é erro de compilação com o caminho procurado.
   - Fora do `cargo` (sem arquivo-fonte), o derive dá erro de compilação em vez de procurar em outra pasta.
3. **Texto obrigatório, HTML opcional e escapado:**
   - `text` termina em `.txt` e sai sem escape;
   - `html` termina em `.html`, e o Askama escapa os valores (`<`, `>`, `&`, `"`, `'`);
   - outra extensão é erro de compilação. Assim, um template de HTML nunca sai sem escape por causa do nome do arquivo;
   - `{{ valor|safe }}` continua possível no HTML. Ele desliga o escape de propósito, e a revisão do template precisa conferir de onde vem o valor.
4. **Conferido na compilação.** A sintaxe dos templates e as variáveis são checadas pelo `rustc`:
   - uma variável que não é campo do struct dá erro apontando para o derive (`no field \`emial\``);
   - mudar um template recompila o crate.
5. **O projeto não depende do `askama`.**
   - O `rors-macros` gera o código pelo `askama_derive`, com o runtime em `::rors::__private::askama`.
   - As versões do `askama` e do `askama_derive` ficam travadas juntas no workspace (`=0.16.1`), porque o código gerado depende do runtime da mesma versão.
   - Sem as features `config` (`askama.toml`) e `code-in-doc`. Os caminhos já vêm absolutos do derive.
6. **Erro de renderização** é o `RORS-MAIL-005`: um `Display` de valor que falha ou um filtro que recusa o valor. Na prática, com campos de texto e números, a renderização não falha.
7. **O `rors g auth` usa templates** no e-mail de redefinição de senha:
   - `accounts/templates/password_reset.txt` e `.html`, com o link num `<a href>` escapado;
   - o struct não implementa `Debug`, porque o link leva o token;
   - o e-mail é montado antes de gravar o token. Se o template falhar, nada fica salvo.
8. **Fora deste incremento:**
   - `#[mailer]`, com um struct por mailer e métodos por e-mail;
   - layouts prontos e o preset Tailwind com CSS inline (docs/05). Um template já pode usar `{% extends "layout.html" %}` com caminho relativo a ele;
   - assunto vindo do template ou do I18n (`t!`). Hoje o assunto continua no `Mail::new`;
   - `rors g mailer`;
   - preview de um template sem enviar (o painel `/_rors/mail` mostra os e-mails capturados).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `#[derive(askama::Template)]` direto no projeto | O projeto teria de depender do `askama` na versão certa, e cada e-mail precisaria de dois structs (texto e HTML) ligados à mão ao `Mail` |
| Templates em `templates/` na raiz do crate, padrão do Askama | Separa o e-mail da fatia que o envia, contra o docs/06. O caminho relativo ao `.rs` deixa a fatia inteira numa pasta |
| `askama.toml` gerado com `dirs = ["src"]` | Mais um arquivo no projeto, e os caminhos ainda seriam longos (`features/accounts/templates/..`) |
| Templates interpretados em tempo de execução (Tera, MiniJinja) | Erro de variável só aparece quando o e-mail é enviado, e os arquivos precisariam ir junto com o binário |
| Liberar qualquer extensão no HTML | Um `.htm` ou `.txt` em `html` sairia sem escape, sem aviso |

## Consequências

- **Positivas:**
  - texto e HTML do e-mail ficam em arquivos legíveis na fatia, conferidos pelo `rustc`;
  - o HTML escapa os valores por padrão, inclusive os vindos do usuário;
  - a API do `Mail` não muda: `with_template` é um atalho para `with_text` e `with_html`.
- **Negativas e riscos:**
  - duas dependências novas na compilação (`askama_derive`, `askama_parser`) e o runtime `askama` no binário;
  - a mensagem de erro de uma variável errada cita o invólucro gerado (`__ContactMessageMailText`), não o struct;
  - o `rust-analyzer` pode não saber o arquivo-fonte e mostrar o erro do item 2 no editor, mesmo com o `cargo build` passando.
- **Migração e compatibilidade:**
  - nada muda para quem usa `with_text` e `with_html`;
  - API nova: o derive e o trait `MailTemplate`, `Mail::with_template`, a variante `MailError::Render` e `rors::__private::askama`;
  - código de erro novo: `RORS-MAIL-005`;
  - nenhuma chave de configuração nova;
  - projetos já gerados pelo `rors g auth` continuam com o texto no código; os novos recebem os templates.
