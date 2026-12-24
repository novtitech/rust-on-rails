# 0405. `rors generate model --tenant`: o Record de uma organização

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0404](0404-generate-tenant.md), [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0393](0393-indice-do-tenant-no-db-lint.md), [ADR 0395](0395-indice-unico-por-tenant.md), [ADR 0007](0007-geradores-de-dados.md), [docs/07](../07-cli.md)

## Contexto

Depois do `rors generate tenant` ([ADR 0404](0404-generate-tenant.md)), cada Record de uma organização precisa de quatro coisas:
- a coluna `organization_id`, com a chave estrangeira e o índice;
- o atributo `#[record(tenant = "organization_id")]`;
- os índices únicos com a organização ([ADR 0395](0395-indice-unico-por-tenant.md));
- um teste que grave dentro do tenant.

O `rors g model` gerava o Record sem nada disso. O teste de persistência gerado gravava fora de qualquer escopo de tenant. Acrescentar o atributo depois fazia esse teste falhar com `RORS-DB-044`, e o `db lint` apontava o índice único entre organizações.

## Decisão

1. **`rors g model <Record> [campos…] --tenant`** (e `tenant: true` na ferramenta MCP `generate`, só com `kind: "model"`) gera:
   - **na migration:**
     - `t.references("organization_id", "organizations").on_delete(OnDelete::Cascade)` como primeira coluna, com `m.add_index(tabela, &["organization_id"])`;
     - cada campo `:uniq` como `m.add_unique_index(tabela, &["organization_id", campo])`, único dentro de cada organização;
   - **no Record:**
     - `#[record(.., tenant = "organization_id", belongs_to(Organization))]` e o campo `organization_id: OrganizationId`;
     - o changeset sem esse campo, porque o `create` o preenche com o tenant do escopo ([ADR 0387](0387-multi-tenant-por-linha.md)), e um tenant vindo do cliente seria `RORS-DB-045`;
   - **no teste** (`tests/<tabela>.rs`):
     - a gravação e a leitura dentro de `with_tenant` de uma organização;
     - outra organização conta zero linhas;
     - sem escopo, a contagem é erro.
2. **O `--tenant` exige o `rors generate tenant`**, conferido pela fatia `accounts`. Também recusa um campo cuja coluna seja `organization_id`. Nos dois casos, nada é gravado.
3. **Só no `model`, por enquanto.** As actions do `resource` e do `scaffold` precisariam do subdomínio e do login nos testes HTTP gerados. Com `--tenant`, os dois recusam e dizem para gerar o Record com o `model`.
4. **O `rors g tenant` passa a exportar `NewOrganization`**, que o teste gerado usa para criar as organizações sem conta.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `organization:references` como campo comum | O changeset traria `organization_id`, o cliente escolheria a organização, e faltaria o atributo do tenant. |
| `--tenant <coluna>` com o nome da coluna | O `rors g tenant` fixa `organizations` e `OrganizationTenant`. Uma coluna diferente exigiria outro resolvedor, que esse gerador não cria. |
| Acrescentar `--tenant` ao `resource` e ao `scaffold` já | Os testes HTTP gerados precisariam do host da organização e de uma conta membro. Fica para um incremento próprio. |

## Consequências

- Um Record de organização sai pronto em um comando, e o `rors verify` passa sem edição: a etapa `tenant` e o `db lint` com as regras dos ADRs [0393](0393-indice-do-tenant-no-db-lint.md) e [0395](0395-indice-unico-por-tenant.md) ficam verdes.
- O `DataOpts` dos geradores ganha `tenant`. É interno ao `rors-cli`.

## Fora deste incremento

- `--tenant` no `resource` (chegou no ADR 0411) e no `scaffold`.
