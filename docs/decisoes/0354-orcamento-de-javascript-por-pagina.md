# 0354. Orçamento de JavaScript por página no `rors build`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0015](0015-bridge-servidor.md), [ADR 0017](0017-frontend-no-rors-new.md), [docs/05 §5.10](../05-frontend.md#510-bundling-e-entrega-de-assets)

## Contexto

O docs/05 §5.10 planeja `[frontend.budget] page_js = "150KB"` no `rors.toml`, com o `rors build` falhando se uma página passar do orçamento. Uma dependência que cresce sem ninguém notar só aparece no tempo de carregamento em produção. O manifest do Vite (`<build_dir>/.vite/manifest.json`), que o Bridge já lê ([ADR 0015](0015-bridge-servidor.md)), diz que arquivo cada chunk gera e o que ele importa. Isso basta para medir cada página sem dependência nova.

## Decisão

1. **A chave `frontend.budget.page_js` aceita um tamanho** (`"150KB"`, `"200KiB"`, `"1024"`): `KB`, `MB` e `GB` em potências de 1000, `KiB`, `MiB` e `GiB` em potências de 1024, de 1 byte a 1 GiB. Vazia (o padrão), desliga. Um valor ilegível falha ao carregar a configuração (`RORS-CFG-002`) e no `rors build`; não desliga o orçamento em silêncio.
2. **Cada página é uma entrada dinâmica do manifest** (`isDynamicEntry`), que é como o `import.meta.glob` do `createBridgeApp` divide as páginas. Sem nenhuma, a entrada `frontend.entry` sozinha é a página.
3. **O peso da página é a soma dos arquivos `.js` que ela carrega ao abrir:** a entrada, a página e o que as duas importam estaticamente (`imports`, recursivamente), cada arquivo uma vez. Os `dynamicImports` ficam de fora, porque só carregam quando o código pede, e o CSS também. O tamanho é o do arquivo no disco, sem compressão: não depende do servidor e não precisa de uma crate de gzip ou brotli.
4. **A etapa `budget` do `rors build` roda logo depois do `npm run build`.** Uma página acima do limite falha o build com `RORS-VIEW-006`. A mensagem lista cada página, da maior para a menor, com o total e os três maiores arquivos. Sem orçamento, a etapa não aparece no relatório. No `--json`, ela entra em `steps` como as demais.
5. **O manifest é entrada não confiável.** Ele tem até 4 MiB e até 10 mil chunks por página, e todo `file` precisa ser um caminho relativo só com partes normais, sem `..` nem raiz. Um manifest ausente, inválido, sem a entrada, com um chunk citado que não existe ou com um arquivo que o build não gerou falha com `RORS-VIEW-002`, em vez de passar sem conferir.
6. **O orçamento vem só do `rors.toml`**, como as chaves de `[ai]`: o build não escolhe ambiente. O `config/<env>.toml` pode tê-la, mas o build não a lê de lá.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Medir o tamanho comprimido (gzip ou brotli) | Precisa de uma crate nova, e o resultado depende do nível de compressão do servidor; o tamanho cru é estável e conservador |
| Contar também os `dynamicImports` | Somaria código que a página só carrega sob demanda, que é justamente a forma de cumprir o orçamento |
| Um aviso em vez de falha | O docs/05 diz que o build falha; um aviso no CI passa despercebido |
| Ligado por padrão com 150 KB | Faria falhar o build de projetos que já existem, sem mudança no código deles |

## Consequências

- **Positivas:**
  - o crescimento do JavaScript de uma página aparece no build, com os arquivos que mais pesam.
- **Negativas e riscos:**
  - o tamanho sem compressão é maior que o transferido pela rede; o orçamento precisa considerar isso;
  - um plugin do Vite que muda o formato do manifest pode fazer a etapa falhar com `RORS-VIEW-002`.
- **Migração e compatibilidade:**
  - aditiva: só vale com `[frontend.budget] page_js` no `rors.toml`;
  - a seção `[frontend]` ganha a subseção `budget`; uma chave desconhecida dentro dela é recusada, como no resto da configuração.
- **Fora deste incremento:**
  - o orçamento de CSS (chegou no ADR 0355) e o tamanho comprimido (chegou no ADR 0358);
  - o orçamento por página com valores diferentes;
  - a chave no `rors.toml` do `rors new`.

## Verificação

- **Teste unitário em `crates/rors-core/src/config.rs`:** `the_page_budget_is_off_by_default_and_rejects_sizes_it_cannot_read` cobre as unidades, os limites, o padrão desligado e o erro ao carregar a configuração.
- **Testes unitários em `crates/rors-cli/src/frontend_budget.rs`:**
  - `each_page_weighs_the_entry_plus_its_static_imports_once`: as páginas, os imports com ciclo, o arquivo compartilhado contado uma vez, o CSS e os `dynamicImports` fora, o limite exato e a mensagem;
  - `without_pages_the_entry_alone_is_weighed`;
  - `a_broken_or_forged_manifest_fails_instead_of_passing`: o manifest ausente, a entrada ausente, os caminhos com `..` e absolutos, o chunk citado ausente e o arquivo não gerado;
  - `the_budget_comes_from_rors_toml_only_for_react_with_a_limit`.
- **Teste em `crates/rors-cli/src/release.rs`:** `the_budget_step_fails_the_build_only_when_a_page_passes_the_limit` cobre a etapa sem orçamento, dentro dele, acima dele e com um orçamento ilegível. A chamada da etapa dentro do `pipeline` não tem teste próprio, porque o `pipeline` roda o `npm run build` antes dela.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - a soma que conta os `dynamicImports`;
  - o limite com `>=`;
  - o orçamento ilegível tratado como desligado;
  - o carregamento da configuração sem validar o orçamento.
