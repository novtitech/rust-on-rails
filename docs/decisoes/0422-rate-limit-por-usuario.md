# 0422. Chave `user` no limite de requisições

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0419](0419-rate-limit-por-tenant.md), [ADR 0151](0151-rate-limit-por-token.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/08](../08-sistema-web.md), [docs/09 §9.6](../09-seguranca.md)

## Contexto

A docs/08 lista o limite "por IP, usuário, token ou rota". O [ADR 0151](0151-rate-limit-por-token.md) deixou a chave por usuário autenticado planejada, porque o limitador roda antes da autenticação. O [ADR 0419](0419-rate-limit-por-tenant.md) resolveu o mesmo problema para o tenant: as regras com `tenant` são conferidas na camada `Tenant`, que roda por dentro da sessão.

O usuário de uma sessão de navegador já é conhecido na camada `Session`, que carrega a sessão antes do tenant e da action: é o `Session::subject`, gravado pelo `login`. Um usuário logado que troca de IP, ou abre muitas abas, gasta hoje só a cota de cada IP.

## Decisão

1. **`key = ["user"]`** numa regra de `[[security.rate_limit.rules]]` põe na chave o usuário da sessão (`Session::subject`). Ela combina com as outras partes, como `["user", "path"]`.
2. **O usuário entra só como hash** (os 16 primeiros bytes do SHA-256, como o `token`). O subject é escolhido pelo app e pode ser um e-mail.
3. **Três momentos de conferência**, cada regra num só:
   - as regras sem `user` e sem `tenant`, na camada do limitador, antes da sessão, como antes;
   - as regras com `user` e sem `tenant`, na camada `Session`, logo depois de carregar a sessão e conferir o CSRF;
   - as regras com `tenant` (com ou sem `user`), na camada `Tenant`, que lê o usuário da mesma sessão.

   A resposta é sempre `429 RORS-SEC-005` com `Retry-After` e `RateLimit-Policy`.
4. **Sem alguém logado, a regra não se aplica.** As requisições anônimas ficam com as regras por IP, como no tenant. Uma chave `-` comum deixaria um cliente esgotar a cota de todos.
5. **O token de API não é usuário de sessão.** Quem se autentica por `Authorization: Bearer` não tem `subject`: para essas rotas, a chave é `token` ([ADR 0151](0151-rate-limit-por-token.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o usuário do `Current<User>` | O extrator roda na action, depois de todas as camadas; o limite chegaria tarde demais, com o banco já consultado. |
| Resolver o usuário dos tokens de API no limitador | Acoplaria o `rors-web` ao armazenamento de tokens do app, o motivo que o ADR 0151 já recusou. |
| Pôr o subject em texto na chave | O subject pode ser um dado pessoal, e as tabelas do limitador ficam em memória. |

## Consequências

- A camada `Session` só recebe o limitador se alguma regra usar `user` sem `tenant`; os apps sem essas regras não pagam nada.
- O código das duas fases do ADR 0419 virou um só caminho, com o momento (`Phase`) e o que a requisição já sabe nele.
- Os testes do `hello` provam a cota por usuário, a independência entre usuários e a requisição anônima fora da regra.

## Fora deste incremento

- O usuário dos tokens de API, que a action resolve.
- As quotas por dia ou mês, que ficam com o `rors-billing` (docs/09 §9.6).
