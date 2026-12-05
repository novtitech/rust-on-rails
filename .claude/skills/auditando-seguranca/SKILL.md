---
name: auditando-seguranca
description: Faz uma auditoria de segurança completa do Rust on Rails ou de um crate/área (modelo de ameaças, OWASP ASVS 5.0 e Top 10:2025, padrões inseguros, supply chain, CI) e entrega relatório com severidade, evidência e plano de correção. Use antes de releases, ao introduzir recursos sensíveis (auth, criptografia, upload, sessões) ou quando pedirem auditoria de segurança.
argument-hint: "[área ou crate, padrão: repositório inteiro]"
disable-model-invocation: true
---

# Auditando segurança

Escopo: `$ARGUMENTS` (padrão: repositório inteiro). Somente análise: não corrija nada durante a auditoria.

## Checklist

```
- [ ] 1. Inventário: superfícies de entrada, dados sensíveis, fronteiras de confiança
- [ ] 2. Modelo de ameaças (STRIDE) por superfície
- [ ] 3. Revisão de código pelo agente auditor-seguranca, uma superfície por vez (em paralelo)
- [ ] 4. Supply chain: agente auditor-dependencias + cargo deny check
- [ ] 5. CI e repositório: workflows (zizmor), proteção de branches, secret scanning, CODEOWNERS
- [ ] 6. Validação dos achados (agente validador-achados)
- [ ] 7. Relatório e plano de correção
```

## 1. Inventário

Liste em tabela: superfície (HTTP, config/env, CLI, templates gerados, macros, CI), quem controla a entrada, o que ela alcança, dados sensíveis envolvidos. Hoje as principais são: extratores e rotas (`crates/rors-web`), carregamento de configuração e env (`crates/rors-core`), geradores e templates (`crates/rors-cli`), macro `#[action]`, workflows em `.github/`.

## 2. STRIDE

Para cada superfície, uma linha por categoria aplicável: **S**poofing, **T**ampering, **R**epudiation, **I**nformation disclosure, **D**enial of service, **E**levation of privilege, com a mitigação existente (ou a ausência dela).

## 3–6. Revisão, supply chain, CI e validação

Delegue ao `auditor-seguranca` e ao `auditor-dependencias`; valide com `validador-achados`. Para o repositório, confira com `gh api` (somente leitura) proteção de `main`/`develop`, secret scanning, Dependabot e code scanning.

## 7. Relatório

Mapeie cada achado para OWASP Top 10:2025 (A01–A10) e capítulo do ASVS 5.0 (V1–V17).

```markdown
# Auditoria de segurança: <escopo>, <data>

**Postura geral:** <1 parágrafo>

| # | Severidade | OWASP / ASVS | Local | Achado | Vetor e impacto | Correção |
|---|------------|--------------|-------|--------|-----------------|----------|

## Plano de correção
- Imediato (Crítica/Alta):
- Curto prazo:
- Longo prazo (endurecimento, testes de propriedade, fuzzing):

## Não verificado
```

Vulnerabilidade em código já publicado: o relatório é **privado**. Não abra issue pública; oriente o uso do SECURITY.md.
