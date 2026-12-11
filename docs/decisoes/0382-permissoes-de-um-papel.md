# 0382. `set_role_permissions`: trocar as permissões de um papel

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0381](0381-revogacao-de-papel-sem-cache.md), [ADR 0380](0380-generate-rbac.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O `rors g rbac` cria um papel com as permissões dele (`create_role`) e dá ou tira papéis das contas (`assign_role`, `revoke_role`, [ADR 0381](0381-revogacao-de-papel-sem-cache.md)). Não havia como mudar as permissões de um papel que já existe, a não ser apagando e recriando o papel, o que tira o papel de todas as contas.

## Decisão

1. **`set_role_permissions(papel, &[Perm], &mut tx)`** entra no `accounts/rbac.rs` gerado e nas reexportações da fatia.
   - A função troca o conjunto inteiro dentro da transação: apaga as linhas do papel em `role_permissions` e grava as da lista.
   - Uma permissão repetida na lista conta uma vez, porque a lista passa por um `Permissions<Perm>`; sem isso, a repetição bateria no índice único.
   - Como as permissões são lidas sem cache, a mudança vale para todas as contas com o papel na próxima requisição.
2. **A reexportação sai no formato do rustfmt.** Com a lista maior, a linha `pub use rbac::{..}` passou da largura do projeto gerado, e o `rors verify` falhava no `fmt`. O gerador grava a forma quebrada que o rustfmt produziria.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `grant_permission` e `revoke_permission` uma a uma | Quem edita um papel (seed, tela de administração) tem o conjunto final na mão; trocar o conjunto numa transação evita estados intermediários e leituras do que já existe |
| Calcular a diferença e apagar só o que saiu | Mais código gerado para economizar algumas escritas numa operação rara, de administração |
| Exigir a transação do chamador ou abrir uma própria | Exigir `&mut Tx`, como o `create_role`: apagar e regravar fora de uma transação deixaria o papel sem permissões por um instante |

## Consequências

- **Positivas:** um papel muda sem perder as contas ligadas a ele.
- **Negativas e riscos:** chamar com uma lista vazia tira todas as permissões do papel, como pedido. A função não confere quem chama: a action que a usar exige `Perm::RolesManage`.
- **Migração e compatibilidade:** aditiva, só no template. Projetos que já rodaram o gerador podem copiar a função de um projeto novo.
- **Fora deste incremento:**
  - o escopo de tenant em `user_roles`;
  - as telas de administração, no `rors-admin`;
  - os testes gerados com a matriz papel × ação.

## Verificação

- **Teste do gerador `rbac_needs_the_accounts_slice_and_adds_the_module_the_tables_and_the_test`** (`rors-cli`): confere a reexportação no formato do rustfmt, com `set_role_permissions`. Falha sem a mudança no gerador.
- **Projeto gerado:** `rors new --preset api`, `rors g auth`, `rors g rbac`, `rors db migrate`, `cargo test --test rbac` e `rors verify` passaram. O teste gerado confere:
  - o papel esvaziado tirando a permissão da conta na requisição seguinte;
  - a lista com a permissão repetida devolvendo-a uma vez.

  Sem o `delete_all` da função, o teste gerado falha.
