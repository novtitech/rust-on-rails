# 0316. Menu de navegação com as páginas do scaffold

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05](../05-frontend.md), [ADR 0042](0042-generate-scaffold.md), [ADR 0269](0269-usuario-e-sair-no-layout.md)

## Contexto

O `rors g scaffold` gera as quatro páginas de um recurso, mas nada levava até elas: o `AppLayout` do preset `fullstack` só mostrava o flash e, com o `rors g auth`, quem está logado (ADR 0269). Depois de três scaffolds, a pessoa digitava as URLs ou escrevia o menu à mão. O ADR 0269 deixou de fora o menu gerado com as páginas do scaffold.

## Decisão

1. **O `rors new --preset fullstack` cria `web/src/layouts/nav.ts`,** com a lista `nav` (rótulo e rota tipada) vazia e a marca `// rors:nav`:

   ```ts
   export const nav: NavLink[] = [
     // rors:nav
   ];
   ```

2. **O `rors g scaffold` acrescenta o link da lista do recurso acima da marca,** com o rótulo do título da página `Index` e a rota tipada, e o import de `@/generated/routes` na primeira vez:

   ```ts
   { label: "Products", href: routes.products.index() },
   ```

   O mesmo link não entra duas vezes, e um link novo vai depois dos anteriores.
3. **Sem a marca, o scaffold não mexe no `nav.ts`.** Tirar a marca é o jeito de desligar o menu gerado e escrever o seu. Sem o `nav.ts` (um projeto anterior a esta mudança), o scaffold segue sem ele.
4. **Os dois `AppLayout`, o do `rors new` e o do `rors g auth`, mostram o menu** num `<nav>`, só com algum link. A lista vazia começa sem o import das rotas, por causa do `noUnusedLocals` do `tsconfig.json`.
5. **Fora deste incremento:**
   - as permissões no cliente (`can(...)`), para esconder um link que a policy recusaria;
   - o link no menu pelo `rors g page` (chegou no [ADR 0317](0317-pagina-no-menu.md), com `--nav`) e pelo `rors g resource`, que não gera página.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O scaffold editar o `AppLayout.tsx` direto | O layout é o arquivo que o projeto mais personaliza; uma lista separada, com uma marca, é fácil de manter e de desligar |
| O menu montado no servidor, nas props compartilhadas | A lista de páginas é do frontend, e o `routes.ts` já dá a rota tipada |
| Ler as rotas `*.index` do `routes.ts` em tempo de execução | Todo `index` viraria link, inclusive os que o projeto não quer no menu |

## Consequências

- **Positivas:**
  - o recurso gerado aparece no menu, com a rota conferida pelo TypeScript.
- **Negativas:**
  - um projeto `fullstack` gerado antes desta mudança não ganha o menu: ele precisa criar o `nav.ts` e o `<nav>` no layout, e o `rors g auth` deixa o seu `AppLayout` como está, com o aviso de sempre.

## Verificação

- **Teste unitário** (`rors-cli/src/data/tests.rs`): `scaffold_adds_the_list_to_the_menu_once_and_only_with_the_mark` confere:
  - o `nav.ts` novo, sem o import das rotas;
  - dois scaffolds com um link cada, na ordem, acima da marca, e o import uma vez;
  - o mesmo link recusado na segunda vez;
  - o `nav.ts` sem a marca intocado, e o scaffold sem o `nav.ts`;
  - os dois layouts com o menu.
- **Num projeto gerado** (`rors new --preset fullstack`), `rors g scaffold Product name:string price:integer`, `rors g scaffold Order total:integer` e `rors g auth` deixaram em `web/src/layouts/nav.ts`:
  ```ts
  export const nav: NavLink[] = [
    { label: "Products", href: routes.products.index() },
    { label: "Orders", href: routes.orders.index() },
    // rors:nav
  ];
  ```
  O `rors g auth` trocou o `AppLayout` pelo que mostra o menu e quem está logado. Depois de `rors db migrate` e `rors contracts`, o `rors verify` passou, com o `tsc` da etapa `web`. Um projeto `fullstack` novo, com o menu vazio, também passou no `rors verify`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o scaffold sem mexer no `nav.ts`;
  - o link repetido;
  - o link gravado sem a marca;
  - o import repetido;
  - o link abaixo da marca.
