# 0308. Build com mudanças na imagem do `rors build --docker`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0248](0248-commit-na-imagem-docker.md), [ADR 0299](0299-build-com-mudancas-nas-metricas.md), [ADR 0303](0303-build-com-mudancas-nos-logs.md), [docs/07](../07-cli.md)

## Contexto

O `rors build` marca o binário compilado de uma árvore com mudanças não commitadas (`RORS_BUILD_DIRTY=1`). O `/metrics` publica a marca como `dirty="true"` (ADR 0299), e os logs `json` como `"dirty": true` (ADR 0303). O `rors build --docker` compila de novo dentro do contêiner e só passava o commit (ADR 0248). O contexto do `docker build` é a árvore como está, com as mudanças, e mesmo assim a imagem saía com o commit e sem a marca: dizia ter vindo de um código que não era exatamente o dela. Os ADRs 0248 e 0299 deixaram a marca na imagem de fora.

## Decisão

1. **O `Dockerfile` gerado declara `ARG RORS_BUILD_DIRTY`,** junto do `ARG RORS_BUILD_COMMIT`: no estágio `builder`, depois do `cargo chef cook` e antes do `cargo build --release`. Mudar a marca não invalida a camada das dependências.
2. **O `rors build --docker` passa `--build-arg RORS_BUILD_DIRTY=1`** quando há commit e mudanças não commitadas, a mesma conta do `cargo build` do pacote e do `build-manifest.json`. Sem commit, a marca não é passada, como no binário (ADR 0299).
3. **O `rors-web` não muda:** a marca só vira rótulo e campo de log com um commit válido e o valor `1`.
4. **Projetos existentes:** o gerador nunca sobrescreve o `Dockerfile`. Num `Dockerfile` antigo, o Docker avisa que o argumento não foi usado, e a imagem sai sem a marca, como antes. Para ganhá-la, acrescente a linha `ARG RORS_BUILD_DIRTY` ao estágio `builder`, junto do `ARG RORS_BUILD_COMMIT`.
5. **Fora deste incremento:**
   - um rótulo da imagem com a marca (a OCI não tem anotação padrão para isso);
   - recusar o deploy de uma imagem marcada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Passar `RORS_BUILD_DIRTY=0` no build limpo | Uma variável a mais sem efeito; a ausência já é o caso limpo |
| Recusar o `--docker` com mudanças não commitadas | Bloquearia o build local de teste; a marca avisa sem impedir |
| Tirar o commit da imagem com mudanças | Perderia a referência mais próxima do código; a marca diz o que falta |

## Consequências

- **Positivas:**
  - a imagem de uma árvore com mudanças se denuncia no `/metrics` e nos logs, como o binário do `rors build`.
- **Negativas:**
  - um `Dockerfile` antigo recebe um `--build-arg` a mais, e o Docker avisa que ele não foi usado.

## Verificação

- **Testes:**
  - `the_docker_build_passes_the_commit_as_a_build_arg_only_inside_git` (`rors-cli/src/release.rs`) confere a marca junto do commit e a ausência dela sem commit;
  - `api_project_gets_a_distroless_nonroot_image_without_node` (`rors-cli/src/deploy.rs`) confere o `ARG RORS_BUILD_DIRTY` no estágio `builder`, entre o `cargo chef cook` e o `cargo build`.
- **Num projeto gerado** (`rors new --preset api` e `rors g dockerfile`), o `Dockerfile` trouxe as duas linhas `ARG`, e o `rors verify` passou. O `docker build` não foi executado nesta verificação.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem a marca no `docker build`;
  - a marca sem commit;
  - o `Dockerfile` sem o `ARG`.
