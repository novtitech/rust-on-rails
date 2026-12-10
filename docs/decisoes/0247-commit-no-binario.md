# 0247. Commit do build no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0246](0246-versao-do-app-nas-metricas.md), [docs/10 §10.3](../10-observabilidade.md#103-métricas)

## Contexto

A anotação "Deploys" dos dashboards (ADR 0246) depende da versão do app. Um deploy que não muda a versão do `Cargo.toml` não aparece, e o ADR 0246 deixou o commit para depois.

O `rors build` já lê o commit do git e o grava no `build-manifest.json`. O binário, porém, não o recebia, e o `/metrics` não tinha como publicá-lo.

## Decisão

1. **O `rors build` passa o commit ao compilador:** o `cargo build --release` roda com `RORS_BUILD_COMMIT=<sha>` (o `git rev-parse HEAD`). Fora de um repositório git, a variável é removida do ambiente do `cargo`, para que um valor herdado do shell não vire o commit do binário.
2. **O `rors-web` lê a variável na compilação** (`option_env!`) e publica o rótulo `commit` em `rors_build_info`:
   - só se o valor for um SHA do git, de 7 a 64 dígitos hexadecimais minúsculos;
   - qualquer outro valor fica de fora, em vez de virar rótulo;
   - não muda nada no código do app, e os projetos existentes ganham o rótulo no próximo `rors build`.
   ```text
   rors_build_info{version="0.4.0",app="genver2",env="development",service_version="0.1.0",commit="81bcb940f4ea48881bffc1d63822656d68a710db"} 1
   ```
3. **A anotação "Deploys" agrupa por `service_version` e `commit`.** Um commit novo marca um deploy mesmo sem mudar a versão. O texto da anotação traz os dois.
4. **Fora deste incremento:**
   - o commit na imagem do `rors build --docker`: o `Dockerfile` gerado compila dentro do contêiner, sem a variável, e precisaria de um `ARG` (chegou no ADR 0248);
   - a marca de mudanças não commitadas (`dirty`), que fica só no `build-manifest.json` (chegou no ADR 0299);
   - o commit nos logs e nos traces (nos logs, no evento de início do servidor, chegou no ADR 0250).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O app passar o commit no `App::builder()` | Exigiria mudar o `lib.rs` de cada projeto e um `option_env!` no código do app; no `rors-web`, vale para todos sem mudança |
| Ler o commit do `build-manifest.json` no boot | O arquivo só existe no pacote do `rors build` e fica ao lado do binário, não dentro dele |
| Um `build.rs` no app que chame o `git` | Rodaria o `git` em toda compilação, também em desenvolvimento, e falharia sem o `git` instalado |

## Consequências

- **Positivas:**
  - cada deploy de um commit novo aparece nos dashboards;
  - o commit em produção fica visível no `/metrics`, sem acesso ao servidor.
- **Negativas:**
  - a cada commit novo, o `rors build` recompila o `rors-web` e o que depende dele, porque o valor da variável muda;
  - um `cargo build --release` direto, sem o `rors build`, gera um binário sem o rótulo.
- **Verificação:**
  - teste do comando do `cargo` montado pelo `rors build`: com o commit, a variável vai; sem ele, é removida; e os argumentos continuam os mesmos;
  - teste do rótulo: aceita SHAs curtos e completos e recusa texto vazio, curto, com maiúsculas, com aspas, um nome de branch e um valor longo;
  - os testes falham sem passar a variável, sem removê-la, sem conferir o SHA e sem o commit na anotação;
  - num projeto gerado e commitado, o binário do `rors build` publicou no `/metrics` o mesmo SHA do `git rev-parse HEAD` (a linha acima).
