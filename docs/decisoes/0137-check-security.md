# ADR 0137: `rors check security`, as exceções de segurança com o motivo

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/09 e o docs/17 §17.6 dizem que desligar uma proteção "fica registrado e visível" e que a exceção "aparece no `rors check security` como exceção justificada". As exceções já existiam em três lugares (`[security.allow_insecure]`, `[[security.csrf.skip]]` e `skip_authz` no `#[action]`), mas não havia um comando que as reunisse: quem revisava precisava procurar em cada arquivo de configuração e em cada action. O `rors check authz` mostra os `skip_authz`, mas compila e executa o app.

## Decisão

`rors check security [--json]` lê o projeto sem compilar e lista cada exceção de segurança com o motivo:

- `allow_insecure`: cada chave com motivo de `[security.allow_insecure]` no `rors.toml` e em `config/*.toml` (os `credentials*` não são lidos), com o arquivo;
- `csrf_skip`: cada `[[security.csrf.skip]]`, com o `path` e o arquivo;
- `skip_authz`: cada `#[action(.., skip_authz = "motivo")]` em `src/`, com a rota, o arquivo e a linha (lido com o `syn`, até 5.000 arquivos de até 1 MiB).

Um `[[security.csrf.skip]]` sem `reason` é erro `RORS-SEC-004`, o mesmo do boot, e o comando sai com `1`. Um `skip_authz` vazio nem compila, e um `allow_insecure` vazio não desliga nada (o boot recusa com `RORS-SEC-003`), então não são listados. Com exceções, todas com motivo, o comando sai com `0`: são decisões revisadas, não falhas.

O `--json` traz `status` (`ok` ou `error`), `exceptions` (com `kind`, `file`, `line` quando há, `subject` e `reason`) e `errors`. A ferramenta MCP `check` ganha `kind: "security"`, e a skill `rors-security-review` manda rodar o comando.

## Alternativas consideradas

- **Etapa no `rors verify`:** as exceções com motivo não são problema e virariam ruído em todo verify. O verify já falha no que importa (`authz`, zonas protegidas com `Approved-By:`), e o `rors build` avisa das proteções desligadas fora de `development` e `test`.
- **Ler as exceções do app compilado (como o `check authz`):** daria as rotas exatas, mas custa uma compilação e não funciona com o projeto quebrado, justamente quando um agente mais precisa do inventário.
- **Falhar quando há exceção:** obrigaria a desligar o comando em todo projeto com webhook ou login.

## Consequências

- Revisão humana e agentes têm uma lista única, com arquivo e linha, do que foi desligado e por quê.
- As demais regras que o docs/09 atribui ao `rors check security` (códigos `RORS-SEC-0xx` conferidos estaticamente) podem entrar no mesmo comando depois, como novos `kind` ou em `errors`.
