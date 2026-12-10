---
name: verificando-pronto
description: Executa a definição de pronto do repositório Rust on Rails (formatação, clippy, testes, supply chain e checagens de contrato) e só declara a tarefa concluída com evidências. Use antes de dizer que algo está pronto, antes de commitar e antes de abrir um pull request.
---

# Verificando pronto

Regra: **sem evidência não há "pronto"**. Não escreva "deve funcionar", "provavelmente passa" ou "testes passando" sem ter executado os comandos nesta sessão e lido a saída.

## Checklist

Copie e marque conforme avança:

```
- [ ] 1. cargo fmt --all -- --check
- [ ] 2. cargo clippy --workspace --all-targets -- -D warnings
- [ ] 3. cargo test --workspace
- [ ] 4. cargo deny check            (se cargo-deny estiver instalado)
- [ ] 5. Contratos tocados pelo diff conferidos (ver abaixo)
- [ ] 6. Mudou template da CLI? projeto gerado passa em `rors verify`
- [ ] 7. git diff revisado: nada fora do escopo, nenhum segredo, nenhum dbg!/todo!/println! esquecido
```

Falhou algum passo: corrija a causa (não silencie com `#[allow]`, `#[ignore]` ou `--no-verify`) e **reexecute do passo que falhou em diante**.

## Contratos a conferir

Para cada contrato que o diff toca, siga a coluna **Como conferir** de [`.claude/referencias/contratos.md`](../../referencias/contratos.md). Onde a coluna **Imposto por** não cita teste, lint ou CI, nada falha sozinho: confira você mesmo. Se o diff toca um contrato consumido fora dele (formato JSON, migrations, templates, macros), rode também a skill `avaliando-impacto`.

## Relato final

Termine com um bloco curto:

```
Verificação (comandos executados nesta sessão):
- fmt: ok
- clippy: ok
- test: 48 passaram, 0 falharam
- deny: ok | não instalado
Não verificado: <o que ficou de fora e por quê>
```
