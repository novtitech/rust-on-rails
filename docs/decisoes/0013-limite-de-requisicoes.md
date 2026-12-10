# 0013. Limite de requisições por GCRA em memória local (M4.2)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09 §9.6](../09-seguranca.md#96-rate-limiting), [ADR 0012](0012-protecoes-http-padrao.md), [docs/17](../17-configuracao-e-modularidade.md#176-desativar-proteções-de-segurança-permitido-mas-nunca-silencioso)

## Contexto

O documento 09 (§9.6) prevê um limite de requisições com estas características:
- algoritmo GCRA;
- armazenamento local, Redis ou banco;
- chaves por IP, usuário, token, tenant e rota;
- regras por action ou escopo;
- penalidade exponencial;
- respostas `429` com `Retry-After`, `RateLimit-Policy` e `RateLimit`.

O MVP pede "rate limit local". Até aqui a aplicação aceitava qualquer volume, e um único cliente podia esgotar o banco ou forçar senhas sem freio. As actions de login, que mais precisam de limite, chegam com a autenticação. Mesmo assim, o limite precisa existir antes, ligado por padrão, para que nenhuma rota nasça desprotegida.

## Decisão

1. **GCRA escrito no framework, sem dependência nova.**
   - O algoritmo guarda um único instante por chave, o TAT, e cabe em poucas dezenas de linhas testadas.
   - A crate `governor` traria `dashmap`, `quanta` e `nonzero_ext` para o mesmo cálculo, com relógio próprio.
   - Cada regra mantém um `HashMap<chave, TAT>` sob `Mutex`.
   - A taxa `N/janela` vira o intervalo `T = janela / N`. A rajada `burst` (padrão `N`) é quantas requisições seguidas cabem com a cota cheia: `burst = 1` significa sem rajada.
2. **Configuração em `[security.rate_limit]`:**

   ```toml
   [security.rate_limit]
   enabled = true
   trusted_proxies = ["10.0.0.0/8"]
   max_keys = 100000

   [[security.rate_limit.rules]]
   name = "login"
   path = "/session"
   methods = ["POST"]
   key = ["ip"]
   limit = "5/min"
   burst = 5
   ```

   - **Padrão:** uma regra `global` de `300/min` por IP. Definir `rules` substitui a lista padrão, e uma lista vazia equivale a desligar o limite. O health check (`web.health_path`) é isento, para que o balanceador não tire a instância do pool com um `429`.
   - **Regras que casam:**
     - casam por prefixo de path, segmento a segmento, e por método. O path precisa ser ASCII e sem `%`, porque o path da requisição chega codificado e uma regra com `é` nunca casaria;
     - `GET` cobre também `HEAD`, que o axum responde com a mesma action;
     - toda regra que casa se aplica. A checagem tem duas fases: decide com todas as tabelas travadas, em ordem fixa, e só grava se todas aceitarem. Assim uma recusa (no login, por exemplo) não consome a cota da regra global.
   - **Chaves:** `ip`, `path` e `header:<nome>`; depois vieram `token` ([ADR 0151](0151-rate-limit-por-token.md)) e `query:<nome>` ([ADR 0160](0160-rate-limit-por-parametro.md)).
     - Sem o cabeçalho, a parte vale `-` e a regra continua valendo: omitir o cabeçalho não escapa das outras partes da chave.
     - O valor do cabeçalho vem do cliente, que pode alternar valores. Por isso `header:` deve vir combinado com `ip`.
     - O IPv6 conta pela rede `ipv6_prefix` (padrão `/64`), e o IPv4 por endereço.
   - **Limites da chave:** cada parte da chave guarda até 256 caracteres. O nome da regra é restrito a `[A-Za-z0-9_.-]`, porque vai nos cabeçalhos da resposta.
   - **Sem IP conhecido:** a chave é `desconhecido`, o que acontece no `TestApp`, por exemplo. Fora de `test`, o log avisa uma vez, porque quem serve o `App::router()` por conta própria precisa de `into_make_service_with_connect_info`.
