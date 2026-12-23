# 0419. Chave `tenant` no limite de requisições

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0013](0013-limite-de-requisicoes.md), [ADR 0151](0151-rate-limit-por-token.md), [ADR 0160](0160-rate-limit-por-parametro.md), [ADR 0389](0389-tenant-da-requisicao.md), [docs/08](../08-sistema-web.md), [docs/09 §9.6](../09-seguranca.md)

## Contexto

A docs/08 lista o limite "por IP, usuário, token ou rota", e o [ADR 0151](0151-rate-limit-por-token.md) deixou o tenant como chave planejada. Num app multi-tenant, um cliente grande que usa vários IPs, ou vários tokens, divide o servidor com os outros tenants, e nenhuma das chaves que existiam limitava o consumo do tenant inteiro.

O limitador roda numa camada de fora da pilha, antes da sessão. O tenant só é conhecido depois, na camada `Tenant` ([ADR 0389](0389-tenant-da-requisicao.md)), que roda por dentro da sessão porque o `ResolveTenant` do app pode ler o usuário logado.

## Decisão

1. **`key = ["tenant"]`** numa regra de `[[security.rate_limit.rules]]` põe na chave o id que o `ResolveTenant` do app resolveu. Ela combina com as outras partes, como `["tenant", "ip"]`.
2. **Duas fases, sem mudar a ordem das camadas.**
   - A camada do limitador confere as regras sem a parte `tenant`, como antes.
   - A camada `Tenant` confere as regras com a parte, logo depois da resolução e antes da action, com o mesmo GCRA, as mesmas tabelas e a mesma resposta `429 RORS-SEC-005` com `Retry-After` e `RateLimit-Policy`.
   - Uma requisição recusada na primeira fase não chega à segunda.
3. **Sem tenant, a regra não se aplica.** A página pública e o login não têm tenant. Juntar todas essas requisições numa chave `-` deixaria um cliente esgotar a cota de todos. Elas ficam com as regras por IP, como a `global`.
4. **Uma regra com `tenant` num app sem `.tenant::<T>()` impede o boot** (`RORS-SEC-004`, com o nome da regra). Ela nunca valeria, e a falha calada é o padrão inseguro que o framework evita.
5. **O id entra na chave em texto.** Ele é um número escolhido pelo app, não uma credencial, e não precisa de hash como o `token`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Mover o limitador para dentro da camada `Tenant` | O limite por IP precisa recusar antes de carregar a sessão do banco e antes de rodar o resolvedor, que também consulta o banco. |
| Resolver o tenant de novo na camada do limitador | Rodaria o resolvedor duas vezes, e antes da sessão o resolvedor não lê o usuário. |
| Chave `-` para as requisições sem tenant | Um só cliente esgotaria a cota de todas as páginas públicas. |
| `header:x-tenant` | Já existe, mas o valor vem do cliente, que pode trocá-lo a cada requisição. O tenant resolvido foi conferido pelo app. |

## Consequências

- A camada `Tenant` só recebe o limitador se alguma regra usar `tenant`; os apps sem essas regras não pagam nada.
- O `rors explain` e o painel continuam listando as regras que cobrem a rota, inclusive as com `tenant`.
- Os testes do `hello` provam a cota por tenant, a independência entre tenants, o tenant vindo da sessão, a requisição sem tenant fora da regra e o boot recusado sem resolvedor.

## Fora deste incremento

- A chave por usuário autenticado: o login é conferido na action, depois das duas fases (o usuário da sessão chegou no [ADR 0422](0422-rate-limit-por-usuario.md)).
- As quotas por dia ou mês, que ficam com o `rors-billing` (docs/09 §9.6).
