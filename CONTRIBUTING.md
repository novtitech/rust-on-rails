# Guia de contribuição

Obrigado por querer contribuir com o Rust on Rails! Este guia descreve como propor mudanças, o padrão de qualidade esperado e como as revisões funcionam. Ele vale para pessoas e para agentes de IA (que também devem seguir o [`AGENTS.md`](AGENTS.md)).

Ao participar, você concorda em seguir o [Código de Conduta](CODE_OF_CONDUCT.md).

## Sumário

1. [Formas de contribuir](#1-formas-de-contribuir)
2. [Modelo de branches](#2-modelo-de-branches)
3. [Fluxo de trabalho](#3-fluxo-de-trabalho)
4. [Commits](#4-commits)
5. [Pull requests](#5-pull-requests)
6. [Padrões de código](#6-padrões-de-código)
7. [Testes](#7-testes)
8. [Documentação](#8-documentação)
9. [Mudanças de arquitetura (RFC)](#9-mudanças-de-arquitetura-rfc)
10. [Releases](#10-releases)
11. [Licenciamento das contribuições](#11-licenciamento-das-contribuições)
12. [Agentes de IA e auditoria automática](#12-agentes-de-ia-e-auditoria-automática)

## 1. Formas de contribuir

- **Relatar bugs:** abra uma issue com o template *Bug*, incluindo versão, sistema operacional, passos para reproduzir e a saída de `rors doctor`.
- **Sugerir funcionalidades:** use o template *Funcionalidade*. Para algo que muda a arquitetura, comece por uma discussão (veja a [seção 9](#9-mudanças-de-arquitetura-rfc)).
- **Código:** procure issues com os rótulos `good first issue` ou `help wanted`. Comente na issue antes de começar algo grande, para evitar trabalho duplicado.
- **Documentação:** correções e exemplos em `docs/` e nos READMEs são sempre bem-vindos.
- **Vulnerabilidades:** **nunca** em issue pública; siga a [política de segurança](SECURITY.md).

## 2. Modelo de branches

| Branch | Papel | Como recebe mudanças |
|--------|-------|----------------------|
| `main` | Código estável e versões publicadas. **Protegida.** | **Somente via pull request** (releases vindas de `develop` e hotfixes), com CI verde. Push direto e force push são bloqueados, inclusive para administradores. |
| `develop` | Integração do próximo release. | Pull requests das branches de trabalho. |
| `feat/<descrição>` | Nova funcionalidade | Criada a partir de `develop` |
| `fix/<descrição>` | Correção de bug | Criada a partir de `develop` |
| `docs/<descrição>` | Apenas documentação | Criada a partir de `develop` |
| `refactor/`, `test/`, `chore/`, `ci/` | Demais mudanças | Criadas a partir de `develop` |
| `release/<versão>` | Preparação de versão (changelog, versão nos `Cargo.toml`) | De `develop`, PR para `main` |
| `hotfix/<descrição>` | Correção urgente em produção | De `main`, PR para `main` e depois para `develop` |

Use nomes curtos em kebab-case: `feat/rors-record-sqlite`, `fix/timeout-503`.

## 3. Fluxo de trabalho

```bash
# 1. Fork (colaboradores externos) ou clone (mantenedores)
git clone https://github.com/<você>/rust-on-rails.git
cd rust-on-rails
git remote add upstream https://github.com/novtitech/rust-on-rails.git

# 2. Branch a partir de develop atualizada
git fetch upstream
git switch -c feat/minha-mudanca upstream/develop

# 3. Desenvolva com testes; antes de enviar:
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 4. Envie e abra o PR para develop
git push -u origin feat/minha-mudanca
```

Mantenha a branch atualizada com `develop` por *rebase* (`git rebase upstream/develop`). Evite *merge commits* dentro da branch de trabalho.

## 4. Commits

Seguimos [Conventional Commits](https://www.conventionalcommits.org/pt-br/), com a descrição em português:

```
<tipo>(<escopo opcional>): <descrição no imperativo, minúscula, sem ponto final>

<corpo opcional: o porquê da mudança>

<rodapé opcional: BREAKING CHANGE: ..., Closes #123>
```

| Tipo | Uso |
|------|-----|
| `feat` | Nova funcionalidade |
| `fix` | Correção de bug |
| `docs` | Documentação |
| `refactor` | Mudança sem alterar comportamento |
| `perf` | Desempenho |
| `test` | Testes |
| `build` / `ci` | Build, dependências, pipelines |
| `chore` | Manutenção geral |

Escopos comuns: `core`, `web`, `macros`, `cli`, `record`, `docs`, `examples`.

Exemplos:

```
feat(cli): adiciona `rors generate migration`
fix(web): retorna 404 quando o id do path não converte para o tipo
docs(roadmap): atualiza o estado do marco 2
```

- Um commit = uma mudança lógica. Commits de "wip" devem ser reorganizados antes da revisão.
- Mudança incompatível: `feat(web)!: ...` e rodapé `BREAKING CHANGE:` explicando a migração.
- Commits com ajuda de IA são bem-vindos; registre o coautor com `Co-Authored-By:`. A pessoa que abre o PR continua responsável pelo conteúdo.

## 5. Pull requests

- **Destino:** `develop` (exceto `release/*` e `hotfix/*`, que vão para `main`).
- **Tamanho:** prefira PRs pequenos e focados (idealmente menos de 400 linhas alteradas, sem contar arquivos gerados).
- **Título:** no formato de Conventional Commits; ele vira a mensagem do *squash merge*.
- **Descrição:** preencha o template: o que muda, por quê, como foi testado e o impacto em documentação e compatibilidade.
- **CI verde** é obrigatório: formatação, clippy com `-D warnings` e testes em Linux e Windows.
- **Revisão:** ao menos uma aprovação de um mantenedor (quando houver mais de um mantenedor disponível). Todas as conversas precisam estar resolvidas antes do merge.
- **Merge:** *squash merge* em `develop`; *merge commit* de `develop` em `main` nas releases, para preservar o histórico.
- Responda aos comentários com novos commits durante a revisão (facilita a releitura); o squash limpa o histórico no final.

### Checklist do autor

- [ ] Testes novos ou atualizados cobrem a mudança
- [ ] `cargo fmt`, `cargo clippy -D warnings` e `cargo test` passam localmente
- [ ] Documentação atualizada (`docs/`, README, doc comments)
- [ ] Novos códigos de erro e chaves de configuração documentados
- [ ] Mudou um template da CLI? Gerou um projeto com `rors new` e rodou `rors verify` nele

## 6. Padrões de código

1. **Sem `unsafe`.** O lint do workspace proíbe (`unsafe_code = "forbid"`). Exceções exigem RFC.
2. **Clippy limpo** com `-D warnings`. Use `#[allow(...)]` só com comentário justificando.
3. **Formatação** pelo `rustfmt.toml` do repositório (`max_width = 120`).
4. **Erros voltados ao usuário** têm código estável `RORS-<ÁREA>-<NNN>` e mensagem que diz *o que* aconteceu e *como corrigir*. Códigos nunca são reutilizados nem renumerados.
5. **Configuração:** toda chave nova entra em `KEY_DOCS` (`crates/rors-core/src/config.rs`) com descrição, tipo, padrão, se é recarregável e a versão em que surgiu. Toda funcionalidade tem padrão seguro e pode ser configurada ou desligada ([docs/17](docs/17-configuracao-e-modularidade.md)).
6. **API pública:** itens públicos têm doc comment. Detalhes usados só pelas macros ficam em `rors::__private`.
7. **Dependências:** novas dependências precisam de justificativa no PR (manutenção, licença compatível com MIT/Apache-2.0, tamanho). Prefira as do `[workspace.dependencies]`.
8. **Idioma:** mensagens, documentação e comentários em português (pt-BR); identificadores de código em inglês.
9. **Sem segredos** em código, testes ou exemplos. Use variáveis de ambiente (`RORS__SECAO__CHAVE`).

## 7. Testes

- **Unitários** junto do código (`#[cfg(test)] mod tests`).
- **Integração** com `rors::testing::TestApp`, sem abrir portas. O app [`examples/hello`](examples/hello) é o contrato de comportamento do framework: mudou um comportamento observável, atualize ou acrescente testes ali.
- **Bugs** chegam com um teste que falha antes da correção.
- Testes devem ser determinísticos, independentes da ordem e rodar em Linux e Windows.
- **Serviços externos opcionais:** sem as variáveis, os testes que dependem deles passam sem rodar; com a `RORS_TEST_REQUIRE_*` correspondente, a falta delas é uma falha.
  - PostgreSQL: `RORS_TEST_POSTGRES_URL` (cada teste usa um schema descartável) e `RORS_TEST_REQUIRE_POSTGRES=1`.
  - Bucket compatível com S3 ([ADR 0465](docs/decisoes/0465-teste-do-s3-num-bucket-real.md)): `RORS_TEST_S3_ENDPOINT`, `RORS_TEST_S3_BUCKET`, `RORS_TEST_S3_ACCESS_KEY_ID` e `RORS_TEST_S3_SECRET_ACCESS_KEY` (opcionais: `RORS_TEST_S3_REGION`, padrão `us-east-1`, e `RORS_TEST_S3_PATH_STYLE`, padrão `true`), e `RORS_TEST_REQUIRE_S3=1`. Rode com `cargo test -p rors-storage real_bucket`. O teste grava sob `rors-teste/<processo>-<instante>/` e apaga tudo no fim. Guarde as chaves fora do repositório e carregue-as no ambiente; nunca as ponha em arquivo versionado.

## 8. Documentação

- `docs/` é a fonte da verdade do design. Mudou o comportamento ou uma decisão? Atualize o documento correspondente no mesmo PR.
- O estado de implementação fica em [docs/13-roadmap.md](docs/13-roadmap.md#estado-da-implementação).
- Exemplos em README e docs precisam refletir a API real (copie de código que compila).

## 9. Mudanças de arquitetura (RFC)

Mudanças que afetam a API pública, as convenções de projeto, o formato de configuração ou a filosofia (docs 01, 02 e 17) começam como uma **discussão no GitHub** com:

1. problema e motivação;
2. proposta, com exemplos de uso;
3. alternativas consideradas;
4. impacto em compatibilidade e migração;
5. impacto para agentes de IA (geradores, `AGENTS.md`, códigos de erro).

Depois do consenso, a proposta vira PR com a atualização em `docs/`, e só então a implementação.

## 10. Releases

O projeto segue [SemVer](https://semver.org/lang/pt-BR/). Enquanto estiver em `0.x`, versões *minor* podem conter mudanças incompatíveis, sempre documentadas.

1. Branch `release/x.y.z` a partir de `develop`: atualiza a versão nos `Cargo.toml` e o changelog.
2. PR de `release/x.y.z` para `main`, com CI verde e aprovação.
3. Tag `vx.y.z` em `main` e release no GitHub.
4. `main` é mesclada de volta em `develop`.

## 11. Licenciamento das contribuições

O projeto é licenciado sob **MIT OR Apache-2.0**. Salvo declaração explícita em contrário, qualquer contribuição submetida intencionalmente para inclusão neste projeto, conforme definido na licença Apache-2.0, será licenciada duplamente como acima, sem termos ou condições adicionais. Ao abrir um PR, você declara ter o direito de submeter o código sob essas licenças.

## 12. Agentes de IA e auditoria automática

O repositório versiona regras, agentes revisores, skills e hooks em [`.claude/`](.claude/README.md) (decisão na [ADR 0002](docs/decisoes/0002-governanca-com-agentes-de-ia.md)). Eles valem para quem usa Claude Code e servem de referência para qualquer outra ferramenta, a partir do [`AGENTS.md`](AGENTS.md).

- **Antes de abrir o PR**, rode a skill `/verificando-pronto` e, se quiser uma revisão prévia, `/revisando-pr` na sua branch.
- **Hooks** bloqueiam commit/push em `main` e `develop`, force push e `--no-verify`, e formatam arquivos Rust editados. Precisam de `bash` (no Windows, o Git Bash).
- **Lints estritos** no workspace: `unwrap`, `expect`, `panic!`, indexação, `todo!` e `dbg!` são proibidos fora de testes; exceções usam `#[expect(lint, reason = "...")]`.
- **CI de auditoria:** além de `CI`, rodam `Segurança` (cargo-deny, CodeQL, revisão de dependências, zizmor), `Regras de PR` (título e origem da branch) e o OpenSSF Scorecard semanal.
- **Revisão por IA** (`claude.yml`): comenta automaticamente em PRs de branches deste repositório e responde a `@claude` de colaboradores, quando o secret `ANTHROPIC_API_KEY` está configurado. Ela não aprova nem faz merge: a decisão continua humana.
- Mudanças em `.claude/`, `.github/`, `deny.toml`, `clippy.toml` e `AGENTS.md` exigem revisão de CODEOWNERS.
