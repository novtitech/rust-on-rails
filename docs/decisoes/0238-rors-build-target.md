# 0238. `rors build --target`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0234](0234-sbom-no-rors-build.md), [ADR 0235](0235-cbom-no-rors-build.md), [docs/07 §`rors build`](../07-cli.md#rors-build)

## Contexto

O `rors build` (ADR 0031) compila para a plataforma do `rustc`. A docs/07 planeja `rors build --target x86_64-unknown-linux-musl`. Ele serve para gerar o pacote de um servidor com outra arquitetura (`aarch64`) ou um binário estático (musl), a partir da máquina de desenvolvimento ou do CI.

O SBOM e o CBOM (ADRs 0234 e 0235) dependem da plataforma, porque as dependências condicionais (`cfg(target_os)`) mudam com ela.

## Decisão

1. **`rors build --target <plataforma>`** repassa `--target` ao `cargo build --release`. O binário vem de `target/<plataforma>/release/`, com `.exe` só para plataformas Windows. O resto do pacote não muda.
2. **SBOM e CBOM da plataforma do build.** O `cargo metadata --filter-platform` e o `cargo tree --target` recebem a plataforma do `--target`. Sem ela, recebem a do `rustc`, como antes.
3. **`build-manifest.json` com `target`.** O campo só aparece com `--target`. Manifests antigos, sem ele, continuam válidos.
4. **Entrada conferida antes de qualquer etapa:**
   - a plataforma tem de 3 a 80 caracteres, só letras minúsculas, dígitos, `_`, `.` e `-`, com ao menos um `-`;
   - ela não começa com `-` nem com `.`, porque vira argumento do `cargo` e nome de pasta;
   - `--target` com `--docker` é recusado. O `Dockerfile` gerado compila dentro da imagem, para a plataforma dela, e ignoraria o `--target`.
5. **Sem instalar nada.** O comando não roda o `rustup target add` nem escolhe o linker. Se o `cargo` falha com `--target`, a mensagem lembra as duas coisas.
6. **Fora deste incremento:**
   - o `rors deploy onprem` com `--target` (ele constrói para a plataforma local), que chegou no [ADR 0239](0239-plataforma-no-deploy-onprem.md);
   - imagens multi-arch e musl no `Dockerfile`;
   - conferir se a plataforma do pacote é a do servidor (também no ADR 0239).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Usar o `cross` ou o `cargo-zigbuild` | Ferramentas externas a instalar; a escolha é da pessoa, e o `--target` funciona com qualquer uma configurada no cargo |
| Instalar a plataforma com o `rustup` automaticamente | Mudaria o toolchain da pessoa sem ela pedir |
| Aceitar `--target` com `--docker` e ignorá-lo | O pacote diria uma plataforma e a imagem teria outra |

## Consequências

- **Positivas:**
  - o pacote para um servidor ARM ou um binário estático sai do mesmo comando, com SBOM e CBOM corretos para a plataforma;
  - o manifest diz para qual plataforma o binário foi feito.
- **Negativas:**
  - a pessoa instala a plataforma e, se precisar, o linker. Para o musl, o linker do sistema costuma bastar;
  - o `rors deploy onprem` ainda não usa o `--target`.
- **Verificação:**
  - num projeto gerado, `--target x86_64-unknown-linux-gnu` gravou o binário de `target/x86_64-unknown-linux-gnu/release/` no pacote, com `target` no manifest e o SBOM com os mesmos 213 componentes;
  - com `x86_64-unknown-linux-musl` não instalado, o build parou na etapa `cargo` com a dica do `rustup target add`;
  - um build musl de verdade não foi feito, porque a plataforma não está instalada no ambiente desta mudança.
