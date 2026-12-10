# 0216. `rors generate page`: páginas React pelo Bridge

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0015](0015-bridge-servidor.md), [ADR 0016](0016-contratos-typescript.md), [ADR 0017](0017-frontend-no-rors-new.md), [ADR 0042](0042-generate-scaffold.md), [docs/05](../05-frontend.md), [docs/07](../07-cli.md)

## Contexto

Uma tela nova no preset `fullstack` tem sempre as mesmas partes: uma action `GET` que devolve `Page`, as props com `#[derive(Contract)]`, o componente em `web/src/pages/` com o tipo de `@/generated/contracts` e um teste que visita a página. A skill `rors-page` descreve esse caminho, mas cada parte era escrita à mão: o nome do componente na `Page::new` ficava diferente do arquivo, as props não derivavam `Contract` e a tela saía sem teste. O `scaffold` gera páginas, mas só as do CRUD de um Record. A docs/07 planeja `rors g page <fatia/Pagina>`.

## Decisão

1. **`rors generate page <fatia>/<Pagina> [--path <caminho>] [--dry-run] [--json]`**, numa fatia que já existe de um projeto com `web/` (o `@rors/react` em `web/src/rors/`):
   - **a action e as props:** em `<fatia>/pages.rs`, criado ou estendido e declarado no `mod.rs` da fatia, as props `<Pagina>Props` (vazias, com `Serialize` e `Contract`) e a action `GET` `<pagina>_page`, que devolve `Page::new("<fatia>/<Pagina>", ..)` com o nome `<fatia>.<pagina>`;
   - **o componente:** `web/src/pages/<fatia>/<Pagina>.tsx`, que recebe as props tipadas de `@/generated/contracts`. O `web/AGENTS.md` ganha a página, como nos demais geradores;
   - **o teste:** `tests/page_<fatia>_<pagina>.rs`, que visita a rota como o Inertia (`X-Inertia: true`) e confere o `200` e o componente.
2. **Rota:** por padrão, `/<fatia>/<pagina-em-kebab>`. `--path` aceita só minúsculas, dígitos, `-`, `_` e `/`, começando em `/`, sem `//` nem `..` e até 200 caracteres. Páginas com parâmetros (`{id}`) continuam escritas à mão, como no `scaffold`, porque precisam buscar o registro e decidir o `404`.
3. **Pública por padrão, com aviso:** a página não mostra dados e a action não tem login. O gerador avisa que, antes de mostrar dados de alguém, a action precisa exigir o login (`Current<User>`) e conferir o dono. Leituras (`GET`) ficam fora do `rors check authz`, como as do `scaffold`.
4. **Recusas, sem gravar nada:** projeto sem `web/`, fatia inexistente, nome fora de `<fatia>/<CamelCase>`, caminho inválido, rota `<fatia>.<pagina>` já declarada em `pages.rs`, função ou props com o mesmo nome e componente ou teste que já existem.
5. **Próximo passo:** `rors contracts`, que grava o tipo das props em `contracts.ts` e a rota em `routes.ts`. Sem ele, a etapa `contracts` do `rors verify` avisa e o `typecheck` não acha o tipo.
6. **No MCP:** o `generate` ganha `kind: "page"`, com a página em `name` e o caminho opcional em `path`, em simulação por padrão. A skill `rors-page` passa a citar o gerador como ponto de partida.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A action em `actions.rs` | O `scaffold` e as APIs já disputam esse arquivo; `pages.rs` separa as telas, como na fatia `accounts` do `rors g auth` |
| Página com parâmetro de rota (`--path /orders/{id}`) | O gerador teria de inventar a busca, o `404` e a autorização do registro; o `scaffold` já faz isso para Records |
| Rodar o `rors contracts` dentro do gerador | Ele compila o projeto inteiro; o gerador continua rápido e diz o próximo passo, como o `scaffold` |
| Página com login por padrão | Exigiria o `rors g auth` em todo projeto; uma página sem dados não expõe nada, e o aviso diz quando exigir |

## Consequências

- Uma tela nova nasce com o nome do componente, o tipo das props, a rota e o teste em acordo, e o projeto passa no `rors verify` depois do `rors contracts`.
- As props começam vazias: o time acrescenta os campos no Rust, roda o `rors contracts`, e o TypeScript mostra no componente o que mudou.
