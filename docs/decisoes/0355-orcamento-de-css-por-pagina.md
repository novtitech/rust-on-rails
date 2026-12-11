# 0355. Orçamento de CSS por página

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0354](0354-orcamento-de-javascript-por-pagina.md), [docs/05 §5.10](../05-frontend.md#510-bundling-e-entrega-de-assets)

## Contexto

O [ADR 0354](0354-orcamento-de-javascript-por-pagina.md) criou o orçamento de JavaScript por página e deixou o de CSS de fora. O CSS também bloqueia a primeira pintura, e o Tailwind de um projeto grande cresce com cada classe nova. O manifest do Vite lista, em cada chunk, o CSS que ele extrai (`css`), e um chunk só de CSS tem um `file` terminado em `.css`. O mesmo percurso pelos `imports` serve para os dois tipos.

## Decisão

1. **A chave `frontend.budget.page_css` aceita o mesmo formato da `page_js`:** de 1 byte a 1 GiB, vazia desliga, e um valor ilegível falha ao carregar a configuração (`RORS-CFG-002`) e no `rors build`. As duas são independentes: pode haver só uma, ou as duas.
2. **O CSS da página é a soma do `css` e dos `file` terminados em `.css`** dos mesmos chunks que o JavaScript conta: a entrada, a página e os `imports` estáticos das duas, cada arquivo uma vez, sem compressão. O CSS de um `dynamicImports` fica de fora.
3. **Um só código, `RORS-VIEW-006`, e uma só etapa, `budget`.** A mensagem separa o JavaScript do CSS, cada um com a sua chave e o seu limite, e lista primeiro o JavaScript.
4. **Todo caminho de CSS do manifest é conferido, com ou sem orçamento de CSS.** Um `css` com `..` ou raiz faz o manifest falhar (`RORS-VIEW-002`) também quando só o orçamento de JavaScript está ligado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um orçamento só para JavaScript e CSS juntos | Os dois crescem por motivos diferentes e se corrigem de jeitos diferentes; somados, um esconde o outro |
| Contar só o `css` dos chunks | Um chunk que é só CSS tem o arquivo em `file`, e ficaria de fora |
| Um código de erro novo para o CSS | A correção é a mesma (carregar menos na página ou aumentar o orçamento); a mensagem já diz qual chave passou |

## Consequências

- **Positivas:**
  - o CSS de cada página também aparece no build, com os maiores arquivos.
- **Negativas e riscos:**
  - um CSS carregado por um `<link>` escrito à mão, fora do manifest, não entra na soma.
- **Migração e compatibilidade:**
  - aditiva: só vale com `[frontend.budget] page_css` no `rors.toml`. Com só a `page_js`, o resultado é o do ADR 0354, com a mensagem agora dizendo "JavaScript acima de `frontend.budget.page_js`".
- **Fora deste incremento:**
  - o tamanho comprimido (chegou no ADR 0358);
  - um orçamento diferente por página;
  - a chave no `rors.toml` do `rors new`.

## Verificação

- **Teste unitário em `crates/rors-core/src/config.rs`:** `the_page_budget_is_off_by_default_and_rejects_sizes_it_cannot_read` cobre também a `page_css` e o erro ao carregar a configuração.
- **Teste unitário em `crates/rors-cli/src/frontend_budget.rs`:** `the_css_budget_counts_the_css_each_page_loads_with_it` cobre:
  - o `css` dos chunks e o chunk só de CSS;
  - o CSS de um `dynamicImports`, que fica de fora;
  - o limite exato;
  - os dois orçamentos juntos, com a ordem e as chaves na mensagem;
  - o caminho de CSS forjado, com o orçamento de CSS e só com o de JavaScript.
- **Teste unitário em `crates/rors-cli/src/frontend_budget.rs`:** `the_budget_comes_from_rors_toml_only_for_react_with_a_limit` cobre a leitura das duas chaves.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `css` dos chunks ignorado;
  - o chunk só de CSS ignorado;
  - o caminho do `css` sem conferência;
  - a `page_css` não lida do `rors.toml`.
