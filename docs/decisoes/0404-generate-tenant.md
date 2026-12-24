# 0404. `rors generate tenant`: organizações, membros e o tenant pelo subdomínio

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0403](0403-tenant-pelo-subdominio.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0380](0380-generate-rbac.md), [docs/07](../07-cli.md)

## Contexto

As peças do multi-tenant por linha existem:
- o Record com `#[record(tenant = "..")]` ([ADR 0387](0387-multi-tenant-por-linha.md));
- o `ResolveTenant` ligado com `.tenant::<T>()` ([ADR 0389](0389-tenant-da-requisicao.md));
- o tenant nos jobs ([ADR 0390](0390-tenant-nos-jobs.md));
- o subdomínio lido com segurança por `rors::tenant_subdomain` ([ADR 0403](0403-tenant-pelo-subdominio.md)).

Faltava juntar tudo num app: a tabela dos tenants, quem pertence a cada um e o resolvedor que confere isso. Escrito à mão, o resolvedor tende a esquecer a conferência de membro e a deixar qualquer conta logada entrar em qualquer subdomínio. Um agente que escreve isso do zero erra do mesmo jeito.

## Decisão

1. **`rors g tenant [--dry-run] [--json]`**, depois do `rors g auth`, gera na fatia `accounts`:
   - a migration `create_organizations`:
     - `organizations` com `name` e `slug` (até 63 caracteres, único);
     - `memberships` com a combinação conta e organização única e `ON DELETE CASCADE` a partir das duas;
     - `rors::jobs::add_job_tenant(m)`, quando a fila existe e ainda não tem a coluna;
   - `accounts/organizations.rs`:
     - os Records `Organization` e `Membership`;
     - `create_organization(nome, slug, dono, &mut tx)`, que cria a organização com o dono como membro;
     - `add_member` e `remove_member`;
     - o resolvedor `OrganizationTenant`;
     - `GET /organization`, com login, que devolve a organização da requisição;
   - `.tenant::<features::accounts::OrganizationTenant>()` no `App::builder()`, depois de `.database()`;
   - `tests/organizations.rs`.

   Também está na ferramenta MCP `generate` (`kind: "tenant"`) e na tabela de geradores do `AGENTS.md` dos projetos novos.
2. **O resolvedor nega por padrão:**
   - Sem subdomínio, ou sem login, a requisição não tem tenant. O login e as páginas públicas funcionam, e um Record com tenant falha (`RORS-DB-044`) em vez de vazar.
   - Com login, só um membro da organização do subdomínio entra no tenant.
   - O subdomínio que não existe e a organização de que a conta não é membro recebem o mesmo `404` ("Organização não encontrada."), sem revelar quais organizações existem.
   - O usuário vem de `MaybeCurrent<User>`, que a action reaproveita (uma leitura por requisição).
3. **O slug é validado como o subdomínio que o `tenant_subdomain` aceita:** de 1 a 63 letras minúsculas, dígitos e `-`, sem `-` nas pontas. Fora disso, ou repetido, é `422`.
4. **O gerador recusa sem mudar nada:**
   - sem a fatia `accounts` do `rors g auth`;
   - com `mod organizations;` já na fatia;
   - com `tests/organizations.rs` existente;
   - com um `.tenant::<..>()` já ligado, porque o app tem um resolvedor só.
5. **O gerador não marca nenhum Record com tenant nem cria telas.** Ele avisa para marcar os Records de cada organização com `#[record(tenant = "organization_id")]` e para criar organizações e membros num seed ou numa action com login.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| O tenant pelo usuário (uma organização por conta, sem subdomínio) | Não cobre a conta em várias organizações, o caso comum de um SaaS. Com o subdomínio, a mesma conta troca de organização trocando de endereço. |
| Papéis por organização (dono, membro) já na `memberships` | O `rors g rbac` cuida dos papéis. Juntar os dois agora fixaria um modelo de permissões antes de haver uso. |
| `403` para quem não é membro | Revelaria que a organização existe. O mesmo `404` do subdomínio desconhecido não revela. |
| Gravar o tenant escolhido na sessão | A sessão de um subdomínio valeria em outro com um cookie de domínio, e trocar de organização ficaria escondido do endereço. O cookie padrão (`__Host-`) fica preso ao host. |

## Consequências

- O app gerado tem multi-tenant pronto em um comando, com o subdomínio, o vínculo conferido e os jobs no tenant.
- O login vale no subdomínio em que foi feito, porque o cookie `__Host-` fica preso ao host. Entrar em outra organização pede um login nela.
- Em produção, o app precisa de `RORS__APP__URL` com o domínio e de um DNS curinga (`*.loja.com`). O gerador avisa disso.

## Fora deste incremento

- Telas de organizações e convites por e-mail.
- `rors g model --tenant`, para criar o Record já com a coluna e o atributo (chegou no [ADR 0405](0405-model-com-tenant.md)).
