---
name: rors-auth-policy
description: Login, papéis e permissões num projeto Rust on Rails - policies que devolvem Decision, authorize! antes de qualquer efeito, dono do registro, skip_authz com motivo, rors check authz e testes de matriz de acesso. Use ao criar ou mudar quem pode ver ou alterar algo.
---

# Autorização no RoRs

Negar por padrão: toda action que altera estado ou lê dados de outra pessoa decide o acesso explicitamente. Autenticação e policies são zona sensível: toda mudança aqui passa por revisão humana no PR, e o projeto pode protegê-las em `[ai.protected]`.

## 1. Login

- Sem autenticação no projeto, gere com `rors g auth` (MCP: `generate { kind: "auth" }`, que simula por padrão). Não escreva login, hash de senha nem sessão à mão.
- Na action, `current_user(&ctx, &session)` devolve o `User` ou `401`.

## 2. A policy

Uma policy é uma função pura na fatia (`policies.rs` ou `policy.rs`) que devolve `rors::policy::Decision`:

```rust
pub fn update(user: &User, post: &Post) -> Decision {
    Decision::from(post.author_id == user.id).with_reason("only_author_updates")
}
```

- O motivo é um código fixo (`with_reason`), nunca dados do usuário: ele vai para o log.
- Verifique o **dono do registro**, não só o login. Estar logado não dá acesso aos dados de outra pessoa.
- Para recursos com dono gerados pelo `scaffold`, use `rors g scaffold <Record> --owner`.

## 3. `authorize!` antes de qualquer efeito

```rust
let user = current_user(&ctx, &session).await?;
let post = Post::find(id, &db).await?;
authorize!(policy::update(&user, &post))?;
let form = body.parse()?;   // depois do authorize!: o 403 vem antes do 422
```

- Negado é `403` com `RORS-SEC-021` e mensagem genérica. O motivo fica só no log.
- Com corpo JSON, receba `body: Body<Form>` e faça o `parse` depois do `authorize!`: quem não pode alterar não descobre o formato do corpo pelos erros.
- Uma action de comando que não decide acesso a dados de terceiros declara o motivo: `#[action(POST "/session", skip_authz = "login")]`. Nunca use `skip_authz` para calar o aviso.

## 4. Confira

```bash
rors check authz --json             # actions de comando sem authorize! nem skip_authz (RORS-SEC-020)
rors explain action posts.update    # rota, acesso e middleware efetivos (MCP: explain_action)
```

## 5. Teste a matriz de acesso

Para cada action protegida, um teste por linha da matriz:

| Quem | Esperado |
|------|----------|
| sem login | `401` |
| outra pessoa logada | `403`, e nada mudou no banco |
| o dono (ou o papel certo) | sucesso |

Confira também que o `403` vem antes da validação do corpo e que a resposta negada não traz dados do recurso. Siga a `rors-security-review` antes do PR.

## 6. Pronto

```bash
rors check authz
rors verify --impact
```
