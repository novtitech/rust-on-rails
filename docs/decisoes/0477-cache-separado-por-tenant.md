# 0477. Cache separado por tenant (`cache.scope_by_tenant`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0462](0462-cache-em-memoria.md), [ADR 0463](0463-cache-no-banco.md)

## Contexto

A chave do cache valia para a aplicação inteira. Num app com `.tenant::<T>()`, o `fetch("painel", ..)` de uma action calculava o painel do primeiro tenant que chegasse e o servia aos outros até o prazo. O doc pedia que a pessoa pusesse o tenant na chave (`painel:tenant:7`). Esquecer isso uma vez vaza dados de um cliente para outro, e o teste com um tenant só não pega.

O resto do framework já segue o escopo da tarefa: os Records com `#[record(tenant = "..")]` filtram pelo tenant aberto pela camada `Tenant`, por um job ou por `with_tenant` (ADRs 0387, 0389 e 0390). O ADR 0463 deixou o tenant automático na chave para depois.

## Decisão

1. Com `cache.scope_by_tenant = true`, o padrão, `get`, `put`, `fetch` e `delete` leem o escopo de tenant da tarefa (`rors_core::tenant::current()`). Dentro de um escopo `One(id)`, a chave guardada é `tenant:<id>:<chave>`. Sem escopo, ou em `across_tenants`, a chave é a própria, a da aplicação.
2. O prefixo `tenant:` fica reservado: uma chave que começa com ele dá `RORS-CACHE-002`. Sem a reserva, a chave global `tenant:8:painel` seria a `painel` do tenant 8, e um código fora do escopo leria ou apagaria o valor de um tenant.
3. O limite de 250 bytes vale para a chave guardada, com o prefixo. Uma chave que só passa do limite com o prefixo dá `RORS-CACHE-002`, com o prefixo na mensagem.
4. O *single flight* (ADR 0464) usa a chave guardada: tenants diferentes não esperam um pelo outro.
5. `cache.scope_by_tenant = false` volta ao comportamento anterior: a chave é a mesma para todos os tenants, e o prefixo deixa de ser reservado. Serve para quem já põe o tenant na chave do seu jeito, ou para guardar de propósito um valor comum dentro do escopo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter a chave global e só documentar | Um esquecimento vaza dados entre clientes, e o teste com um tenant não mostra nada. O padrão precisa ser o seguro (docs/17). |
| Recusar o cache sem escopo num app com tenant | Valores comuns a todos (tabelas de referência, configurações) são uso legítimo, fora de qualquer escopo ou em `across_tenants`. |
| Um parâmetro `tenant` em cada chamada | Repete o que a tarefa já sabe, e esquecer o parâmetro volta ao vazamento. |
| Prefixo sem reserva | A chave global `tenant:8:x` seria a `x` do tenant 8: um código sem escopo leria e apagaria o valor do tenant. |
| Separar por tenant também o `max_entries` | Precisa de um contador por tenant, sem pedido concreto. Um tenant ainda pode encher o cache e tirar valores dos outros; isso fica para depois. |

## Consequências

- A mesma chave, dentro da camada `Tenant` ou de um job com tenant, guarda um valor por tenant, sem nada no código da action.
- Um app que guardava um valor comum dentro do escopo passa a ter uma cópia por tenant. O valor continua certo, só ocupa mais espaço. Para um valor comum, use `across_tenants` ou chame fora do escopo.
- Uma chave da aplicação que começava com `tenant:` passa a ser recusada. É uma mudança antes da 1.0, registrada no CHANGELOG. A saída é trocar o prefixo ou usar `cache.scope_by_tenant = false`.
- No `database`, as linhas de tenants diferentes ficam na mesma tabela, separadas pela chave. A purga e o `max_entries` continuam valendo para a tabela inteira.

## Fora deste incremento

- Limite de valores por tenant, para um tenant não tirar do cache os valores dos outros.
- Apagar todos os valores de um tenant de uma vez (quando ele sai ou troca de plano).
- O `cache.namespace` para aplicações que dividem o mesmo banco (ADR 0463).
