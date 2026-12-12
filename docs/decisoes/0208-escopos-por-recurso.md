# 0208. Tokens de API restritos a recursos

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0073](0073-tokens-de-api.md), [ADR 0189](0189-escopos-dos-tokens-de-api.md), [docs/07](../07-cli.md), [docs/09](../09-seguranca.md)

## Contexto

Os tokens de API pessoais (ADR 0073) têm o escopo `read` ou `write` (ADR 0189), mas alcançam todas as APIs da conta. Uma integração que só precisa de `products` recebe, com o token, o acesso a `orders`, `invoices` e ao que vier depois. A ADR 0189 deixou os escopos por recurso planejados. O princípio do menor privilégio pede que o dono do token diga o que ele alcança, e que um token vazado custe o mínimo.

## Decisão

- `POST /api_tokens` aceita `"resources": ["orders", "products"]`. Sem o campo (ou `null`), o token alcança todos os recursos, como antes. Com o campo, a lista é conferida (de 1 a 20 nomes, cada um com letras minúsculas, dígitos e `_`, até 64 bytes; senão `422` com `RORS-VAL-001`), ordenada e sem repetição, e gravada na coluna `resources` (texto separado por vírgula, nula para todos). As respostas a devolvem como lista JSON ou `null`.
- A action declara o recurso com `ApiScope::Read.on("products")`, que é um `ApiAccess`. `current_api_user` passa a receber `needs: impl Into<ApiAccess>`, e `ApiScope::Read` sozinho continua valendo (um `ApiAccess` sem recurso). O `rors g api` gera as actions já com `.on("<tabela>")`.
- **Falha fechada:** um token restrito é `403` numa action de outro recurso e também numa action que não declara o recurso. A comparação é pelo nome inteiro, não por prefixo. A sessão não tem restrição, como não tem escopo.
- `GET /api_tokens/current` não pede recurso: um token restrito vê a si mesmo.
- O código gerado fica em `accounts/api_scopes.rs` (`ApiScope`, `ApiAccess`, a regra `reaches` com teste unitário e a validação da lista), ao lado de `accounts/api_tokens.rs`, que assim continua dentro do orçamento de 400 linhas por arquivo.

## Alternativas consideradas

- **Escopos por action** (`"actions": ["api.v1.products.index"]`): granularidade que quase ninguém pede, nomes que mudam com o código e listas longas. O recurso combinado com `read`/`write` cobre o caso comum. (Revisto no ADR 0386, que os trouxe como restrição opcional.)
- **Tabela de junção token↔recurso:** normalizada, mas exige uma consulta a mais por requisição autenticada; a lista é pequena e limitada (20), e a coluna de texto basta.
- **Deixar passar a action sem recurso declarado:** compatível com as APIs geradas antes, mas falha aberta. Um token restrito existe para limitar; a action antiga recusa, com mensagem que diz o que fazer.
- **Recurso inferido do path:** frágil (prefixos, versões, rotas aninhadas) e implícito; a declaração na action é explícita e aparece na revisão.

## Consequências

- Um token pode ser emitido só para as APIs de que uma integração precisa, e o vazamento dele não expõe o resto.
- As APIs geradas antes desta ADR continuam aceitando tokens sem restrição; com um token restrito, respondem `403` até ganharem `.on("<tabela>")`.
- Projetos que já rodaram `rors g api-tokens` não mudam: o gerador nunca sobrescreve arquivos. Para adotar, é preciso a coluna `resources` numa migration e o código novo.
