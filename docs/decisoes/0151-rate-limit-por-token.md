# ADR 0151: chave `token` no rate limit e credenciais só como hash

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0013 deixou planejadas as chaves por usuário, token, tenant e parâmetro, e o docs/08 mostra `rate_limit::per_token(1_000, Minute)` nas rotas de API. Hoje dá para chegar perto com `key = ["header:authorization"]`, mas a chave guarda o valor do cabeçalho como está, até 256 caracteres. Então a tabela do limitador mantém em memória os tokens de todos os clientes. O mesmo vale para `cookie` e `x-api-key`.

## Decisão

- **Chave `token`:** o token de `Authorization: Bearer` (esquema sem diferença de maiúsculas). Sem o cabeçalho, com outro esquema ou com um `Bearer` vazio, a parte vale `-`, como um cabeçalho ausente: omitir o token não escapa da regra.
- **Só o hash:** a parte `token` entra na chave como os 16 primeiros bytes do SHA-256 do token, em hexadecimal (32 caracteres). Pelo mesmo motivo, `header:authorization`, `header:proxy-authorization`, `header:cookie` e `header:x-api-key` passam a entrar como hash. Os demais cabeçalhos continuam como estão. Valores iguais dão a mesma chave, então os limites não mudam.
- **Uma camada a mais, não um substituto do IP:** o limitador roda antes da action e não confere se o token é válido. Um cliente que inventa um token por requisição tem uma chave nova a cada vez. A regra `token` serve para limitar o uso total de um token legítimo, inclusive vindo de vários IPs, sempre ao lado de uma regra por IP. Todas as regras que casam com a requisição valem juntas (ADR 0013).
- A chave desconhecida continua impedindo o boot (`RORS-SEC-004`), agora listando `token` entre as opções.

## Alternativas consideradas

- **Chave por usuário autenticado:** exigiria que o limitador rodasse depois da autenticação, que acontece na action. Continua planejada, junto com tenant e parâmetro (o tenant chegou no ADR 0419, e o usuário da sessão no ADR 0422).
- **Conferir o token no limitador:** acoplaria o `rors-web` ao armazenamento de tokens do app e faria uma consulta ao banco antes do limite, justamente o recurso que o limite protege.
- **HMAC com chave secreta em vez de SHA-256:** os tokens do framework têm entropia alta, então o hash não é reversível por força bruta. O hash serve para tirar o segredo da memória, não para resistir a um atacante que já lê a memória do processo.
- **Recusar `header:authorization` no boot:** seria uma mudança incompatível sem ganho, já que o hash resolve o problema sem mudar a configuração.

## Consequências

- Um dump de memória do processo deixa de expor os tokens e cookies guardados pelo limitador.
- O hash custa um SHA-256 por requisição nas regras com essas chaves; as demais regras não mudam.
- Usuário, tenant e `param:` continuam planejados (o `param:` chegou como `query:<nome>` no [ADR 0160](0160-rate-limit-por-parametro.md), e o tenant no [ADR 0419](0419-rate-limit-por-tenant.md), e o usuário da sessão no [ADR 0422](0422-rate-limit-por-usuario.md)).
