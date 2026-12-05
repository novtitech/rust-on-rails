---
name: preparando-release
description: Prepara uma release do Rust on Rails seguindo SemVer, com branch release/x.y.z, versão nos Cargo.toml, changelog a partir dos Conventional Commits, verificação de compatibilidade e auditoria de supply chain. Use quando o usuário pedir para preparar, planejar ou revisar uma release ou versão.
argument-hint: "<versão, por exemplo 0.2.0>"
disable-model-invocation: true
---

# Preparando release

Esta skill prepara a release; **publicar** (tag, GitHub Release, `cargo publish`) é decisão humana e fica fora dela.

## Passos

```
- [ ] 1. develop atualizada e CI verde em develop
- [ ] 2. Versão definida por SemVer (ver tabela)
- [ ] 3. Branch release/<versão> criada a partir de develop
- [ ] 4. Versão atualizada em [workspace.package] e nas dependências internas do Cargo.toml raiz
- [ ] 5. CHANGELOG.md atualizado
- [ ] 6. cargo semver-checks (se instalado) e skill verificando-pronto verdes
- [ ] 7. Agente auditor-dependencias sem achados críticos
- [ ] 8. docs/13-roadmap.md reflete o que entra na versão
- [ ] 9. PR release/<versão> → main aberto com o changelog no corpo
```

## Escolha da versão

Liste os commits desde a última tag: `git log $(git describe --tags --abbrev=0 2>/dev/null || git rev-list --max-parents=0 HEAD)..develop --format='%s'`.

| Commits contêm | Em 0.x | A partir de 1.0 |
|----------------|--------|-----------------|
| `!` ou `BREAKING CHANGE` | minor (0.y+1.0) | major |
| `feat` | minor | minor |
| só `fix`/`perf`/`docs`… | patch | patch |

## Changelog

Formato [Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/), em pt-BR, agrupando por: **Incompatível**, **Adicionado**, **Corrigido**, **Segurança**, **Desempenho**, **Documentação**. Cada item cita o PR (`#123`). Itens de segurança vêm primeiro quando existirem.

Após o merge na `main`, lembre os mantenedores de: criar a tag `v<versão>`, publicar a release e mesclar `main` de volta em `develop`.
