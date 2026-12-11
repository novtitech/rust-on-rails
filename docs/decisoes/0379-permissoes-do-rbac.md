# 0379. `#[derive(Permission)]` e `Permissions<P>`: as permissões do RBAC como tipo

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0025](0025-policies-e-check-authz.md), [ADR 0373](0373-escopo-de-policy.md), [docs/09 §9.8](../09-seguranca.md#98-autorização-rbac-e-abac)

## Contexto

O docs/09 §9.8 planeja o RBAC como uma das fontes de atributos das policies. O `rors g rbac` gera as tabelas de papéis e permissões. Um enum de permissões, com `#[derive(Permission)]`, é a forma que o código usa para pedir uma delas (`user.can(Perm::OrdersRefund)`). As tabelas, o carregamento por sessão e o gerador dependem de uma peça que ainda não existe: o tipo da permissão e o conjunto das que alguém tem. Sem ela, cada aplicação compara textos soltos (`roles.contains("orders.refund")`). Um erro de digitação nesses textos nega ou concede em silêncio.

## Decisão

1. **O trait `rors::policy::Permission`**, no `rors-web`, sem banco, tem estes itens:
   - `ALL`, a lista das permissões;
   - `key(self) -> &'static str`, a chave estável;
   - `from_key(&str) -> Option<Self>`;
   - um `index` escondido, usado pelo conjunto.
2. **`#[derive(Permission)]`** implementa o trait num enum sem dados. Cada variante leva `#[perm("recurso.acao")]`, e a derive confere na compilação:
   - a chave é obrigatória. O nome da variante pode mudar, e a chave é o que fica gravado nos papéis;
   - o formato: dois ou mais trechos em snake_case minúsculo, separados por ponto, com até 100 bytes;
   - nenhuma chave se repete.
3. **`rors::policy::Permissions<P>`** é o conjunto de permissões de quem pede. Ele tem estes métodos:
   - `from_keys(chaves)` monta o conjunto a partir das chaves concedidas, lidas do banco ou da sessão. Uma chave que o enum não tem não concede nada e gera um aviso no log com alvo `rors.policy`: na dúvida, nega;
   - `can(p)` responde se a permissão foi concedida;
   - `require(p)` devolve a `Decision`, com a chave como motivo no log: `authorize!(perms.require(Perm::OrdersRefund))?;`. A resposta continua o `403` genérico (`RORS-SEC-021`), sem dizer qual permissão faltou;
   - `none()`, `grant`, `iter`, `Default` e `FromIterator` completam o conjunto.
4. **Os três entram em `rors::policy` e no `prelude`.** O trait e a derive usam o mesmo nome, como o `serde` faz com o `Serialize`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Chave padrão derivada do nome da variante | Renomear a variante mudaria o dado gravado e tiraria a permissão de quem a tinha, sem erro de compilação |
| Chave desconhecida como erro em `from_keys` | Uma permissão removida do código, ainda gravada num papel, derrubaria o login de todos com esse papel; ignorar e avisar nega só o que não existe mais |
| Um bitset de tamanho fixo (`u64`/`u128`) | Limitaria o número de permissões; o conjunto é montado uma vez por requisição, e um vetor de `bool` do tamanho do enum é barato |
| Começar pelo `rors g rbac`, com as tabelas | O gerador precisa de um tipo para gerar; este incremento é esse tipo, útil também com papéis vindos de outro lugar (um IdP, um token) |

## Consequências

- **Positivas:**
  - a permissão pedida no código é um valor do enum, conferido pelo compilador;
  - a chave gravada fica num lugar só;
  - a negação diz no log qual permissão faltou, e a resposta não diz.
- **Negativas e riscos:**
  - o conjunto ainda é montado pela aplicação: o carregamento dos papéis do banco, com cache por sessão, é planejado;
  - uma chave gravada com um erro de digitação só aparece como aviso no log.
- **Migração e compatibilidade:** aditiva (trait, derive e tipo novos em `rors::policy` e no `prelude`).
- **Fora deste incremento:**
  - o `rors g rbac` (as tabelas `roles`, `permissions`, `role_permissions` e `user_roles`, com escopo de tenant) (chegou no ADR 0380, sem a tabela `permissions` e sem o tenant);
  - o carregamento das permissões por sessão, com o cache invalidado por `RolesChanged` (descartado no ADR 0381: lidas a cada requisição);
  - os testes gerados com a matriz papel × ação.

## Verificação

- **Teste unitário `permissions_grant_only_the_known_keys_and_require_carries_the_key`** em `rors-web`:
  - só as chaves conhecidas concedem;
  - `iter` e o `Debug` saem na ordem do enum;
  - `require` nega com a chave como motivo, e o `authorize` devolve o erro.
- **Teste unitário `keys_are_required_checked_and_unique`** em `rors-macros`. A derive expande, e recusa:
  - a variante sem chave;
  - sete formatos inválidos e uma chave longa demais;
  - uma chave repetida e o atributo repetido;
  - a variante com dados, a struct, o enum vazio e o genérico.
- **Teste de ponta a ponta `the_action_requires_the_permission_and_an_unknown_key_grants_nothing`** em `examples/hello/tests/permissions.rs`. A action exige `orders.refund` com `authorize!`:
  - `204` com a permissão;
  - `403` (`RORS-SEC-021`) sem ela, com uma chave parecida e com uma chave desconhecida;
  - a resposta não cita a permissão.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - uma chave desconhecida concedendo tudo;
  - o `require` sem o motivo;
  - o formato da chave sem conferência;
  - a repetição sem conferência;
  - o `from_key` sem as chaves.
