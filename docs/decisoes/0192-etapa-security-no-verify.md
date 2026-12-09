# 0192. Etapa `security` no `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0137](0137-check-security.md), [ADR 0188](0188-check-security-confere-as-regras-do-boot.md), [ADR 0031](0031-rors-build.md), [docs/07 `rors build`](../07-cli.md#rors-build), [docs/14 §14.7](../14-ia-nativa.md#147-verificação-qualidade-e-aprovação-humana)

## Contexto

A docs/07 prevê o `rors check` no pipeline do `rors build`. O build começa pelo `rors verify`, que já rodava o `check authz`, o `boundaries` e o `i18n`, mas não o `rors check security`. Depois do [ADR 0188](0188-check-security-confere-as-regras-do-boot.md), o `check security` conhece as regras que o boot recusa em cada ambiente estrito (`RORS-SEC-003`, `RORS-SEC-006`) e o `[[security.csrf.skip]]` sem motivo (`RORS-SEC-004`). Sem a etapa, um build gerava o pacote de um app que não sobe em produção, e o erro só aparecia no deploy.

## Decisão

1. O `rors verify` ganha a etapa **`security`**, logo depois da `authz`. Ela roda o mesmo exame do `rors check security`, sem compilar, e por isso entra também no `rors build`.
2. **Erro é falha, também fora do CI.** Diferente da `authz` e da `i18n`, que só avisam localmente, os erros dessa etapa são configurações que o boot recusaria. Avisar e deixar o build seguir seria falhar aberto.
3. **Exceção com motivo passa.** A etapa sai `passed`, com o número de exceções no motivo ("N exceção(ões) com motivo"), para lembrar a revisão no PR sem bloquear.
4. **Pode ser desligada.** `security` entra na lista do `[verify] skip` do `rors.toml`, e a etapa sai `skipped` com o motivo, visível no relatório, como as outras.
5. O `rors check sql` continua fora do pipeline: ele precisa de um banco, e o `verify` não exige um.

## Alternativas consideradas

- **Rodar o `cargo run -- check security`:** custaria uma compilação e não acrescenta nada, porque o exame lê só arquivos.
- **Aviso localmente, falha no CI:** deixaria passar, numa máquina sem `CI`, um `rors build` cujo pacote o boot recusa.

## Consequências

- Um projeto com proteção desligada sem motivo num ambiente estrito deixa de passar no `rors verify`. A correção é a mesma do boot: declarar o motivo em `[security.allow_insecure]` num arquivo versionado.
- O relatório JSON do `verify` ganha uma etapa (`name: "security"`); quem lê as etapas pelo nome não é afetado.
