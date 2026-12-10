# 0234. SBOM CycloneDX no pacote do `rors build`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0221](0221-crypto-inventory.md), [docs/09 §9.2](../09-seguranca.md), [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo)

## Contexto

A docs/09 diz que o build gera um SBOM CycloneDX, e a docs/11 lista o SBOM entre os itens planejados. O ADR 0031 deixou assinatura, SBOM e CBOM para depois. Sem o SBOM, quem opera o app não tem como responder, a partir do pacote que está no servidor, se uma crate vulnerável foi para produção.

O `rors crypto inventory` (ADR 0221) já escreve CycloneDX 1.6 a partir do `Cargo.lock`. Para um SBOM, porém, o `Cargo.lock` não basta: ele traz as dependências de desenvolvimento, as de outras plataformas e as opcionais desligadas.

## Decisão

1. **O `rors build` grava `sbom.cdx.json` no pacote**, um documento CycloneDX 1.6 em JSON. O arquivo entra no `build-manifest.json` com tamanho e SHA-256, como os demais arquivos do pacote. Assim o `rors deploy onprem` o envia e o confere. `--no-sbom` desliga a geração. Uma falha ao montar o SBOM faz o build falhar.
2. **Entram as crates que o `cargo build` compila**, contadas assim:
   - o `cargo tree --edges normal,build` decide quais crates entram. Ele usa o resolvedor de features da edição e só a plataforma do build;
   - o `cargo metadata --filter-platform <host>` dá a origem, a licença e o grafo de cada crate;
   - o `Cargo.lock` dá o SHA-256 das crates do registro.

   Usar só o `cargo metadata` não serve, porque ele unifica as features. Num projeto SQLite gerado, ele listava 25 crates que o build não compila, como `sqlx-mysql` e `sqlx-postgres`.
3. **Conteúdo do documento:**
   - em `metadata`, o app (`application`), a ferramenta (`rors` e a versão) e o horário do build;
   - um componente `library` por crate, com `licenses` (a expressão SPDX do `Cargo.toml`). As crates do crates.io trazem também `purl` (`pkg:cargo/<nome>@<versão>`) e `hashes` (o SHA-256 do `Cargo.lock`);
   - `dependencies`, com o grafo entre esses componentes.
4. **Nada de URL nem de caminho local.** As crates de git, de outro registro ou locais ficam sem `purl`. A origem delas aparece só como `rors:source` = `git`, `registry` ou `path`, e a referência é `<nome>@<versão>#<origem>`. Uma URL de git pode levar um token, e um caminho local expõe a máquina de quem fez o build.
5. **Fora deste incremento:**
   - as attestations do BuildKit (SBOM e proveniência) na imagem do `--docker`;
   - a assinatura do pacote e do SBOM;
   - o CBOM no pacote, que chegou no [ADR 0235](0235-cbom-no-rors-build.md);
   - a validação do SBOM contra o RustSec no deploy.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `cargo-cyclonedx` ou `cargo-auditable` | Dependência externa a instalar; a escolha de ferramentas da cadeia de suprimentos é humana, e os dados já saem do `cargo` |
| Só o `Cargo.lock` (como o `crypto inventory`) | Listaria dependências de desenvolvimento, de outras plataformas e opcionais desligadas |
| Só o `cargo metadata` | Unifica as features e lista crates que não são compiladas (25 a mais no projeto de teste) |
| Ler o `--unit-graph` do cargo | Exige o nightly |

## Consequências

- **Positivas:**
  - o pacote no servidor diz o que está em produção, com licença e hash de cada crate;
  - um scanner de SBOM (Grype, Dependency-Track) pode ler o arquivo direto.
- **Negativas:**
  - o build chama o `cargo tree`, o `cargo metadata` e o `rustc -vV`, o que custa poucos segundos;
  - as arestas do grafo vêm do `cargo metadata` e podem incluir uma dependência entre duas crates compiladas que o resolvedor da edição não ativou;
  - as crates locais e de git ficam sem hash.
- **Verificação:**
  - num projeto gerado com SQLite, os 213 componentes do SBOM batem com as crates do `cargo tree --edges normal,build`, sem referências soltas no grafo e sem caminhos locais;
  - o documento não foi validado por uma ferramenta oficial do CycloneDX nesta mudança.
