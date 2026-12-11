---
name: rors-security-review
description: Revisa a segurança das mudanças num projeto Rust on Rails antes do PR (entradas, autorização, segredos, SQL, erros e padrões inseguros). Use antes de abrir um pull request ou ao mexer em autenticação, dados de usuário ou configuração.
---

# Revisão de segurança no RoRs

Revise o diff da branch contra a base do PR (`git diff <base>...`) item por item. Para cada problema, aponte arquivo e linha e corrija antes do PR.

## Entradas

- Todo corpo JSON é um struct com `#[serde(deny_unknown_fields)]`; para gravar, um `#[derive(Changeset)]` só com os campos permitidos (sem *mass assignment*).
- Limites explícitos: paginação com máximo, tamanhos com `#[validate(length(max = ..))]`.
- Caminhos de arquivo vindos de fora nunca são concatenados: normalize e confine à raiz permitida.

## SQL

- Consultas pelo query builder ou por `sql!("… WHERE id = {id}")`: o valor vira parâmetro. Nunca monte SQL com `format!`.
- `sql!(unchecked: …)` precisa de justificativa no PR.

## Autorização

- Toda action que altera estado ou lê dados de outra pessoa verifica o **dono** do recurso, não só se há login.
- As actions geradas por `rors generate resource` são públicas: não vão para produção sem proteção. Com `rors generate auth`, exija login com `accounts::current_user` e confira o dono do recurso, não só o login.
- A decisão fica numa policy (função que devolve `Decision`) aplicada com a instrução `authorize!(..)?;` no corpo da action, antes de qualquer efeito. `#[action(.., skip_authz = "motivo")]` só em actions que não decidem acesso a dados de terceiros (login, cadastro, contato, própria conta).
- Rode `rors check authz`: toda action de comando listada ali (`RORS-SEC-020`) precisa de `authorize!(..)?;` ou de `skip_authz`. Confira cada `skip_authz` listado e o motivo dele.
- O `check authz` não confere leituras (`GET`): uma action que mostra dados de outra pessoa (`GET /orders/{id}`) também precisa de `authorize!(..)?;` ou de filtrar pelo dono.

## Segredos e erros

- Nada de segredo no código, em `rors.toml` ou em `config/*.toml`: segredos entram por variável de ambiente `RORS__SECAO__CHAVE`.
- Não leia nem exiba `.env` ou `config/credentials/*`.
- Logs e respostas de erro não trazem senhas, tokens, dados pessoais, SQL nem stack trace. Use `AppError` com código `RORS-*`.

## Padrões inseguros

Recuse no diff: CORS `*` com credenciais, cookies sem `Secure`/`HttpOnly`/`SameSite`, TLS desligado fora de desenvolvimento (`allow_insecure_tls`), modo debug em produção, credenciais padrão, `unsafe`, criptografia feita à mão (use crates auditadas; senhas com Argon2id).

Rode `rors check security`: ele lista cada exceção de segurança com o motivo (`allow_insecure`, `csrf_skip`, `skip_authz`). Confira que cada uma nova no diff se justifica; `[[security.csrf.skip]]` sem `reason` falha com `RORS-SEC-004`.

## Dependências

Crate nova precisa de motivo no PR. Prefira as que o framework já usa.

## Pronto

- `rors verify` verde.
- Lista dos itens verificados no PR.
- Qualquer dúvida sobre autorização ou criptografia vai para revisão humana: não decida sozinho.
