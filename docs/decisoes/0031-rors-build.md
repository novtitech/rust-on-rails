# 0031. `rors build`: pipeline de release e pacote com manifest de hashes (M6.4)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/07 §7.3](../07-cli.md#73-comandos-principais-em-detalhe), [docs/11 §11.1](../11-deploy.md#111-o-artefato-um-binário-vários-papéis), [ADR 0030](0030-dockerfile-gerado.md)

## Contexto

O MVP pede deploy por "binário único, Docker, VPS via SSH" (docs/13 §13.3). O docs/11 descreve o `rors build` como o ponto de partida de todo deploy: um artefato que cada alvo só executa de um jeito diferente.

Hoje, montar uma release exige quatro comandos em ordem (`rors verify`, `npm run build`, `cargo build --release`, copiar os arquivos) e saber quais arquivos o binário lê ao lado dele (`rors.toml`, `config/*.toml`, `public/build`). Esquecer o `npm run build` ou o `config/production.toml` só aparece no boot em produção. Também não há como conferir que o que está no servidor é o que saiu do build.

As migrations e os locales já vão embutidos no binário. Os assets do frontend e a configuração, não.

## Decisão

1. **`rors build [--skip-verify] [--docker] [--json]`** roda, em ordem, e para na primeira falha:

   | Etapa | Faz |
   |-------|-----|
   | `verify` | O `rors verify` inteiro. `--skip-verify` pula, por conta de quem pede |
   | `frontend` | `npm run build` em `web/`, se existe `web/package.json`. Sem `node_modules`, falha com a instrução de rodar `npm ci` |
   | `cargo` | `cargo build --release --bin <app>`, com `--locked` quando há `Cargo.lock` |
   | `bundle` | Monta o pacote (item 2) |
   | `docker` | Com `--docker`, `docker build -t <app>:<versão> .`. Sem `Dockerfile`, falha antes de qualquer etapa e indica o `rors generate dockerfile` |

   - Cada etapa externa tem prazo de 60 minutos. A saída só aparece quando a etapa falha (as últimas 40 linhas).
   - O nome, a versão e a pasta `target` vêm do `cargo metadata`, que respeita `CARGO_TARGET_DIR`, `build.target-dir` e versões herdadas do workspace.
   - O `--json` devolve `tool`, `status`, `steps`, o relatório do `verify`, `bundle`, `manifest` e `image`.
2. **O pacote fica em `<target>/rors/<app>/`:**
   - o binário, `rors.toml`, os `config/*.toml` do primeiro nível e `public/build` inteiro;
   - fora do pacote: `config/credentials/`, os locales (já embutidos) e qualquer outro arquivo de `config/`;
   - links simbólicos não são seguidos. Um link na raiz do destino é recusado, para não apagar nada fora do `target`;
   - o pacote é montado em `.<app>.tmp` ao lado e trocado inteiro no fim. Um build que falha não deixa um pacote pela metade, e um build novo não deixa sobras do anterior.
3. **`build-manifest.json`** dentro do pacote: `app`, `version`, `rors` (a versão da CLI), `commit` (o `HEAD` do git, ou `null`), `dirty` (havia mudança não commitada), `built_at` (RFC 3339, UTC) e `files`, com o caminho, o tamanho e o SHA-256 de cada arquivo, em ordem. Assim dá para conferir o que está no servidor com `sha256sum`.
4. **Para rodar**, entre na pasta do pacote (ou defina `RORS_ROOT`) com `RORS_ENV=production`. É o que o `rors deploy` vai copiar para um VPS.
5. **Fora deste incremento:**
   - `--target`, musl e binário estático;
   - multi-arch;
   - assets e configuração embutidos no binário;
   - `rors check` e `db lint` no pipeline;
   - assinatura, SBOM e CBOM (o SBOM chegou no [ADR 0234](0234-sbom-no-rors-build.md));
   - os papéis `scheduler` e `all`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Embutir `public/build` no binário (`include_bytes!` gerado) | É o objetivo do docs/11, mas muda o servidor de assets e a ordem do build (o frontend antes do `cargo`). Fica para um incremento próprio; o pacote já funciona como unidade de deploy |
| Tarball (`.tar.gz`) em vez de pasta | Uma pasta é o que o `rsync` e o `Dockerfile` consomem. Compactar fica para o `rors build --bundle` (air-gapped), junto com a assinatura |
| Rodar `cargo build` sem o `verify` por padrão | Uma release que não passa na definição de pronto não deveria sair do comando de release. Pular exige um flag explícito |
| `cargo build --locked` sempre | Falha em projetos novos sem `Cargo.lock`. Com o lockfile, o `--locked` impede que o build mude versões em silêncio |
| Copiar `config/` inteiro | Levaria `config/credentials/*.key` e arquivos soltos para o servidor. O boot só lê `config/<arquivo>.toml` |

## Consequências

- **Positivas:**
  - um comando produz a release verificada, com o frontend construído;
  - o manifest liga o pacote ao commit e permite conferir cada arquivo;
  - a mesma pasta serve ao deploy por SSH e ao `docker build`.
- **Negativas e riscos:**
  - o `verify` roda os testes, então o `rors build` leva o tempo da suíte mais o build de release;
  - `dirty: true` aparece também quando o `Cargo.lock` foi criado pelo próprio build e ainda não está no git;
  - o `rors-cli` passou a usar o `sha2`, que já estava no workspace (sem crate nova no `Cargo.lock`).
- **Migração e compatibilidade:** comando novo; o `AGENTS.md` de projetos novos ganhou a linha "Build de release".
