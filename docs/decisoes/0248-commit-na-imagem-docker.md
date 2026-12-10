# 0248. Commit do build na imagem do `rors build --docker`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0030](0030-dockerfile-gerado.md), [ADR 0031](0031-rors-build.md), [ADR 0247](0247-commit-no-binario.md)

## Contexto

O ADR 0247 leva o commit do git ao binário do `rors build` pela variável `RORS_BUILD_COMMIT`, lida na compilação, e o `/metrics` o publica no rótulo `commit` do `rors_build_info`. O `rors build --docker`, porém, compila de novo dentro do contêiner, pelo `Dockerfile` gerado. Ali a variável não existia, e o `.dockerignore` deixa o `.git` fora do contexto. A imagem saía sem o rótulo, e a anotação "Deploys" dos dashboards não marcava um deploy por imagem que só mudasse o commit.

## Decisão

1. **O `Dockerfile` gerado declara `ARG RORS_BUILD_COMMIT` no estágio `builder`.** A declaração fica depois do `cargo chef cook` e logo antes do `cargo build --release`, que a recebe como variável de ambiente. Um commit novo, portanto, não invalida a camada das dependências. Sem o argumento, a variável não existe no `RUN`, e o binário sai sem o rótulo, como num `cargo build` direto.
2. **O `rors build --docker` passa `--build-arg RORS_BUILD_COMMIT=<sha>` ao `docker build`.** O valor é o mesmo commit do `cargo build` e do `build-manifest.json`. Fora de um repositório git, o argumento não é passado. O valor vai num argumento próprio, sem shell.
3. **Nada muda no `rors-web`:** o rótulo continua aceito só com 7 a 64 dígitos hexadecimais minúsculos (ADR 0247). Um `--build-arg` manual com outro valor não vira rótulo.
4. **Projetos existentes:** o gerador nunca sobrescreve o `Dockerfile`. Um `Dockerfile` antigo recebe o `--build-arg`, o Docker avisa que o argumento não foi usado, e a imagem sai sem o rótulo, como antes. Para ganhar o rótulo, acrescente a linha `ARG RORS_BUILD_COMMIT` ao estágio `builder`, logo antes do `RUN cargo build`, ou apague o `Dockerfile` e rode `rors g dockerfile`.
5. **Fora deste incremento:**
   - a marca de mudanças não commitadas (`dirty`) na imagem (chegou no [ADR 0308](0308-build-com-mudancas-na-imagem.md));
   - o commit como `LABEL org.opencontainers.image.revision` da imagem (chegou no ADR 0249, como `--label` do `docker build`);
   - o commit nos logs e nos traces (nos logs, no evento de início do servidor, chegou no ADR 0250).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Copiar o `.git` para o contexto e ler o commit no contêiner | Aumenta o contexto, expõe o histórico na camada de build e exige o `git` na imagem do Rust |
| `ARG` no início do `Dockerfile` | Um valor novo invalidaria o cache do `cargo chef cook`, e toda troca de commit recompilaria as dependências |
| Gravar o commit num arquivo copiado para a imagem | Precisaria de leitura em tempo de execução, e o binário fora da imagem ficaria diferente do de dentro |

## Consequências

- **Positivas:**
  - a imagem do `rors build --docker` publica o mesmo `commit` que o binário do pacote;
  - a anotação "Deploys" passa a marcar imagens novas pelo commit;
  - o cache das dependências não depende do commit.
- **Negativas:**
  - projetos com o `Dockerfile` antigo precisam acrescentar o `ARG` à mão, e o Docker os avisa a cada build;
  - um build com o mesmo código e outro commit refaz a camada do `cargo build`.

## Verificação

- O teste `the_docker_build_passes_the_commit_as_a_build_arg_only_inside_git` (`rors-cli/src/release.rs`) confere os argumentos do `docker build` com e sem commit.
- O teste `api_project_gets_a_distroless_nonroot_image_without_node` (`rors-cli/src/deploy.rs`) confere que o `ARG` fica no estágio `builder`, depois do `cargo chef cook` e antes do `cargo build`.
- Um `docker build` real e mínimo confirmou a semântica: com `--build-arg`, o `RUN` depois do `ARG` vê o SHA; sem ele, a variável não existe.
