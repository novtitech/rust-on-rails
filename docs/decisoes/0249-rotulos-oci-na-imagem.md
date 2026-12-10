# 0249. Rótulos OCI na imagem do `rors build --docker`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0247](0247-commit-no-binario.md), [ADR 0248](0248-commit-na-imagem-docker.md)

## Contexto

O ADR 0248 levou o commit ao binário da imagem do `rors build --docker`, e o `/metrics` o publica. A imagem em si, porém, não dizia de que versão e de que commit vinha. Um registro, um scanner de vulnerabilidades ou um `docker inspect` só viam a tag, que é mutável. A especificação de imagens da OCI define anotações para isso: `org.opencontainers.image.title`, `org.opencontainers.image.version` e `org.opencontainers.image.revision`.

## Decisão

1. **O `rors build --docker` passa os rótulos ao `docker build` com `--label`:**
   - `org.opencontainers.image.title`: o nome do pacote;
   - `org.opencontainers.image.version`: a versão do `Cargo.toml`, a mesma da tag `<app>:<versão>`;
   - `org.opencontainers.image.revision`: o commit do git, só num repositório git.
2. **Os rótulos vêm da linha de comando, não do `Dockerfile`.** Valem também para um `Dockerfile` antigo ou editado, sem mudar o template, e não invalidam nenhuma camada do cache.
3. **Os valores são os do `build-manifest.json`:** o mesmo app, a mesma versão e o mesmo commit do pacote. Cada um vai num argumento próprio, sem shell.
4. **Fora deste incremento:**
   - `org.opencontainers.image.created`, que mudaria a cada build e atrapalha builds reproduzíveis;
   - `org.opencontainers.image.source`, que exigiria ler o `remote` do git e poderia expor uma URL com credenciais;
   - as attestations de SBOM e proveniência do BuildKit e a assinatura da imagem, que continuam planejadas (docs/11).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `LABEL` no `Dockerfile` gerado, com `ARG` | Não chega aos `Dockerfile`s existentes, que o gerador não sobrescreve, e um valor vazio fora do git viraria um rótulo vazio |
| Só a tag com o commit (`<app>:<sha>`) | A tag é mutável e não diz a versão; os rótulos ficam na configuração da imagem |

## Consequências

- **Positivas:**
  - `docker inspect`, registros e scanners mostram a versão e o commit da imagem;
  - a imagem e o `/metrics` dela trazem o mesmo commit.
- **Negativas:**
  - um `docker build` feito à mão, sem o `rors build`, sai sem os rótulos.

## Verificação

- O teste `the_docker_build_passes_the_commit_as_a_build_arg_only_inside_git` (`rors-cli/src/release.rs`) confere os argumentos do `docker build`, com e sem commit.
- Um `docker build` real com esses argumentos e um `docker inspect` mostraram os três rótulos:
  ```text
  {"org.opencontainers.image.revision":"81bcb940f4ea48881bffc1d63822656d68a710db","org.opencontainers.image.title":"loja","org.opencontainers.image.version":"0.1.0"}
  ```
