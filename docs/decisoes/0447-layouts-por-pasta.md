# 0447. Layouts por pasta de páginas

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0021](0021-rors-react-no-projeto.md), [ADR 0260](0260-props-compartilhadas.md), [ADR 0316](0316-menu-de-navegacao-do-scaffold.md), [ADR 0354](0354-orcamento-de-javascript-por-pagina.md)

## Contexto

O projeto `fullstack` tinha um layout global persistente, o `web/src/layouts/AppLayout.tsx`, e a página podia trocá-lo pelo seu (`Pagina.layout`). Faltava o que o Next.js chama de layout aninhado: uma moldura para uma área inteira, como admin, conta ou checkout, sem repetir nada em cada página. No Rails, o equivalente é o `layout "admin"` do controller.

Dois cuidados vêm da experiência desses frameworks:

- **Checar acesso no layout é uma armadilha.** No Next.js, o layout não roda de novo a cada navegação, e uma checagem de login nele pode simplesmente não acontecer.
- **A proteção não pode depender de uma camada que dá para pular.** Foi o caso da CVE-2025-29927 do Next.js: um cabeçalho interno vindo de fora pulava o middleware de autenticação.

No RoRs, quem decide o acesso é a action no servidor: o extrator `Current<User>`, a policy e o `authorize!`. O layout deve continuar sendo só visual.

## Decisão

1. **`web/src/pages/<pasta>/layout.tsx` é o layout da pasta.** Ele envolve as páginas da pasta e das subpastas, de fora para dentro, dentro do `AppLayout`:
   - a página `admin/reports/Index` fica em `AppLayout > admin/layout > admin/reports/layout > página`;
   - uma pasta sem `layout.tsx` não acrescenta nada;
   - uma página com `layout` próprio continua com o dela, como antes.
2. **O boot do projeto novo passa os layouts ao `createBridgeApp`** (`web/src/main.tsx`):
   - `layouts: import.meta.glob("./pages/**/layout.tsx", { eager: true })`;
   - `pages` deixa os `layout.tsx` de fora, para nenhum layout virar página.
3. **A cadeia é montada por funções puras, sem dependências**, em `web/src/rors/layouts.ts` (`layoutKeys` e `layoutChain`, exportadas pelo `@rors/react`).
   - O `createBridgeApp` compõe a cadeia numa função de layout. O Inertia a mantém montada enquanto a cadeia não muda, então a moldura da pasta não remonta entre as navegações dentro dela.
4. **Os layouts são importados de uma vez** (`eager`): entram no pacote inicial e não viram pedaços separados. Assim, o orçamento de JavaScript por página ([ADR 0354](0354-orcamento-de-javascript-por-pagina.md)) continua medindo páginas, e a moldura aparece sem espera. A documentação recomenda layouts leves; o que for pesado, carregue sob demanda dentro deles.
5. **`rors generate layout <pasta>`** cria o `layout.tsx` com o nome do componente (`admin/reports` vira `AdminReportsLayout`).
   - A pasta aceita de 1 a 8 partes em minúsculas ASCII, dígitos, `_` e `-`; `..`, partes vazias e maiúsculas são recusadas.
   - O gerador nunca sobrescreve. Ele recusa projetos sem `web/` e, num projeto de antes deste ADR, cria o arquivo e avisa o que falta no `main.tsx`.
6. **O acesso continua na action, e isso fica escrito onde agentes e pessoas leem:**
   - no comentário do layout gerado;
   - no `layouts.ts`;
   - no bloco do `web/AGENTS.md`, que lista os layouts à parte das páginas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Layout declarado na action, no servidor (`Page::new(..).layout("admin")`) | Mistura a moldura visual com a rota. A pasta já agrupa as páginas de uma área, e o Next.js mostrou que a convenção por pasta é a mais fácil de achar. |
| Layout carregado sob demanda, um pedaço por pasta | Um pedaço a mais por pasta, com espera na primeira página da área, e o orçamento por página passaria a contar layouts como páginas. Fica para quando um caso real pedir. |
| Checar login ou papel no layout | O layout não é uma fronteira de segurança: roda no navegador do usuário e não roda de novo a cada navegação. A action já não envia a página sem autorização. |
| Middleware por pasta ou por fatia junto com os layouts | O middleware do docs/08 fica para depois, por decisão do mantenedor. Os layouts não dependem dele. |

## Consequências

- Uma área nova ganha sua moldura com `rors generate layout admin`, e as páginas que o `scaffold` e o `generate page` criam nessa pasta já a usam.
- Projetos criados antes deste ADR continuam funcionando sem mudança. Para usar layouts por pasta, eles atualizam o `main.tsx` e trazem o `layouts.ts` e o `app.tsx`, que são código do projeto ([ADR 0021](0021-rors-react-no-projeto.md)). O gerador avisa disso.
- Testes:
  - os testes do `rors-cli` cobrem o gerador (nome, pasta inválida, arquivo existente, projeto sem `web/`, aviso do boot antigo), o boot novo e a listagem no `web/AGENTS.md`;
  - o e2e roda o `npm run build` de um projeto com layout, confere no manifest do Vite que o layout não virou página, e testa a `layoutChain` do projeto gerado com o `node --test`.

## Fora deste incremento

- Props de layout por fatia, o equivalente ao `SharedProps` só para as páginas de uma área.
- Middleware por fatia e por action (docs/08).
- A opção de layout no `generate scaffold` e na ferramenta `generate` do MCP.
- Layouts carregados sob demanda.
