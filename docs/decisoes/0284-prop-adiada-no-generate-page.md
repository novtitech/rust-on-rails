# 0284. Prop adiada no `rors generate page`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0216](0216-generate-page.md), [ADR 0265](0265-partial-reload.md), [ADR 0266](0266-props-adiadas.md)

## Contexto

O ADR 0266 deu ao servidor as props adiadas (`Page::defer` e `PartialReload::requested`) e ao `@rors/react` o `<Deferred>`. Usá-las pede três peças que precisam casar: a prop opcional nas props, a action que só a calcula na recarga parcial e o `<Deferred>` com o mesmo nome no componente. O `rors generate page` (ADR 0216) gerava só a página vazia, e o ADR 0266 deixou o exemplo gerado para depois.

## Decisão

1. **`rors generate page <fatia>/<Pagina> --defer <prop>`** gera a página com uma prop adiada de exemplo. A prop é em snake_case e passa pela mesma conferência dos demais nomes do gerador (palavras reservadas recusadas).
2. **As props** ganham o campo `pub <prop>: Option<String>` com `#[serde(skip_serializing_if = "Option::is_none")]`. No `contracts.ts`, ele vira `<prop>?: string | null`.
3. **A action** recebe o `PartialReload`, calcula a prop só quando `reload.requested("<fatia>/<Pagina>", "<prop>")` e devolve a `Page` com `.defer("<prop>")`. O valor de exemplo é `"pronto"`, e o comentário diz para trocar o tipo e o cálculo pelo dado lento.
4. **O componente** importa o `Deferred` do `@rors/react` e mostra a prop dentro de `<Deferred data="<prop>" fallback={<p>Carregando…</p>}>`.
5. **O teste gerado** confere as duas visitas:
   - na primeira, a prop fica de fora das props e aparece em `deferredProps.default`;
   - na recarga parcial com `X-Inertia-Partial-Data: <prop>`, a prop vem e `deferredProps` não sai de novo.
6. **Sem `--defer`, nada muda.** A ferramenta MCP `generate` aceita `defer` com `kind: "page"`, e uma prop inválida é erro de argumento (`RORS-AI-008`).
7. **Fora deste incremento:**
   - mais de uma prop adiada ou um grupo diferente de `default` pelo gerador (o código gerado mostra onde chamar `.defer_in`);
   - os atributos `#[bridge(defer)]` e `#[bridge(lazy)]`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Sempre gerar a prop adiada | Toda página nova teria uma prop de exemplo para apagar, e a maioria não tem dado lento |
| Uma skill que explica o padrão, sem gerador | As três peças precisam do mesmo nome; o gerador as escreve juntas e o teste prova que casam |
| A prop como `String`, com o valor vazio na primeira visita | O `<Deferred>` decide pela ausência da prop: com ela presente, o `fallback` nunca apareceria |

## Consequências

- **Positivas:**
  - um dado lento fora do primeiro paint sai de um comando, com o teste do protocolo;
  - o exemplo gerado é o padrão que o docs/05 descreve.
- **Negativas:**
  - o `--defer` gera só uma prop; as demais entram à mão, copiando o padrão.

## Verificação

- Os testes `a_deferred_prop_is_left_for_the_partial_reload_and_shown_in_deferred` e `invalid_input_is_refused` (`rors-cli/src/data/page.rs`) e `generate_page_simulates_the_action_the_component_and_the_test` (`rors-cli/src/mcp/tools.rs`) cobrem o código gerado, a prop inválida e o MCP.
- Num projeto novo (`rors new loja`, `rors g slice orders`, `rors g page orders/Report --defer resumo`, `rors contracts`), o `contracts.ts` trouxe `resumo?: string | null;`, o teste gerado `page_orders_report` passou, o `tsc --noEmit` de `web/` também, e o `rors verify` terminou com `✔ verify passou`.
