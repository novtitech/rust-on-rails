# 0445. Arquivos de contêiner já no `rors new`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0030](0030-dockerfile-gerado.md), [ADR 0147](0147-docker-compose-de-desenvolvimento.md), [ADR 0031](0031-rors-build.md), [ADR 0440](0440-upload-no-scaffold.md)

## Contexto

O `rors generate dockerfile` ([ADR 0030](0030-dockerfile-gerado.md)) e o `rors generate compose` ([ADR 0147](0147-docker-compose-de-desenvolvimento.md)) já existiam, mas eram passos à parte. Isso tinha três efeitos:

- quem criava um projeto só descobria o Docker lendo a documentação;
- cada projeto chegava ao contêiner num momento diferente;
- o `rors build --docker` falhava por falta de `Dockerfile` até alguém rodar o gerador.

O [docs/07](../07-cli.md) já previa o `rors new` criando os arquivos de contêiner. Além disso, o `.dockerignore` não tirava a pasta `storage/` do contexto do `docker build`. É lá que o serviço `disk` grava os arquivos enviados ([ADR 0440](0440-upload-no-scaffold.md)), e eles iriam parar na imagem.

## Decisão

1. **O `rors new` cria os arquivos de contêiner por padrão**, com os mesmos geradores e templates do `rors generate`:
   - em todo projeto, o `Dockerfile` (multi-stage, `cargo-chef`, imagem final distroless e sem root, com o estágio do `web/` só no preset `fullstack`) e o `.dockerignore`;
   - o `deploy/docker-compose.yml` quando o desenvolvimento usa um PostgreSQL local (`--db postgres`). Com SQLite ou sem banco, o projeto não precisa de serviço para rodar, e o `rors generate compose` continua disponível para quem quiser o Mailpit.
2. **`--no-docker` desliga**: o projeto é criado sem nenhum dos três arquivos.
3. **Avisos do `Dockerfile` na criação.**
   - Uma dependência com `path` fora do projeto, como o `--rors-path`, quebra o `docker build`, e o `rors new` avisa já na criação.
   - O aviso da falta do `Cargo.lock` não sai, porque o primeiro `cargo build` o cria.
4. **`storage` no `.dockerignore`**, no `rors new` e no `rors generate dockerfile`: os arquivos enviados em desenvolvimento ficam fora do contexto e da imagem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter o Docker só no `rors generate` | Deixa o contêiner como passo opcional e esquecido. O padrão forte é o projeto já nascer pronto para a imagem, e quem não quiser desliga ([docs/17](../17-configuracao-e-modularidade.md)). |
| `deploy/Dockerfile`, como no esboço do docs/07 | O `rors build --docker` e o `docker build .` esperam o `Dockerfile` na raiz, onde o gerador sempre o pôs. |
| Compose em todo projeto | Com SQLite ou sem banco, o compose só teria o Mailpit. O projeto roda sem ele, e o arquivo extra seria ruído. |
| Um compose também de produção | O compose gerado é de desenvolvimento, sem credenciais padrão ([ADR 0147](0147-docker-compose-de-desenvolvimento.md)). A produção usa a imagem com `rors deploy` ou Kubernetes. |

## Consequências

- `rors new loja` seguido de `rors build --docker` gera a imagem sem passo intermediário, desde que o `rors` venha do crates.io e não de um `path` fora do projeto.
- `rors new loja --db postgres` seguido de `docker compose -f deploy/docker-compose.yml up -d` sobe o banco de desenvolvimento.
- Projetos criados antes desta versão continuam como estão. Para eles, o `rors generate dockerfile` e o `rors generate compose` seguem valendo e nunca sobrescrevem.
- Os testes de integração do `rors-cli` rodam o binário `rors new`. Eles conferem o `Dockerfile` com e sem `web/`, o `.dockerignore` com `storage`, o compose só com PostgreSQL, os avisos e o `--no-docker`.

## Fora deste incremento

- Os atalhos `--api` e `--microservice` e o preset `microservice` (chegaram no [ADR 0446](0446-atalhos-api-e-microservice.md)).
- Imagem multi-arquitetura e assinatura da imagem no `rors new`.
- Redis e a stack de observabilidade no compose.
