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
- [ ] 5. Contratos (ver abaixo) conferidos para o que mudou
- [ ] 6. Mudou template da CLI? projeto gerado passa em `rors verify`
- [ ] 7. git diff revisado: nada fora do escopo, nenhum segredo, nenhum dbg!/todo!/println! esquecido
```

Falhou algum passo: corrija a causa (não silencie com `#[allow]`, `#[ignore]` ou `--no-verify`) e **reexecute do passo que falhou em diante**.

## Contratos a conferir

| Mudou… | Confira |
|--------|---------|
| Erro voltado ao usuário | Código `RORS-<ÁREA>-<NNN>` novo e único (`grep -rn "RORS-" crates`), mensagem diz como corrigir |
| Chave de configuração | Entrada em `KEY_DOCS` (`crates/rors-core/src/config.rs`) e teste de origem/validação |
| API pública (`pub` em `crates/rors*`) | Doc comment, exemplo, `docs/` atualizado; mudança incompatível marcada com `!` no commit |
| Comportamento observável | Teste em `examples/hello/tests` ou teste unitário que falharia sem a mudança |
| Formato JSON de saída (`--json`, problem+json) | Tratado como mudança incompatível |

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
