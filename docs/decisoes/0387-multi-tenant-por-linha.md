# 0387. Multi-tenant por linha (`#[record(tenant = "..")]`)

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0006](0006-associacoes.md), [ADR 0352](0352-ator-da-auditoria-pela-sessao.md), [docs/04 §4.10](../04-camada-de-dados.md#410-transações-multi-banco-e-multi-tenant)

## Contexto

O docs/04 §4.10 planeja três formas de multi-tenant: por linha, por schema e por banco. A por linha é a mais comum em SaaS: as tabelas têm uma coluna (`account_id`) e toda consulta precisa filtrar por ela.

Esquecer o filtro numa consulta vaza dados de um cliente para outro. Esse é o erro de autorização mais caro de um SaaS (OWASP A01). Fazer o filtro à mão em cada consulta é exatamente o que o framework deveria evitar.

## Decisão

1. **`#[record(tenant = "account_id")]`** declara a coluna do tenant. Ela precisa ser um campo do Record que vira `i64` (`AccountId` ou `i64`) e não pode ser o `id`; senão a compilação falha com uma mensagem que diz como corrigir.
2. **O escopo vem de `rors::record::tenant::with_tenant(id, futuro)`**, um valor *task-local* como o ator da requisição ([ADR 0352](0352-ator-da-auditoria-pela-sessao.md)). O escopo interno vence o externo. `tenant::across_tenants(futuro)` atravessa os tenants de forma explícita, para jobs de manutenção e relatórios globais.
3. **Sem escopo, erro em vez de dados:** toda leitura e escrita de um Record com tenant fora de um escopo devolve `RORS-DB-044` (`DbError::TenantMissing`). A falha é fechada: esquecer o `with_tenant` não devolve as linhas de todos os tenants.
4. **Dentro do escopo, o filtro é automático** em tudo o que passa pelo `QueryOf`:
   - os métodos gerados (`find`, `all`, `page`, `count`, `exists`, `update`, `delete`, `restore`);
   - o query builder, inclusive `update_all`, `delete_all`, agregações e projeções;
   - o outro lado de `join`, `join_load`, `with`, da navegação e dos filtros por associação (`has`, `exists`).

   O id de outro tenant é `404`, como um id que não existe. Um alvo de associação de outro tenant conta como ausente.
5. **Escritas levam o tenant do escopo:**
   - `create` e `insert_all` preenchem a coluna quando o changeset não a traz;
   - um changeset que traz outro tenant é `RORS-DB-045` (`DbError::TenantMismatch`), assim como um `update_all` que muda a coluna para outro tenant ou soma a ela;
   - no `upsert`, o `DO UPDATE` só altera a linha do mesmo tenant. A chave única que é de outro tenant dá `RORS-DB-045` e não toca a linha.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tenant no `Ctx` e passado a cada consulta | Toda chamada mudaria de assinatura e o código que só recebe `&Db` (jobs, serviços) ficaria sem filtro. O *task-local* segue a requisição sem mudar as APIs, como o ator. |
| Sem escopo, sem filtro (ver tudo) | Falha aberta: o esquecimento vira vazamento. |
| Row-level security do PostgreSQL | Só PostgreSQL, e depende de configurar papel e sessão no banco. A forma por linha precisa funcionar também no SQLite. Fica possível como camada extra. |
| Conferir o tenant só na resposta (pós-filtro) | Paginação e contagem ficariam erradas, e as escritas em massa alcançariam outros tenants. |

## Consequências

- Um Record com tenant chamado fora de um escopo passa a falhar. Quem adota o atributo precisa envolver as actions (ou o middleware do app) em `with_tenant`.
- O filtro aparece no SQL de toda consulta. A coluna do tenant deve ter índice, de preferência composto com as chaves de busca.
- `RORS-DB-044` e `RORS-DB-045` entram no catálogo de erros.

## Fora deste incremento

- Middleware que resolve o tenant da requisição (subdomínio, cabeçalho ou usuário da sessão) (chegou no ADR 0389) e a checagem no `rors check` (chegou no ADR 0391, como `<app> check tenant`).
- SQL bruto (`sql!`): não é filtrado, porque o framework não reescreve SQL escrito à mão.
- Na `many_to_many`, `link`, `unlink` e a leitura dos vínculos não filtram a tabela de junção. Os alvos são filtrados. (`link` e `unlink` conferem os dois lados no escopo: chegou no ADR 0407.)
- Multi-tenant por schema e por banco.
