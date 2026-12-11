# 0386. Tokens de API restritos a actions

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0073](0073-tokens-de-api.md), [ADR 0189](0189-escopos-dos-tokens-de-api.md), [ADR 0208](0208-escopos-por-recurso.md), [docs/09 §9.7](../09-seguranca.md#97-autenticação-sessões-jwt-oauth2-e-openid-connect)

## Contexto

Um token de API tem um escopo, `read` ou `write` ([ADR 0189](0189-escopos-dos-tokens-de-api.md)), e pode ficar restrito a recursos ([ADR 0208](0208-escopos-por-recurso.md)). Um token `write` sobre `products` ainda cria, altera e apaga. Uma integração que só precisa criar pedidos, ou um relatório que só lista, recebe mais poder do que usa. O docs/09 e o docs/07 planejam escopos por action.

O [ADR 0208](0208-escopos-por-recurso.md) recusou essa granularidade como alternativa, por três motivos. Este ADR revê a recusa:
- **"Quase ninguém pede":** por isso a restrição é opcional e o padrão continua sendo todas as actions. Quem não usa não paga nada além de uma coluna nula.
- **"Nomes que mudam com o código":** o nome da rota já é contrato com os helpers de URL e aparece no `rors routes`. A consequência está registrada abaixo.
- **"Listas longas":** a lista é limitada a 50 nomes. O recurso com `read`/`write` continua sendo o caminho do caso comum.

## Decisão

1. **`POST /api_tokens` aceita `"actions": ["api.v1.products.index", ..]`**, com os nomes de rota que o token alcança. Sem o campo, ele alcança todas, como antes.
   - Cada nome tem dois ou mais segmentos de minúsculas, dígitos e `_`, separados por ponto, com até 100 caracteres.
   - Vão até 50 nomes por token, sem repetição e em ordem.
   - Outra forma é `422` no campo `actions` (`RORS-VAL-001`).

   A lista fica na coluna `actions` (texto, nula), separada por vírgula, que não é aceita nos nomes. Ela aparece como lista no JSON do token.
2. **`ApiAccess::action("api.v1.products.index")`** declara o nome da rota da action:

   ```rust
   current_api_user(&ctx, &session, token.as_ref(), ApiScope::Read.on("products").action("api.v1.products.index"))
   ```

   O `current_api_user` confere o escopo, depois o recurso e depois a action, cada um com `403` e uma mensagem que diz como corrigir. O token restrito a actions não passa numa action que não declara o nome: falha fechada, como o recurso.
3. **O `rors g api` declara o nome em todas as actions com token**, lido do `name = ".."` do `#[action]`, com e sem dono. O teste gerado confere:
   - o token restrito a `show` é `403` no `DELETE`;
   - o token restrito a `delete` chega ao `404` do id inexistente.
4. O `GET /api_tokens/current` continua mostrando o próprio token, mesmo restrito.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ler o nome da rota da requisição dentro do `current_api_user` | A função recebe o `Ctx` e a sessão, não a requisição; passar a rota por um valor de tarefa esconderia uma dependência que o código gerado deixa explícita |
| Escopos como `products:create` | Um segundo vocabulário ao lado dos nomes de rota, que já são únicos, estáveis e aparecem no `rors routes` |
| Permitir o token restrito numa action sem nome | Falharia aberto: uma action escrita à mão, sem `.action(..)`, passaria a aceitar todo token restrito |

## Consequências

- **Positivas:** um token pode receber exatamente as actions de que a integração precisa.
- **Negativas e riscos:**
  - renomear uma rota tira o acesso dos tokens restritos a ela: o nome passa a ser contrato com quem tem o token, como já é com os helpers de URL;
  - as actions escritas à mão precisam do `.action(..)` para aceitar um token restrito.
- **Migração e compatibilidade:** aditiva, só nos templates.
  - Projetos que já rodaram o `rors g api-tokens` não ganham a coluna nem a conferência, porque o gerador não sobrescreve arquivos.
  - Neles, as APIs geradas depois passam a chamar `.action(..)`, que o `ApiAccess` antigo não tem. Isso é erro de compilação, até copiar o `api_scopes.rs` novo e acrescentar a coluna com uma migration.
- **Fora deste incremento:** o JWT e o OAuth2/OIDC.

## Verificação

- **Testes do gerador (`rors-cli`):**
  - `with_api_tokens_the_generated_api_also_accepts_a_bearer_token` confere o `.action("api.v1.products.<action>")` em cada escrita;
  - o teste do template `a_token_restricted_to_actions_reaches_only_those_it_lists` confere a falha fechada e a validação dos nomes.
- **Projeto gerado:** `rors new --preset api`, `rors g auth`, `rors g api-tokens`, `rors g resource Product name:string`, `rors g api Product`, `rors db migrate`, os testes `api_tokens` (7) e `api_v1_products` (5) e `rors verify` passaram.
  - O teste gerado `a_token_can_be_limited_to_some_actions` confere a lista sem repetição, o token que se vê e as recusas.
  - Sem a conferência das actions no `current_api_user`, o teste da API gerada falha.
