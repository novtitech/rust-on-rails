# 0258. `rors check security` nas crates do workspace

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0137](0137-check-security.md), [ADR 0192](0192-etapa-security-no-verify.md), [ADR 0257](0257-check-crypto-no-workspace.md)

## Contexto

O ADR 0257 levou o `rors check crypto` às crates de `[workspace] members` e deixou os demais checks estáticos para depois. O `rors check security` lista cada `#[action(.., skip_authz = "motivo")]` para revisão no PR, mas lia só o `src/` da raiz. Uma action isenta de autorização numa crate em `crates/` não aparecia no relatório nem na etapa `security` do `rors verify`. O `rors check authz` roda o próprio app e já vê as actions de todas as crates.

## Decisão

1. **O `rors check security` lê o `src/` de cada crate do workspace,** além do `src/` da raiz.
2. **Os membros saem da mesma leitura do ADR 0257,** agora num módulo comum (`rors-cli/src/workspace.rs`). As regras não mudam:
   - caminhos relativos e o glob de um nível `pasta/*`, sem os de `exclude`;
   - nada fora da raiz: membros com caminho absoluto, com `..`, com outro glob ou atrás de um link simbólico ficam de fora.
3. **Um `src/` que é link simbólico não é seguido,** também na raiz.
4. **O `allow_insecure` e o `csrf_skip` não mudam:** eles vêm do `rors.toml` e de `config/`, que são do app, não das crates.
5. **Fora deste incremento:**
   - o `rors check boundaries`: as regras dele são sobre as fatias de `src/features/`, e uma crate do workspace não é uma fatia. Ele pede um desenho próprio, como a dependência entre crates no `Cargo.toml`;
   - os globs com mais de um nível (chegaram no [ADR 0319](0319-globs-de-varios-niveis-no-workspace.md), com `*` em qualquer parte; o `**` continua de fora).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o relatório só com o app e contar com o `rors check authz` | O `check authz` diz se a action tem autorização, não lista as isenções com o motivo para revisão |

## Consequências

- **Positivas:**
  - toda isenção de autorização do projeto aparece no relatório e na etapa `security` do `rors verify`;
  - os checks estáticos de segurança leem os membros da mesma forma.
- **Negativas:** nenhuma nova; o limite de arquivos lidos é o mesmo, somado entre as crates.

## Verificação

- O teste `skip_authz_in_a_workspace_crate_is_listed_too` (`rors-cli/src/security_check.rs`) confere a isenção numa crate de `crates/*`.
- Os testes do ADR 0257 em `crypto_check.rs` continuam cobrindo a leitura dos membros, agora no módulo comum.
- Um projeto gerado com `members = [".", "crates/*"]`:
  ```text
    ⚠ skip_authz `POST /webhooks/pix` (crates/legado/src/actions.rs:1): assinado pelo PSP
  ✔ 1 exceção(ões) de segurança, todas com motivo; revise-as no PR
  ```
