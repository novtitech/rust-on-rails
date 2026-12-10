# 0021. `@rors/react` como código no projeto (M4.10)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/05 §5.2 e §5.7](../05-frontend.md), [ADR 0015](0015-bridge-servidor.md), [ADR 0017](0017-frontend-no-rors-new.md), [ADR 0018](0018-sessoes-e-token-csrf.md)

## Contexto

O docs/05 descreve o `@rors/react` como a camada do RoRs sobre o `@inertiajs/react`, com `createBridgeApp`, `Link`, `useForm` com erros tipados e outros recursos. O ADR 0017 deixou o pacote para depois, e o `web/` gerado usava o `@inertiajs/react` direto.

Dois problemas pediam essa camada:

- **Validação:** os erros do servidor chegam em `422 application/problem+json` (ADR 0015). O `useForm` do Inertia espera erros vindos de um redirecionamento com sessão, então não mostra esse formato.
- **Inicialização:** o boot com o nonce da CSP era código repetido em todo projeto.

Publicar um pacote npm exige conta, versionamento e uma etapa de release, coisas que o framework ainda não tem.

## Decisão

1. **O código fica no projeto.** O `rors new` (preset `fullstack`) grava `web/src/rors/` (`index.ts`, `app.tsx`, `form.ts`, `http.ts`), no estilo do shadcn/ui: o código é do projeto e pode ser mudado.
2. **Alias `@rors/react`** no `tsconfig.json` (`paths`) e no `vite.config.ts` (`resolve.alias`), junto com `@/*` para `src/*`. As páginas importam de `@rors/react`. Quando houver pacote publicado, basta trocar o alias pela dependência, sem mexer nas páginas.
3. **API:**

   | Item | O que faz |
   |------|-----------|
   | `createBridgeApp({ pages, layout?, progress? })` | Inicia o Inertia com as páginas de `import.meta.glob`, um layout persistente opcional, a barra de progresso (padrão: depois de 250 ms) e o nonce da CSP lido de `meta[property=csp-nonce]` |
   | `useForm(route, inicial)` | Detalhado abaixo |
   | `csrfToken()` | Lê o token do cookie |
   | `Route` | O tipo `{ url, method }` das funções de `@/generated/routes` |
   | `Head`, `Link`, `router`, `usePage` | Reexportados do `@inertiajs/react` |

   O `useForm(route, inicial)`:
   - envia `data` como JSON, com o token do cookie `XSRF-TOKEN` no cabeçalho `X-XSRF-TOKEN` (ADR 0018);
   - põe os erros por campo do `422` em `errors.<campo>`, e o `detail` de outros erros em `errors._form`;
   - tem `processing`, `isDirty`, `reset` e `submit({ visit, onSuccess })`, que pode navegar depois do sucesso.
4. **Fora deste incremento:**
   - `<Deferred>` (chegou no ADR 0266), props compartilhadas (`useShared`, chegou no ADR 0260), atualização otimista, upload com progresso, `can(...)`, `useChannel` e I18n. Dependem de recursos do servidor que ainda não existem;
   - o pacote publicado no npm.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Publicar `@rors/react` no npm agora | Exige release, versionamento e conta npm; o alias permite trocar depois sem mudar as páginas |
| Usar o `useForm` do Inertia com erros na sessão (redirecionamento) | Mudaria o contrato de erros do framework (problem+json) só para o navegador. As actions JSON continuam servindo a API e as páginas |
| Pacote local (`file:`) com `npm install` | Uma pasta fora de `web/` e um `npm install` a mais. O alias não precisa de nada |
| `fetch` com axios | O axios vem com o Inertia, mas acoplar-se a uma dependência transitiva é frágil; o `fetch` lê o cookie em poucas linhas |

## Consequências

- **Positivas:**
  - formulários com os erros do servidor campo a campo, sem código repetido;
  - o boot com o nonce fica num lugar só;
  - as páginas já usam o nome final do pacote.
- **Negativas e riscos:**
  - o código copiado não recebe as correções feitas no template; projetos antigos precisam copiar a versão nova à mão;
  - o `useForm` não foi testado num navegador automatizado. O `rors verify` confere os tipos (`typecheck`), e o build do Vite confere o alias.
- **Migração e compatibilidade:** só projetos novos recebem `web/src/rors/`. Em projetos já criados com o M4.6, nada muda até que se copie a pasta e os aliases.
