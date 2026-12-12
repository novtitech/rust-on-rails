# 0381. `revoke_role` e permissões lidas sem cache

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0380](0380-generate-rbac.md), [ADR 0379](0379-permissoes-do-rbac.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O `rors g rbac` ([ADR 0380](0380-generate-rbac.md)) gera `create_role` e `assign_role`, mas não gera como tirar um papel de uma conta. Sem isso, a aplicação apaga linhas de `user_roles` à mão.

O docs/09 planejava carregar as permissões uma vez por sessão, com o cache invalidado por um evento `RolesChanged`. Esse cache tem um modo de falha perigoso: se o evento se perde, a permissão revogada continua valendo. O evento pode se perder por um processo que não o recebeu, por uma escrita fora da aplicação (SQL, outro serviço) ou por um bug. Isso é um "falha aberto", que a regra de segurança do projeto proíbe como padrão.

## Decisão

1. **`revoke_role(conta, papel, exec) -> Result<bool, DbError>`** entra no `accounts/rbac.rs` gerado e nas reexportações da fatia. Ela apaga a linha de `user_roles` e devolve `false` se a conta não tinha o papel, sem tratar isso como erro.
2. **Sem cache de permissões.** `permissions_of` continua indo ao banco a cada chamada, numa consulta só com subconsulta. Um papel tirado deixa de valer na próxima requisição, em todas as instâncias, venha a mudança de onde vier. A recomendação passa a ser ler as permissões uma vez por requisição.
3. O teste gerado `an_account_has_the_permissions_of_its_roles` passa a conferir a revogação. Depois do `revoke_role`, o `GET /permissions` da mesma sessão já devolve a lista vazia.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Cache na sessão invalidado pelo evento `RolesChanged` (docs/09) | Uma invalidação perdida mantém a permissão revogada: falha aberto. Mudanças feitas fora da aplicação não emitem o evento |
| Cache na sessão com um contador de versão no banco | Ainda custa uma consulta por requisição, para ler a versão. Economiza pouco em relação à consulta única de hoje e acrescenta uma tabela e uma regra que toda escrita precisa lembrar de seguir |
| Cache em memória com TTL curto | A revogação ainda leva até o TTL para valer e diverge entre instâncias |

## Consequências

- **Positivas:**
  - revogar é uma chamada;
  - a revogação vale de imediato, sem infraestrutura de eventos.
- **Negativas e riscos:** uma consulta por requisição que precisa de permissão. Ela tem índices em `user_roles(user_id, role_id)` e `role_permissions(role_id, permission)`. Se ela pesar, um cache só entra com a invalidação que falha fechado, num ADR próprio.
- **Migração e compatibilidade:** aditiva, só no template. Projetos que já rodaram o `rors g rbac` não recebem a função, porque o gerador não sobrescreve arquivos. A função pode ser copiada de um projeto novo.
- **Fora deste incremento:**
  - o escopo de tenant em `user_roles`;
  - tirar e acrescentar permissões de um papel existente (chegou no ADR 0382);
  - as telas de administração, no `rors-admin`;
  - os testes gerados com a matriz papel × ação.

## Verificação

- **Teste do gerador `rbac_needs_the_accounts_slice_and_adds_the_module_the_tables_and_the_test`** (`rors-cli`): confere a reexportação com `revoke_role`. Ele falha sem a mudança no gerador.
- **Projeto gerado:** `rors new --preset api`, `rors g auth`, `rors g rbac`, `rors db migrate`, `cargo test --test rbac` (1 passou) e `rors verify` (passou). O teste gerado confere:
  - a revogação devolvendo `true`;
  - o `GET /permissions` vazio na mesma sessão logo depois;
  - `permissions_of` sem a permissão;
  - a segunda revogação devolvendo `false`.
