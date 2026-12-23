# 0403. `rors::tenant_subdomain`: o tenant pelo subdomínio de `app.url`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0024](0024-redefinicao-de-senha.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O tenant da requisição vem do `ResolveTenant` do app ([ADR 0389](0389-tenant-da-requisicao.md)). O caso mais comum é o subdomínio (`acme.loja.com`). O exemplo da documentação fazia `host.split('.').next()`, que erra de vários jeitos:

- o domínio sem subdomínio (`loja.com`) virava o tenant `loja`;
- qualquer host apontado para o servidor (`acme.outra.com`) virava o tenant `acme`;
- `a.b.loja.com` virava `a`;
- a porta e as maiúsculas mudavam o slug.

Cada app reescreveria essa leitura, e um agente copiaria o exemplo.

## Decisão

1. **`rors::tenant_subdomain(ctx, parts) -> Result<Option<String>, AppError>`** devolve o rótulo único antes do domínio de `app.url`. Com `app.url = "https://loja.com"`:
   - `acme.loja.com` é `Some("acme")`;
   - `loja.com`, `acme.outra.com`, `loja.com.acme.com` e `a.b.loja.com` são `None`.

   A função é chamada dentro do `ResolveTenant`. O app troca o slug pelo id no banco e decide o que fazer com um slug que não existe (em geral, `404`).
2. **O rótulo é um rótulo DNS:** de 1 a 63 caracteres, letras ASCII minúsculas, dígitos e `-`, sem `-` nas pontas. As maiúsculas viram minúsculas. A porta e o ponto final do host são ignorados. Um domínio internacional chega como `xn--…` e passa.
3. **O host vem do `Host` ou, no HTTP/2, da `:authority`.** O `X-Forwarded-Host` nunca é lido, porque o cliente o escolhe. O `rors-proxy` repassa o `Host` original.
4. **O domínio vem de `app.url`, a chave que já diz o endereço público** ([ADR 0024](0024-redefinicao-de-senha.md)), e não de uma chave nova. Com `app.url` vazia ou com um IP como host, a função devolve `500` com `RORS-WEB-013`, cuja mensagem diz como definir a chave. Em desenvolvimento, `app.url = "http://localhost:3000"` aceita `acme.localhost:3000`, que os navegadores resolvem para a própria máquina.
5. **Não há resolvedor pronto por cabeçalho.** Um `X-Tenant-Id` aceito como veio deixaria o cliente escolher o tenant. Quem usa um cabeçalho (uma API entre serviços, por exemplo) o lê no próprio `ResolveTenant` e confere a credencial.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um `ResolveTenant` pronto, configurado por chave (`tenant.from = "subdomain"`) | Trocar o slug pelo id exige uma consulta ao Record do app, que o framework não conhece. Uma função que o app chama no próprio resolvedor resolve a parte difícil sem esconder a consulta. |
| Uma chave nova `tenant.domain` | Repetiria `app.url`, e as duas poderiam divergir entre os ambientes. |
| Ler o `X-Forwarded-Host` atrás de proxy | O cabeçalho vem do cliente quando não há proxy, e um host forjado escolheria o tenant. |
| Devolver `None` com `app.url` vazia | Toda requisição ficaria sem tenant, e o erro apareceria longe da causa, como `RORS-DB-044` num Record. |

## Consequências

- Uma função nova na raiz da fachada (`rors::tenant_subdomain`) e o código `RORS-WEB-013`.
- O subdomínio diz só qual tenant a requisição pede. Conferir que o usuário logado pertence a ele continua com o app, no resolvedor ou na policy, e a documentação diz isso.
- Um cookie de sessão com `Domain=.loja.com` vale em todos os subdomínios. O cookie padrão (`__Host-`) fica preso ao host e não tem esse risco.

## Fora deste incremento

- O `rors generate tenant`, com a tabela de contas, o vínculo com o usuário e o resolvedor gerado (chegou no [ADR 0404](0404-generate-tenant.md)).
