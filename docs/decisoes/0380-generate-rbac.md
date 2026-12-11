# 0380. `rors generate rbac`: papéis e permissões no banco

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0379](0379-permissoes-do-rbac.md), [ADR 0014](0014-senhas-argon2id.md), [ADR 0073](0073-tokens-de-api.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O [ADR 0379](0379-permissoes-do-rbac.md) trouxe o enum das permissões (`#[derive(Permission)]`) e o conjunto `Permissions<P>`. Ainda faltava de onde vêm as chaves concedidas. O docs/09 §9.8 planeja o `rors g rbac` com as tabelas `roles`, `permissions`, `role_permissions` e `user_roles`, com escopo de tenant.

## Decisão

1. **`rors g rbac [--dry-run] [--json]`**, depois do `rors g auth`, gera na fatia `accounts`:
   - a migration `create_rbac` com três tabelas:
     - `roles`, com nome único;
     - `role_permissions`, com a chave da permissão e a combinação papel e chave única;
     - `user_roles`, com a combinação conta e papel única.

     Apagar a conta ou o papel apaga as linhas ligadas a eles (`ON DELETE CASCADE`);
   - `accounts/rbac.rs` com o enum `Perm`, começando por `roles.manage`, os Records, `create_role`, `assign_role` e `permissions_of(conta, &db)`. Esta última lê as chaves dos papéis da conta numa consulta só, com subconsulta, e monta o `Permissions<Perm>`;
   - `GET /permissions` (com login), que devolve as chaves da conta logada;
   - `tests/rbac.rs`.

   Também está na ferramenta MCP `generate` (`kind: "rbac"`) e na tabela de geradores do `AGENTS.md` dos projetos novos.
2. **Não há tabela `permissions`.** As permissões são o enum `Perm`, no código. O banco guarda a chave em `role_permissions.permission`. Uma chave que o enum não tem mais não concede nada (ADR 0379).
3. **O gerador não cria telas nem actions de escrita para os papéis.** Ele avisa para criá-los num seed ou numa action protegida por `Perm::RolesManage`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A tabela `permissions` do docs/09 | Duplicaria o enum: uma permissão no banco que o código não verifica não protege nada, e uma no código sem linha no banco quebraria a chave estrangeira. O enum é a fonte da verdade, e a chave basta |
| Gerar actions de administração dos papéis | Quem pode dar papéis é a decisão mais sensível do RBAC; gerar essa tela sem a regra da aplicação (quem é o primeiro administrador, auditoria) convida a uma escalada de privilégio. Fica para quando houver o `rors-admin` |
| Ler as permissões com duas consultas (papéis, depois chaves) | A subconsulta (`in_query`) faz o mesmo numa ida ao banco |
| Escopo de tenant já nesta versão | Ainda não há tenants no framework; a coluna viria sem regra para preenchê-la |

## Consequências

- **Positivas:** um projeto com login passa a ter papéis com um comando, e a permissão exigida no código é a mesma que está gravada.
- **Negativas e riscos:**
  - `permissions_of` vai ao banco a cada chamada (mantido sem cache pelo ADR 0381);
  - sem tela, criar o primeiro administrador fica a cargo da aplicação.
- **Migração e compatibilidade:** aditiva; um gerador novo, que recusa rodar duas vezes e não sobrescreve arquivos.
- **Fora deste incremento:**
  - o cache das permissões por sessão (descartado no ADR 0381, que trouxe o `revoke_role`);
  - o escopo de tenant em `user_roles`;
  - as telas e actions de administração, no `rors-admin`;
  - os testes gerados com a matriz papel × ação.

## Verificação

- **Teste do gerador `rbac_needs_the_accounts_slice_and_adds_the_module_the_tables_and_the_test`** (`rors-cli`). Ele confere:
  - a recusa sem o `auth` e a recusa da segunda execução;
  - o `mod rbac;` e as reexportações;
  - o `Perm` com a derive e a consulta única;
  - os índices únicos e o `CASCADE` da migration;
  - o teste sem o marcador `__CRATE__`.
- **Projeto gerado:** `rors new --preset api`, `rors g auth`, `rors g rbac`, `rors db migrate`, `cargo test` e `rors verify`. O teste gerado `an_account_has_the_permissions_of_its_roles` confere:
  - a permissão vinda do papel e a negação sem papel;
  - o `GET /permissions` da conta com papel, da conta sem papel e sem login (`401`);
  - a recusa de dar o mesmo papel duas vezes.

  A primeira rodada pegou um erro do template: o `rbac.rs` gerado não importava `Db`, `DbError`, `Tx` e `Executor` de `rors::record` e não compilava. Com a correção, o projeto gerado do zero passou.
