# Governança para agentes de IA

Esta pasta contém as regras, os agentes, as skills e os hooks que garantem qualidade, boas práticas, design e segurança no Rust on Rails, para qualquer pessoa ou agente que colabore com o repositório. A decisão está registrada na [ADR 0002](../docs/decisoes/0002-governanca-com-agentes-de-ia.md).

Tudo aqui é carregado automaticamente pelo Claude Code ao abrir o repositório. Outras ferramentas de IA começam pelo [`AGENTS.md`](../AGENTS.md), que aponta para estes arquivos.

## Camadas

| Camada | Onde | Quando age | Para quê |
|--------|------|------------|----------|
| **Rules** | [`rules/`](rules) | Ao abrir a sessão (gerais) ou ao ler/editar arquivos do caminho (`paths:`) | Convenções que o agente segue enquanto escreve |
| **Hooks** | [`settings.json`](settings.json), [`hooks/`](hooks) | Antes/depois de cada ferramenta | Bloqueios que não dependem de o agente lembrar |
| **Agentes** | [`agents/`](agents) | Quando delegados (automática ou explicitamente) | Revisões especializadas e independentes |
| **Skills** | [`skills/`](skills) | Por pedido (`/nome`) ou quando a tarefa combina com a descrição | Fluxos de trabalho repetíveis de ponta a ponta |
| **CI** | [`../.github/workflows/`](../.github/workflows) | Em cada push, PR e semanalmente | Auditoria que ninguém consegue pular |

## Rules

| Arquivo | Escopo | Resumo |
|---------|--------|--------|
| [colaboracao-git.md](rules/colaboracao-git.md) | sempre | Branches, commits, PRs, o que é decisão humana |
| [seguranca.md](rules/seguranca.md) | sempre | Segredos, entradas, padrões inseguros, criptografia (OWASP ASVS 5.0 / Top 10:2025) |
| [rust-codigo.md](rules/rust-codigo.md) | `crates/**/*.rs`, `examples/**/*.rs` | Robustez, async, erros, estilo (Rust API Guidelines, Microsoft, ANSSI) |
| [api-publica.md](rules/api-publica.md) | crates do framework | Contrato público, ergonomia, padrões seguros, documentação |
| [testes.md](rules/testes.md) | código e testes Rust | Teste que falharia sem a mudança, determinismo, `TestApp` |
| [dependencias.md](rules/dependencias.md) | `Cargo.toml`, `Cargo.lock`, `deny.toml` | Supply chain, licenças, features |
| [cli-e-templates.md](rules/cli-e-templates.md) | `crates/rors-cli/**` | Templates de projeto e saídas `--json` |
| [documentacao.md](rules/documentacao.md) | `*.md`, `docs/**` | pt-BR, docs em sincronia com o código, ADRs |
| [ci-github.md](rules/ci-github.md) | `.github/**` | Permissões mínimas, actions fixadas, injeção em workflows |

### Regras e o que as impõe

Regra que só existe em texto depende de alguém lembrar dela. Esta tabela mostra o que falha sozinho quando cada regra é quebrada; as linhas "só revisão" são as candidatas à skill [`corrigindo-recorrencia`](skills/corrigindo-recorrencia/SKILL.md) quando o erro se repetir. Os contratos públicos (códigos de erro, configuração, API, formatos) têm tabela própria em [`referencias/contratos.md`](referencias/contratos.md).

