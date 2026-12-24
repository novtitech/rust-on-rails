# 0389. O tenant da requisição (`ResolveTenant` e `.tenant::<T>()`)

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0352](0352-ator-da-auditoria-pela-sessao.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/08 §8.2](../08-sistema-web.md#82-middleware)

## Contexto

O [ADR 0387](0387-multi-tenant-por-linha.md) criou o multi-tenant por linha. Com ele, um Record com `#[record(tenant = "..")]` só funciona dentro de `with_tenant(id, ..)`, mas o app precisava abrir esse escopo à mão em cada action.

A pilha padrão do docs/08 §8.2 planeja a camada `Tenant` (linha 13): resolver o tenant por subdomínio, cabeçalho ou usuário. Em todos os casos, achar o id depende do app, porque o subdomínio vira uma conta no banco dele.

## Decisão

1. **O app implementa `ResolveTenant`:**

   ```rust
   impl ResolveTenant for AccountTenant {
       async fn resolve(ctx: &Ctx, parts: &mut Parts) -> Result<Option<i64>> { .. }
   }
   ```

   A assinatura é a mesma do `Authenticated`. `.tenant::<AccountTenant>()` no builder liga o resolvedor.
2. **O resolvedor roda em toda requisição, dentro da camada de sessão,** depois de a sessão ser carregada e com o ator já definido:
   - `Ok(Some(id))`: a action roda em `with_tenant(id, ..)`;
   - `Ok(None)`: a action roda sem escopo. É o caso da página pública e do login, e ali um Record com tenant falha com `RORS-DB-044`;
   - `Err(e)`: `e` é a resposta, como um `404` para um subdomínio que não existe, e a action não roda.
3. **Sem `.tenant::<T>()`, nada muda:** nenhuma requisição tem escopo, e o custo é zero.
4. **O escopo passa para o `rors-core` (`rors_core::tenant`),** como o ator. A camada web abre o escopo sem depender da camada de dados. `rors::record::tenant` reexporta a mesma API (`with_tenant`, `across_tenants`, `current`, `TenantScope`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma camada Tower própria, depois da sessão | Custa uma alocação em toda requisição, também nos apps sem tenant, e passa do teto do `rors-bench` ([ADR 0062](0062-alocacoes-por-requisicao.md)). O `option_layer` logo acima do `CatchPanic` não fecha os tipos das respostas. Dentro da sessão o custo é zero sem tenant. |
| Resolver por configuração (`tenant.from = "subdomain"`) | O framework teria de saber como o subdomínio vira um id, ou seja, ler a tabela do app. O resolvedor deixa essa regra no app. Formas prontas podem vir depois, como resolvedores de exemplo gerados. |
| Tenant como extrator da action | Um extrator não envolve o futuro da action num escopo. Cada action teria de chamar `with_tenant`, que é o problema de partida. |
| Falhar quando o resolvedor dá `None` | Páginas sem tenant, como o login e a página de cadastro, são legítimas. A falha fechada continua no Record: sem escopo, `RORS-DB-044`. |

## Consequências

- O resolvedor roda em toda requisição. Se consultar o banco, uma por requisição, o app deve guardar o resultado em cache, por exemplo na sessão.
- O escopo cobre a action e o que ela aguarda. Tasks criadas com `tokio::spawn` e jobs ficam fora, e o job abre o escopo com `with_tenant`.

## Fora deste incremento

- O tenant gravado no job enfileirado e restaurado no worker (chegou no ADR 0390).
- Resolvedores prontos (subdomínio, cabeçalho) e o `rors generate tenant` (o subdomínio chegou no [ADR 0403](0403-tenant-pelo-subdominio.md), como `rors::tenant_subdomain`; o cabeçalho foi recusado lá, porque o cliente escolheria o tenant; o `rors generate tenant` chegou no [ADR 0404](0404-generate-tenant.md)).
- A checagem no `rors check` de Records com tenant num app sem `.tenant::<T>()` (chegou no ADR 0391, como `<app> check tenant`).
