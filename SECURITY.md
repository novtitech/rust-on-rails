# Política de segurança

Segurança é um objetivo central do Rust on Rails (veja [docs/09-seguranca.md](docs/09-seguranca.md)). Agradecemos relatos responsáveis.

## Versões com suporte

| Versão | Suporte |
|--------|---------|
| `0.1.x` (branch `main`) | ✅ correções de segurança |
| `develop` | ✅ (em desenvolvimento) |

Enquanto o projeto estiver em `0.x`, apenas a versão mais recente recebe correções.

## Como relatar uma vulnerabilidade

**Não abra issue, discussão ou pull request público.**

1. Acesse a aba **Security** do repositório e clique em **Report a vulnerability** ([link direto](https://github.com/novtitech/rust-on-rails/security/advisories/new)).
2. Descreva:
   - o componente afetado (crate, módulo, comando da CLI);
   - versão ou commit;
   - passos para reproduzir ou prova de conceito;
   - impacto estimado (o que um atacante consegue fazer).

## O que esperar

| Etapa | Prazo-alvo |
|-------|------------|
| Confirmação de recebimento | até 3 dias úteis |
| Avaliação inicial e severidade | até 10 dias úteis |
| Correção ou plano de mitigação | conforme a severidade; vulnerabilidades críticas têm prioridade máxima |

Coordenamos a divulgação com quem relatou: publicamos um *security advisory* (com CVE quando aplicável) depois que a correção estiver disponível, e damos crédito a quem relatou, se desejar.

## Escopo

Dentro do escopo: código deste repositório (crates, CLI, templates de projeto gerados) e padrões inseguros que o framework adote por omissão.

Fora do escopo: vulnerabilidades em dependências de terceiros (relate ao projeto de origem; nos avise se o RoRs as expõe de forma agravada) e aplicações de usuários que desativaram proteções padrão explicitamente.