| Regra | Escrita em | Imposta por |
|-------|------------|-------------|
| fmt, clippy com `-D warnings` e testes verdes | `AGENTS.md` (1) | `ci.yml` (fmt, clippy, testes em Linux e Windows, PostgreSQL); hook `formatar-rust.sh` |
| Sem `unsafe` | `AGENTS.md` (2), `rust-codigo.md` | Lint `unsafe_code = "forbid"` |
| Sem `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `dbg!` e indexação em código de biblioteca | `rust-codigo.md` | Lints do workspace no [`Cargo.toml`](../Cargo.toml), liberados em testes pelo [`clippy.toml`](../clippy.toml), barrados pelo `-D warnings` do CI |
| Silenciar lint só com motivo | `rust-codigo.md` | Lint `allow_attributes_without_reason` |
| Código de erro `RORS-` estável | `AGENTS.md` (3) | Só revisão |
| Chave de configuração documentada em `KEY_DOCS` | `AGENTS.md` (4) | Teste `every_framework_key_is_documented` (`rors-core`) |
| Padrão seguro e desligável | `AGENTS.md` (5), `seguranca.md` | Só revisão |
| Template alterado passa em `rors verify` | `AGENTS.md` (6) | Só manual |
| Sem commit ou push em `main`/`develop`, sem force push nem `--no-verify` | `AGENTS.md` (7), `colaboracao-git.md` | Hook `proteger-git.sh`; `deny` do `settings.json` |
| Título em Conventional Commits; `main` só recebe `release/*` e `hotfix/*` | `colaboracao-git.md` | `pr-regras.yml` |
| Governança revisada por mantenedor | `colaboracao-git.md` | `CODEOWNERS` |
| Licenças, fontes e crates banidas | `dependencias.md` | `cargo-deny` (`seguranca.yml`), trava o PR; versões duplicadas só avisam |
| Advisories de segurança (RustSec) | `dependencias.md` | `cargo-deny` (`seguranca.yml`): avisa no PR, falha no agendamento semanal; revisão de dependências em PRs |
| Actions fixadas por SHA, sem injeção em workflows | `ci-github.md` | `zizmor` (`seguranca.yml`) |
| Não ler `.env`, credenciais e chaves | `seguranca.md` | `deny` de leitura no `settings.json` |
| Sem `println!` em biblioteca | `rust-codigo.md` | Só revisão (candidato: `clippy::print_stdout`, `print_stderr`) |
| Sem `as` que trunca dado externo | `rust-codigo.md` | Só revisão (candidato: `clippy::cast_possible_truncation`) |
| Não ignorar `Result` sem motivo | `rust-codigo.md` | Só revisão (candidato: `clippy::let_underscore_must_use`) |
| Teste que falharia sem a mudança | `testes.md` | Só revisão (`engenheiro-testes`) |
| Documentação em pt-BR e em sincronia com o código | `documentacao.md` | Só revisão (`revisor-documentacao`) |

## Agentes

Todos os revisores são **somente leitura** e seguem o [formato comum de achados](referencias/formato-de-achados.md): severidade, confiança e nível de evidência, com o nível exigido para cada severidade e o destino de cada achado definidos ali. O `validador-achados` é o único que executa reproduções, numa worktree temporária, sem tocar a árvore do autor.

| Agente | Modelo | Foco |
|--------|--------|------|
| [revisor-rust](agents/revisor-rust.md) | sonnet | Corretude, pânicos, async, erros, idiomas |
| [auditor-seguranca](agents/auditor-seguranca.md) | opus | OWASP, DoS, vazamentos, injeção, padrões inseguros, sharp edges |
| [guardiao-arquitetura](agents/guardiao-arquitetura.md) | opus | Encaixe na arquitetura, API pública, ergonomia, ADRs |
| [engenheiro-testes](agents/engenheiro-testes.md) | sonnet | Lacunas de cobertura; escreve testes quando pedido |
| [auditor-dependencias](agents/auditor-dependencias.md) | sonnet | Crates novas, licenças, RustSec, actions |
| [revisor-documentacao](agents/revisor-documentacao.md) | sonnet | Docs verdadeiras, exemplos reais, links, pt-BR |
| [validador-achados](agents/validador-achados.md) | sonnet | Tenta refutar achados e elimina falsos positivos |

## Skills

| Skill | Uso típico |
|-------|------------|
| [verificando-pronto](skills/verificando-pronto/SKILL.md) | Antes de dizer "pronto", commitar ou abrir PR: só com evidência |
| [implementando-funcionalidade](skills/implementando-funcionalidade/SKILL.md) | Da issue ao PR: entender, planejar, teste primeiro, revisar, documentar |
| [revisando-pr](skills/revisando-pr/SKILL.md) | Revisores em paralelo, validação de achados, relatório com veredito |
| [auditando-seguranca](skills/auditando-seguranca/SKILL.md) | Auditoria completa com STRIDE e mapeamento OWASP (só por pedido) |
| [auditando-colaboracao](skills/auditando-colaboracao/SKILL.md) | Proteção de branches, commits sem PR, PRs sem aprovação, alertas |
| [preparando-release](skills/preparando-release/SKILL.md) | SemVer, changelog, branch `release/*` (só por pedido) |
| [registrando-decisao](skills/registrando-decisao/SKILL.md) | ADR em `docs/decisoes/` |
| [avaliando-impacto](skills/avaliando-impacto/SKILL.md) | O que a mudança quebra fora do diff, com o fato de segurança provado por execução |
| [corrigindo-recorrencia](skills/corrigindo-recorrencia/SKILL.md) | Erro repetido vira arquitetura, tipo, lint ou teste, e o texto redundante sai |
| [triando-issue](skills/triando-issue/SKILL.md) | Classificar e reproduzir issues sem alterá-las |

## Hooks e permissões

- [`proteger-git.sh`](hooks/proteger-git.sh) (antes de comandos de shell): bloqueia commit ou push em `main`/`develop`, push com `--force`/`-f`/`+refspec` e `--no-verify`/`-n`. Lê o comando inteiro (com aspas escapadas) e confere cada comando simples separado, então o `-f` de um `rm` ao lado não bloqueia o push. O corpo de um heredoc também é lido como comando: mensagem de commit que cite um force push vai por `git commit -F arquivo`. Casos em [`proteger-git.test.sh`](hooks/proteger-git.test.sh): `bash .claude/hooks/proteger-git.test.sh`.
- [`formatar-rust.sh`](hooks/formatar-rust.sh) (depois de editar `.rs`): aplica `rustfmt` com a configuração do projeto.
- Permissões: leitura de `.env`, credenciais e chaves é negada; `cargo publish`, `gh pr merge` e exclusões pela API são negados; `git push` e criação de PR pedem confirmação.

Os hooks usam `bash` (no Windows, o Git Bash que acompanha o Git).

## Auditoria contínua (GitHub)

| Workflow | Verifica |
|----------|----------|
| `ci.yml` | Formatação, clippy estrito, testes em Linux e Windows |
| `seguranca.yml` | `cargo-deny` (advisories, licenças, bans, fontes), CodeQL (Rust e Actions), revisão de dependências em PRs, `zizmor` nos workflows; semanal |
| `scorecard.yml` | OpenSSF Scorecard (práticas de segurança do repositório) |
| `pr-regras.yml` | Título em Conventional Commits; `main` só recebe `release/*` e `hotfix/*` |
| `claude.yml` | Revisão por IA com a skill `revisando-pr` e assistente `@claude` (opcional: requer o secret `ANTHROPIC_API_KEY`) |

## Como evoluir

- Mudanças nesta pasta passam por PR com revisão de CODEOWNERS.
- Uma regra nova deve ser **verificável** (comando, lint, teste ou checklist objetivo) e citar a fonte.
- Prefira transformar uma regra recorrente em lint, hook ou job de CI a repeti-la em prosa.
- Ao criar skills, siga o padrão aberto [Agent Skills](https://agentskills.io/specification): `name` em minúsculas com hífens igual ao nome da pasta, `description` em terceira pessoa dizendo o que faz e quando usar, corpo com menos de 500 linhas.

## Fontes

- Claude Code: [subagentes](https://code.claude.com/docs/en/sub-agents), [skills](https://code.claude.com/docs/en/skills), [memória e rules](https://code.claude.com/docs/en/memory), [hooks](https://code.claude.com/docs/en/hooks), [GitHub Actions](https://code.claude.com/docs/en/github-actions); [boas práticas de skills](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/best-practices).
- Plugins oficiais `code-review`, `pr-review-toolkit` e `security-guidance` ([anthropics/claude-plugins-official](https://github.com/anthropics/claude-plugins-official)); [anthropics/skills](https://github.com/anthropics/skills).
- Comunidade: [trailofbits/skills](https://github.com/trailofbits/skills) (`rust-review`, `differential-review`, `sharp-edges`, `insecure-defaults`), [obra/superpowers](https://github.com/obra/superpowers) (verificação antes de concluir, TDD, depuração sistemática), [wshobson/agents](https://github.com/wshobson/agents), [VoltAgent/awesome-claude-code-subagents](https://github.com/VoltAgent/awesome-claude-code-subagents).
- Rust: [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/checklist.html), [Microsoft Pragmatic Rust Guidelines](https://microsoft.github.io/rust-guidelines/), [ANSSI Secure Rust Guide](https://anssi-fr.github.io/rust-guide/), [cargo-deny](https://embarkstudios.github.io/cargo-deny/), [RustSec](https://rustsec.org).
- Segurança: [OWASP ASVS 5.0](https://github.com/OWASP/ASVS/tree/master/5.0/en), [OWASP Top 10:2025](https://top10.owasp.org/2025), [OpenSSF Scorecard](https://github.com/ossf/scorecard), [zizmor](https://docs.zizmor.sh).
