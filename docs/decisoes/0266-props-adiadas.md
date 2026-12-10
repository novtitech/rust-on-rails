# 0266. Props adiadas (`Page::defer` e `<Deferred>`)

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0015](0015-bridge-servidor.md), [ADR 0021](0021-rors-react-no-projeto.md), [ADR 0265](0265-partial-reload.md)

## Contexto

O docs/05 planeja as props adiadas: dados lentos (recomendações, relatórios) que não devem segurar o primeiro paint. O Inertia 2 (e o 3, que o projeto gerado usa) tem o protocolo:

- o objeto da página traz `deferredProps: { grupo: [props] }`;
- logo depois de mostrar a página, o cliente faz uma recarga parcial por grupo, com `only` igual às props do grupo;
- o componente `<Deferred data="prop" fallback={…}>` mostra o `fallback` até a prop chegar.

O ADR 0265 já deu à action o `PartialReload::requested`, que atende essa recarga. Faltava o servidor anunciar as adiadas.

## Decisão

1. **`Page::new(..).defer("prop")`** anuncia a prop no grupo `default`. **`.defer_in("grupo", "prop")`** põe em outro grupo: cada grupo é uma requisição, e um grupo lento não atrasa os outros. Repetir a mesma prop no mesmo grupo não a duplica.
2. **A action decide quando calcular:** `reload.requested("Pagina", "prop")` (ADR 0265) só é verdadeiro na recarga parcial que pede a prop. Na primeira visita ela não é calculada e não vai.
3. **`deferredProps` só sai fora de uma recarga parcial da mesma página.** Na recarga que busca as adiadas, ou em qualquer outra da mesma página, a camada não as anuncia de novo, como o Laravel faz. Assim o cliente não repete o pedido em laço. Sem `defer`, o objeto não tem a chave.
4. **O `@rors/react` do projeto gerado reexporta o `Deferred`** do `@inertiajs/react`, com os tipos dele. O `fallback` é obrigatório.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `#[bridge(defer)]` num campo do tipo `Deferred<T>`, como o exemplo do docs/05 | Macro e tipo novos; o `defer` + `requested` dá o mesmo protocolo com código comum e fica como base do atributo |
| A camada descobrir sozinha quais props faltam e anunciá-las | Ela não sabe quais props a página espera; uma prop esquecida viraria adiada sem ninguém pedir |
| Streaming do HTML com Suspense | Exige SSR, que ainda não existe |

## Consequências

- **Positivas:** um dado lento sai do primeiro paint com duas linhas na action e um `<Deferred>` na página.
- **Negativas:**
  - Cada grupo é uma requisição a mais, e a action roda de novo (com `wants`/`requested` ela calcula só o pedido).
  - Um `defer` sem o `requested` correspondente faz o cliente pedir e receber nada; o `<Deferred>` fica no `fallback`.
- **Fora deste incremento:** os atributos `#[bridge(defer)]` e `#[bridge(lazy)]`; o `rors g page` gerar um exemplo de prop adiada (chegou no ADR 0284, com `--defer`).

## Verificação

- **Teste:** `deferred_props_are_announced_on_the_first_visit_and_fetched_by_a_partial_reload` (`examples/hello/tests/bridge.rs`) cobre:
  - primeira visita com `deferredProps = {"default": ["relatorio"], "lentas": ["grafico", "lista"]}`, sem as adiadas nas props e sem repetição;
  - a recarga parcial do grupo `lentas` traz `grafico` e `lista`, sem `deferredProps`;
  - uma página sem `defer` não tem a chave.
- **Provas de falha:**
  - o teste quebra sem o anúncio, com o anúncio repetido na recarga parcial e com a prop duplicada no grupo;
  - o teste `fullstack_project_has_the_web_frontend` (`rors-cli`) quebra sem o `Deferred` no `index.ts`.
- **Projeto gerado:** `rors new --preset fullstack` com uma página que usa `<Deferred data="relatorio" fallback={…}>` de `@rors/react`. O `npm run typecheck`, o `npm run build` e o `rors verify` passaram. Sem o `fallback`, o `tsc` recusa com `error TS2741: Property 'fallback' is missing in type '{ data: string; children: Element; }' but required in type 'DeferredProps'`.
