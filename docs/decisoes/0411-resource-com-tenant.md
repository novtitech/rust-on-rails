# 0411. `rors generate resource --tenant`: as actions JSON de uma organização

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0405](0405-model-com-tenant.md), [ADR 0404](0404-generate-tenant.md), [ADR 0387](0387-multi-tenant-por-linha.md), [docs/07](../07-cli.md)

## Contexto

O `rors g model --tenant` ([ADR 0405](0405-model-com-tenant.md)) cria o Record de uma organização, mas as actions ficavam com o app. O `resource` recusava o `--tenant`. As actions geradas por ele são públicas, e um Record com tenant chamado sem escopo dá `RORS-DB-044`, um `500`.

O tenant vem do `OrganizationTenant` do `rors g tenant` ([ADR 0404](0404-generate-tenant.md)). Ele só resolve a organização do subdomínio para um membro logado. Sem login ou sem subdomínio, a requisição não tem tenant.

## Decisão

1. **`rors g resource <Record> .. --tenant`** (e `tenant: true` no MCP) gera o Record do [ADR 0405](0405-model-com-tenant.md) e as cinco actions JSON numa organização.
2. **Cada action pede login** com `Current(_user): Current<User>`: sem login, `401`.
3. **Cada action chama `require_organization()?`** antes de tocar no Record. É uma função gerada uma vez por `actions.rs`: sem a organização no escopo, responde `404` "Nenhuma organização neste endereço.", em vez do `500` do `RORS-DB-044`.
4. **O resto é o filtro do Record com tenant** ([ADR 0387](0387-multi-tenant-por-linha.md)). Listar, ler, alterar e apagar só alcançam a organização do subdomínio: o id de outra é `404`, como um id que não existe. A inclusão grava a organização do escopo.
5. **O teste HTTP gerado** usa duas pessoas, cada uma dona de uma organização (`acme.localhost` e `globex.localhost`, debaixo do `app.url` dos testes). Ele confere:
   - o ciclo completo na própria organização;
   - que a outra organização não vê nem altera os registros;
   - que quem não é membro e o host sem subdomínio recebem `404`;
   - que sem login a resposta é `401`.
6. **O cabeçalho do `actions.rs` e o aviso da CLI dizem o que vale.** As rotas pedem login e a organização, e todo membro lê e altera; onde só alguns podem, o app chama `authorize!(..)`. Por isso o `rors check authz` continua avisando das escritas sem policy.
7. **O `scaffold` continua recusando o `--tenant`**: as páginas ainda não pedem o subdomínio.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só o login, sem `require_organization` | Com login e sem subdomínio, a action daria o `500` do `RORS-DB-044`. |
| Um extrator `InOrganization` no `rors g tenant` | Os projetos que já rodaram o `g tenant` não o teriam. A função gerada no `actions.rs` não depende de como a fatia `accounts` foi gerada. |
| Uma policy por papel na organização | Os papéis (dono, membro) ainda não existem nas memberships. Todo membro lê e altera, e o aviso diz isso. |

## Consequências

- O `render::actions` do gerador recebe o modo tenant. Sem ele, as actions geradas não mudam.
- O `rors verify` de um projeto com `auth`, `tenant` e dois `resource --tenant` na mesma fatia passa, com o aviso do `authz` das escritas sem policy.

## Fora deste incremento

- `--tenant` no `scaffold`, com as páginas no subdomínio.
- Papéis na organização e a policy gerada por papel.