3. **IP do cliente.**
   - Vale o IP da conexão: o `serve` passou a usar `into_make_service_with_connect_info`.
   - O `X-Forwarded-For` só conta quando a conexão vem de um proxy em `trusted_proxies` (IP ou CIDR). Nesse caso o cabeçalho é lido da direita para a esquerda, até o primeiro endereço não confiável. Um salto inválido interrompe a leitura.
   - Um IPv4 mapeado em IPv6 é tratado como IPv4.
   - Fora de proxy confiável, o cabeçalho é ignorado, e o log avisa que ele chegou (de novo a cada 10 min). Sem `trusted_proxies`, todos os clientes atrás de um proxy dividiriam o IP dele.
   - `0.0.0.0/0` e `::/0` são recusados, porque deixariam qualquer cliente escolher o próprio IP. Um CIDR IPv4 mapeado em IPv6 (`::ffff:10.0.0.0/104`) vale como a rede IPv4 correspondente.
4. **Recusa.** A recusa é `429` em problem+json com `RORS-SEC-005`, e leva três cabeçalhos:
   - `Retry-After`, em segundos, arredondado para cima;
   - `RateLimit-Policy: "<regra>";q=<N>;w=<janela>`;
   - `RateLimit: "<regra>";r=0;t=<segundos>`, conforme o draft `ietf-httpapi-ratelimit-headers`.

   A camada fica depois da `security`: a recusa leva a CSP e os demais cabeçalhos, e é avaliada antes do timeout e da action.
5. **Memória limitada sem falhar aberto.**
   - Cada regra acompanha até `max_keys` chaves. Ao encher, descarta as que já voltaram à cota cheia (TAT no passado), sem alterar nenhum resultado.
   - Essa varredura é O(n) sob o lock e acontece no máximo uma vez por segundo. Se ainda faltar espaço, uma chave qualquer é descartada, e a nova entra no lugar dela, com aviso no log.
   - Toda chave nova é contada. A chave descartada só recomeça com a cota cheia, uma leniência limitada.
   - Deixar chaves novas passarem sem contagem tornava o limite inútil com a tabela cheia. Recusar todos os clientes novos daria a um atacante com muitos IPs o poder de bloquear a aplicação inteira.
6. **Desligar é decisão registrada.** Fora de `development` e `test`, `enabled = false` ou `rules = []` exige `security.allow_insecure.rate_limit`, num arquivo versionado (`RORS-SEC-003`), como na ADR 0012. Uma configuração inválida impede o boot (`RORS-SEC-004`):
   - `limit` fora de `N/s|min|h|d`;
   - `name` vazio, repetido ou com caracteres fora de `[A-Za-z0-9_.-]`;
   - path sem `/`, com `%` ou com caracteres não ASCII;
   - chave ou método desconhecido;
   - proxy que não é IP nem CIDR, ou que tem prefixo `/0`;
   - `ipv6_prefix` fora de 32 a 128.
7. **Fora deste incremento:**
   - armazenamento em Redis ou banco (vários nós);
   - chaves por usuário, tenant e `param:` (a chave `token` veio no [ADR 0151](0151-rate-limit-por-token.md));
   - regra por nome de action (`match = { action = … }`);
   - penalidade exponencial;
   - cabeçalhos `RateLimit` também nas respostas aceitas.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Crate `governor` | Três dependências e um relógio próprio para um cálculo de poucas linhas; o controle da memória (`max_keys`) teria de ser feito por fora de qualquer forma |
| Limite desligado por padrão | Viola os padrões seguros: toda rota nasceria sem freio |
| Confiar sempre no `X-Forwarded-For` | Qualquer cliente trocaria o IP a cada requisição e escaparia do limite |
| Recusar chaves novas com a tabela cheia | Um atacante com muitos IPs bloquearia todos os usuários legítimos novos |

## Consequências

- **Positivas:**
  - toda rota nasce com um limite por IP;
  - regras por path e método protegem pontos sensíveis, como login e envio de e-mail;
  - a resposta diz ao cliente quando tentar de novo.
- **Negativas e riscos:**
  - o limite vale por processo. Com várias réplicas, o total efetivo é a soma delas, até o armazenamento compartilhado;
  - atrás de proxy, é preciso declarar `trusted_proxies`. Sem isso, o limite padrão vale para todos os clientes juntos;
  - um cliente com uma rede IPv6 maior que `/64`, ou com muitos IPv4, ainda soma mais cota;
  - o `Mutex` por regra serializa a checagem dessa regra. A seção crítica é curta (uma consulta ao mapa, e uma varredura por segundo com a tabela cheia), mas sob carga muito alta vira contenção. Dividir em shards é uma melhoria planejada.
- **Migração e compatibilidade:**
  - aplicações existentes passam a ter `300/min` por IP. Rotas com tráfego legítimo maior (webhooks, painéis) precisam de regras próprias, ou de `rules` sem a regra global.
