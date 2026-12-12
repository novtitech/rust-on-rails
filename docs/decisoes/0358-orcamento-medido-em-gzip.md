# 0358. Orçamento de bundle medido em gzip

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0354](0354-orcamento-de-javascript-por-pagina.md), [ADR 0355](0355-orcamento-de-css-por-pagina.md), [docs/05 §5.10](../05-frontend.md#510-bundling-e-entrega-de-assets)

## Contexto

Os orçamentos de JavaScript e de CSS por página ([ADRs 0354](0354-orcamento-de-javascript-por-pagina.md) e [0355](0355-orcamento-de-css-por-pagina.md)) medem o tamanho do arquivo no disco. Quem define o orçamento costuma pensar no que a rede transfere, e esse número é bem menor. Medir comprimido exigia uma crate de compressão, e o mantenedor aprovou o `flate2` em 2026-12-11.

## Decisão

1. **A chave `frontend.budget.measure` escolhe a medida:** `raw` (padrão, o tamanho no disco, como antes) ou `gzip`. Ela vale para `page_js` e `page_css`. Outro valor é recusado ao carregar a configuração. Sozinha, não liga nenhum orçamento.
2. **Em `gzip`, cada arquivo é comprimido em memória, no nível 6, e só os bytes de saída são contados.** O resultado não é gravado. O nível 6 é o padrão do gzip e de boa parte dos servidores.
3. **O `flate2` entra só no `rors-cli`, com o backend em Rust puro** (`default-features = false, features = ["rust_backend"]`, sobre o `miniz_oxide` que já estava no `Cargo.lock`). Não há código C. A única crate nova na árvore é a `crc32fast`. O `cargo deny check` passa sem mudança no `deny.toml`.
4. **Um arquivo acima de 64 MiB não é comprimido:** a etapa falha com `RORS-VIEW-006` e sugere `measure = "raw"`. É o limite de entrada que o build aceita ler.
5. **A mensagem diz a medida:** o cabeçalho do `RORS-VIEW-006` ganha "(tamanhos em gzip)" quando a medida é `gzip`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Brotli | Precisaria de outra crate; o gzip é o que todo servidor oferece e basta para um orçamento |
| `miniz_oxide` direto, sem o `flate2` | Exporta só o deflate cru; o cabeçalho e o CRC32 do gzip ficariam escritos à mão |
| Backend `zlib` ou `zlib-ng` | Trazem código C e ferramentas de build |
| `gzip` por padrão | Mudaria o resultado de quem já usa o orçamento dos ADRs 0354 e 0355 |

## Consequências

- **Positivas:**
  - o orçamento pode ser escrito no número que a rede transfere.
- **Negativas e riscos:**
  - a compressão custa CPU no build, proporcional ao tamanho dos assets;
  - um servidor que comprime com brotli ou com outro nível transfere um pouco menos ou um pouco mais que o medido.
- **Migração e compatibilidade:**
  - aditiva: o padrão `raw` mantém o comportamento anterior;
  - dependência nova `flate2` (e `crc32fast`) só no binário `rors`.

## Verificação

- **Teste unitário em `crates/rors-core/src/config.rs`:** `the_page_budget_is_off_by_default_and_rejects_sizes_it_cannot_read` cobre o padrão `raw`, a leitura de `gzip` e a recusa de uma medida desconhecida.
- **Teste unitário em `crates/rors-cli/src/frontend_budget.rs`:** `the_gzip_measure_weighs_what_the_network_would_transfer` cobre:
  - a mesma página acima do limite medida crua e dentro dele em gzip;
  - o tamanho em gzip;
  - a mensagem;
  - a leitura do `rors.toml`;
  - a medida sozinha, que não liga o orçamento.
- **`cargo deny check`:** advisories, bans, licenças e fontes ok; `cargo tree -i flate2` mostra só o `rors-cli`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - a medida `gzip` ignorada;
  - a `measure` não lida do `rors.toml`.
