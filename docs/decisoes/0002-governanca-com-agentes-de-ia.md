# 0002. Governança de qualidade com rules, agentes e skills versionados

- **Status:** Proposta
- **Data:** 2026-12-05
- **Relacionados:** [AGENTS.md](../../AGENTS.md), [CONTRIBUTING.md](../../CONTRIBUTING.md), `.claude/`, `.github/workflows/`

## Contexto

O projeto será desenvolvido por várias pessoas e, em grande parte, por agentes de IA. Sem regras explícitas e verificáveis, cada colaborador (humano ou agente) aplica critérios próprios de qualidade, design e segurança, e a revisão vira gargalo.

## Decisão

Versionamos no repositório:

1. **Rules** (`.claude/rules/`): convenções carregadas por caminho de arquivo.
2. **Agentes** (`.claude/agents/`): revisores especializados somente-leitura (Rust, segurança, arquitetura, testes, dependências, documentação) e um gerente de release.
3. **Skills** (`.claude/skills/`): fluxos repetíveis (verificar pronto, revisar PR, auditar segurança, auditar colaboração, preparar release, registrar decisão).
4. **Hooks** (`.claude/settings.json`): bloqueio de commit/push em `main`/`develop`, force push e `--no-verify`; formatação automática.
5. **CI de auditoria** (`.github/workflows/`): supply chain (`cargo-deny`), CodeQL, revisão de dependências, `zizmor`, OpenSSF Scorecard, título de PR em Conventional Commits, origem de PRs para `main` e revisão por IA opcional.

O `AGENTS.md` continua sendo a porta de entrada padrão para qualquer agente; `.claude/` é a implementação para Claude Code e pode ser espelhada para outras ferramentas.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Só documentação (CONTRIBUTING) | Não é carregada automaticamente nem verificável |
| Plugins externos sem versionar | Comportamento muda sem revisão; colaboradores ficam com setups diferentes |
| Só CI | Feedback tarde demais; não orienta o agente enquanto escreve |

## Consequências

- Positivas: critérios iguais para todos, feedback cedo, auditoria contínua e rastreável.
- Negativas e riscos: manutenção dos prompts; falsos positivos de revisores de IA (mitigados por limiar de confiança e decisão humana no merge).
- Migração e compatibilidade: mudanças em `.claude/` e `.github/` passam a exigir revisão de CODEOWNERS.
