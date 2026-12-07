# 0049. `rors generate mailer` (M5.12)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0007](0007-geradores-de-dados.md), [ADR 0023](0023-mailer.md), [ADR 0048](0048-templates-de-email.md), [docs/06](../06-estrutura-de-pastas.md), [docs/07](../07-cli.md)

## Contexto

O ADR 0048 trouxe os templates de e-mail com `#[derive(MailTemplate)]`. Um e-mail novo pede o mesmo conjunto de arquivos:
- o struct com o derive e os caminhos certos;
- dois templates;
- um teste que renderiza os dois.

O docs/07 lista `rors generate mailer`, e o docs/06 põe os e-mails da fatia em `mailers.rs`, com os templates em `templates/`. Os ADRs 0023 e 0048 deixaram o gerador para depois.

## Decisão

1. **`rors generate mailer <fatia> <email>…`**, com `--dry-run` e `--json`, como os outros geradores (ADR 0007). Também pela ferramenta MCP `generate` (`kind: "mailer"`, um e-mail por chamada em `name`, com `slice`).
2. **A fatia precisa existir** (`src/features/<fatia>/mod.rs`). Senão, o erro sugere `rors generate slice`. O gerador não cria fatias soltas só com e-mails.
3. **Para cada e-mail** (snake_case, até 20 por chamada):
   - em `mailers.rs`, o struct `<Email>Mail` com `#[derive(Debug, MailTemplate)]`, um campo `name: String` de exemplo e a constante `SUBJECT`, tirada do nome (`pedido_enviado` → `Pedido enviado`);
   - `to_mail(to) -> Result<Mail, MailError>`, que monta o `Mail` com o assunto e os corpos;
   - `templates/<email>.txt` e `templates/<email>.html`;
   - um módulo de teste no `mailers.rs` que renderiza o e-mail, confere o assunto, o texto, o escape do HTML (`Ana <b>` vira `Ana &#60;b&#62;`) e a validação do `Mail`.
4. **Nada é sobrescrito.**
   - Um `mailers.rs` existente recebe o código no fim e só os `use` que faltam.
   - O `mod.rs` da fatia ganha `pub mod mailers;` uma vez. O módulo é público para que jobs e actions de outras fatias usem os e-mails e para que o compilador não acuse código morto.
   - Um struct ou um template com o mesmo nome faz o gerador recusar tudo, sem gravar nada.
5. **Aviso sem `.mailer()`** no `src/lib.rs`: o e-mail compila e o teste passa, mas enviar exige `.mailer()`, `mailer.from` e, para `deliver_later`, `.jobs()`.
6. **Fora deste incremento:**
   - campos escolhidos na linha de comando;
   - assunto pelo I18n;
   - previews de templates sem enviar;
   - `#[mailer]`, com vários e-mails num struct.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `rors g mailer <Nome> [métodos]`, como o Rails, com uma classe e um método por e-mail | No RoRs cada e-mail é um struct com os próprios dados, e um mailer com métodos precisaria do `#[mailer]`, que ainda não existe |
| Um arquivo `.rs` por e-mail (`mailers/boas_vindas.rs`) | Mais arquivos e um `mod.rs` a mais, para structs de poucas linhas. O docs/06 já prevê um `mailers.rs` por fatia |
| Teste em `tests/` com `TestApp` | O e-mail não precisa do app para renderizar. O teste no módulo é mais rápido e fica ao lado do código |
| Criar a fatia quando ela não existe | Uma fatia só com e-mails, sem actions, esconde um erro de digitação no nome |

## Consequências

- **Positivas:**
  - um e-mail novo começa com o struct, os templates e o teste certos, conferidos pelo `rors verify`;
  - agentes têm a mesma operação pelo MCP, em simulação por padrão.
- **Negativas e riscos:**
  - o campo `name` de exemplo precisa ser trocado pelos dados reais do e-mail;
  - o assunto sai do nome em snake_case e pode precisar de ajuste.
- **Migração e compatibilidade:**
  - comando novo e `kind: "mailer"` novo no MCP, sem mudança nos outros;
  - nenhuma chave de configuração e nenhum código de erro novo.
