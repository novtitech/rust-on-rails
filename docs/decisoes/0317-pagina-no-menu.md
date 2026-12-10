# 0317. Página no menu com `rors g page --nav`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [docs/07](../07-cli.md), [ADR 0216](0216-generate-page.md), [ADR 0316](0316-menu-de-navegacao-do-scaffold.md)

## Contexto

O ADR 0316 criou o menu do `AppLayout` (`web/src/layouts/nav.ts`) e pôs nele as listas do `rors g scaffold`. As páginas do `rors g page` (ADR 0216) ficaram de fora. Uma página de relatório ou de painel precisava do link escrito à mão. Já uma página que é passo de um fluxo, como o checkout, não deve entrar no menu.

## Decisão

1. **`rors g page <fatia>/<Pagina> --nav`** acrescenta o link da página acima da marca `// rors:nav`, com o título da página e a rota tipada. A regra do import das rotas é a do ADR 0316:

   ```ts
   { label: "Order History", href: routes.orders.order_history() },
   ```

2. **Sem `--nav`, o menu fica como está.** No scaffold, a lista sempre entra no menu. No `page`, o link é opcional, porque muitas páginas são passos de um fluxo.
3. **O `--nav` sem o `nav.ts`, ou sem a marca uma vez só, é recusado,** e nada é gravado. A pessoa pediu o link, e silenciar a recusa deixaria a página fora do menu sem aviso. O scaffold, que não pede, continua seguindo sem o menu.
4. **O MCP aceita `nav` no `generate` de `page`,** como o `--nav` da CLI.
5. **Fora deste incremento:** as permissões no cliente (`can(...)`), para esconder um link que a action recusaria.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Toda página no menu, como no scaffold | Os passos de fluxo (checkout, confirmação) apareceriam no menu |
| O `--nav` sem o menu só avisar | O pedido explícito falharia em silêncio no meio da saída do gerador |

## Consequências

- **Positivas:**
  - uma página avulsa entra no menu com a rota conferida pelo TypeScript.
- **Negativas:**
  - mais uma opção no `rors g page`.

## Verificação

- **Testes unitários:**
  - `nav_puts_the_page_in_the_menu_and_needs_the_mark` (`rors-cli/src/data/page.rs`) confere a recusa sem o `nav.ts` e sem a marca, o menu intocado sem `--nav` e o `nav.ts` com o link e o import;
  - `generate_page_simulates_the_action_the_component_and_the_test` (`rors-cli/src/mcp/tools.rs`) confere o `nav` do MCP e o menu intocado sem ele.
- **Num projeto gerado** (`rors new --preset fullstack` e `rors g slice orders`):
  - `rors g page orders/OrderHistory --nav` pôs o link da página no `nav.ts`;
  - `rors g page orders/Checkout`, sem a opção, deixou o menu como estava;
  - depois do `rors contracts`, o `rors verify` passou, com o `tsc` da etapa `web`;
  - sem a marca no `nav.ts`, `rors g page orders/Report --nav` recusou:
  ```text
  ✗ --nav põe a página no menu de web/src/layouts/nav.ts, acima da marca `// rors:nav`, e o arquivo não existe ou não tem a marca (uma vez só): crie o menu como o `rors new --preset fullstack` ou acrescente o link à mão. Nada foi alterado
  ```
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `--nav` ignorado;
  - o link sempre gravado;
  - a rota da lista no lugar da rota da página;
  - o `nav` do MCP ignorado.
