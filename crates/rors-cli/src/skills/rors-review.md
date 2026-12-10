---
name: rors-review
description: Revisa as mudanças da branch num projeto Rust on Rails antes do PR (verify, testes afetados, fronteiras entre fatias, tamanho, zonas protegidas, segurança e documentação). Use antes de abrir um pull request ou quando pedirem para revisar o diff.
---

# Revisar as mudanças no RoRs

Revise o diff da branch contra a base do PR (`git diff <base>...`). Para cada problema, aponte arquivo e linha e corrija antes do PR.

## 1. Verificação com impacto

```bash
rors verify --impact=<base> --json
```

Leia cada etapa, inclusive os avisos: `boundaries` (fronteiras entre fatias), `budgets` (arquivos e funções grandes), `protected` (zonas que exigem `Approved-By:`), `context` (`AGENTS.md` desatualizado: `rors ai sync`) e `memory`.

## 2. Testes

- `rors impact --diff <base>` lista as fatias e os testes afetados. Todo comportamento novo tem teste que falharia sem a mudança.
- Bug corrigido traz teste de regressão. Nada de `#[ignore]` nem asserção apagada.

## 3. Desenho

- Cada fatia só usa a API pública das outras (`slice.toml`), e o domínio não depende de infraestrutura.
- Entradas com `#[serde(deny_unknown_fields)]`, gravação por `#[derive(Changeset)]`, erros com `AppError` e código `RORS-*`.
- Chave de configuração nova, rota nova ou migration nova aparece na documentação do projeto.

## 4. Segurança

Siga a skill `rors-security-review` no mesmo diff.

## 5. Pronto

- `rors verify` verde.
- Resumo no PR: o que mudou, os testes que cobrem e os itens verificados.
- Commits feitos com agente levam `Co-Authored-By:`; `rors ai report --since <base>` mostra o que ainda não foi revisado.
