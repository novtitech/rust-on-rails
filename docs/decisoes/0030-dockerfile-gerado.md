# 0030. `rors generate dockerfile`: imagem distroless multi-stage (M6.3)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0029](0029-readiness.md)

## Contexto

O MVP pede deploy por "binário único, Docker, VPS via SSH" (docs/13 §13.3). O binário da aplicação já tem os papéis `serve`, `worker` e `db migrate`, e o `/ready` já existe. Falta empacotar.

Hoje cada projeto escreve o próprio `Dockerfile`, e um `Dockerfile` ingênuo traz três problemas:
- recompila todas as dependências a cada mudança no código;
- roda como root numa imagem com shell e gerenciador de pacotes;
- manda `.env`, chaves e bancos locais para o contexto do build.

O docs/11 descreve `rors build --docker` e `rors g dockerfile`. O `rors build` (pipeline com `check`, lint e contratos) depende de comandos que ainda não existem.

## Decisão

1. **`rors generate dockerfile [--dry-run] [--json]`** cria `Dockerfile` e `.dockerignore` na raiz do projeto.
   - Como os outros geradores, nunca sobrescreve: se um dos dois existe, nada é gravado.
   - Os arquivos passam a ser do projeto: o gerador não tenta mantê-los atualizados depois.
   - A saída `--json` é a mesma dos geradores de dados (`tool`, `status`, `dry_run`, `changes`, `warnings`).
2. **Estágios do `Dockerfile`:**

   | Estágio | Imagem | Faz |
   |---------|--------|-----|
   | `web` (só com `web/package.json`) | `node:22-bookworm-slim` | `npm ci` (ou `npm install` sem lockfile) e `npm run build` para `public/build` |
   | `chef`, `planner`, `builder` | `rust:1.94-slim-bookworm` (`ARG RUST_VERSION`, o MSRV) | `cargo-chef` 0.1.78 fixado: as dependências ficam numa camada própria e só recompilam quando o `Cargo.lock` muda |
   | final | `gcr.io/distroless/cc-debian12:nonroot` | o binário, `rors.toml`, `config/` e, no fullstack, `public/build` |

   Na imagem final:
   - não há shell nem gerenciador de pacotes, e o processo roda como o usuário `65532`;
   - `RORS_ENV=production` e `RORS_ROOT=/app`;
   - o `ENTRYPOINT` é o binário e o `CMD` é `serve`, então `docker run imagem db migrate` e `docker run imagem worker` usam a mesma imagem;
   - `/data` pertence ao `65532`, para um volume com o SQLite. A imagem funciona com `--read-only`;
   - a porta do `EXPOSE` vem de `server.port` em `config/production.toml`, senão do `rors.toml`, senão é 3000.
3. **Sem `HEALTHCHECK`.** A imagem distroless não tem `curl`, e um comando de saúde no binário seria mais uma superfície. A sonda do orquestrador aponta para `GET /ready`.
4. **`.dockerignore` fecha o contexto:** `.git`, `target`, `.env*`, `**/*.key`, `**/*.pem`, `config/credentials/*.key`, os bancos SQLite de `db/`, `web/node_modules`, `public/build`, `.rors` e `.claude`.
5. **Avisos, não erros:**
   - uma dependência com `path` absoluto ou com `..` fica fora do contexto e quebra o build;
   - sem `Cargo.lock`, as versões são resolvidas na hora do build.
6. **O nome do pacote vai para o `Dockerfile` sem escape**, então só são aceitos letras, dígitos, `-` e `_`.
7. **Fora deste incremento:**
   - `rors build` e `rors build --docker`;
   - musl e `scratch`;
   - multi-arch, SBOM, proveniência e assinatura;
   - `deploy/docker-compose.yml`;
   - `rors deploy` (VPS via SSH, systemd);
   - a ferramenta MCP `generate` com `kind: "dockerfile"`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `rors build --docker` primeiro | Depende do `rors check` e do `db lint`, que ainda não existem. O `Dockerfile` gerado é o mesmo que o `build --docker` vai usar |
| Imagem `scratch` com musl | Exige o alvo musl e um alocador melhor que o do musl para não perder desempenho. Fica para o `rors build --target …-musl` |
| `debian:bookworm-slim` na imagem final | Traz shell e `apt`, o que aumenta a superfície de ataque, e mais de 70 MB |
| `HEALTHCHECK` com um subcomando `health` no binário | Mais código e mais uma forma de chamar a aplicação. Kubernetes, ECS e Fly usam as próprias sondas HTTP |
| `Dockerfile` regenerado a cada versão do RoRs | O arquivo é editado por quem faz o deploy. Regenerar apagaria essas edições |

## Consequências

- **Positivas:**
  - imagem pequena, sem root, sem shell e sem segredos no contexto, com um comando;
  - a mesma imagem serve aos papéis `serve`, `worker` e `db migrate`;
  - builds incrementais recompilam só o código do projeto.
- **Negativas e riscos:**
  - as imagens base são fixadas pela tag, não pelo digest. O comentário no topo do arquivo recomenda o digest para builds reproduzíveis;
  - o primeiro build compila o `cargo-chef` e todas as dependências, o que leva alguns minutos.
- **Migração e compatibilidade:**
  - comando novo, sem mudança para quem já tem um `Dockerfile`, que nunca é tocado;
  - o `AGENTS.md` de projetos novos ganhou a linha "Imagem Docker".
