# 0169. Extrator `ClientIp`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0013](0013-limite-de-requisicoes.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

A tabela de extratores da docs/08 prevê o `ClientIp`. Hoje, só o limite de requisições sabe o IP do cliente, e a action que quer registrar uma tentativa de login ou gravar o IP de um aceite precisa ler o `ConnectInfo` e o `X-Forwarded-For` sozinha. O erro comum é confiar no `X-Forwarded-For` de qualquer conexão: o cliente escreve no cabeçalho o IP que quiser.

## Decisão

1. **`rors::ClientIp(pub IpAddr)`**, um extrator com a mesma regra do limite de requisições ([ADR 0013](0013-limite-de-requisicoes.md)):
   - vale o IP da conexão (`ConnectInfo<SocketAddr>`, que o `App::serve` sempre preenche);
   - só quando a conexão vem de um proxy de `security.rate_limit.trusted_proxies`, vale o `X-Forwarded-For`, lido da direita para a esquerda até o primeiro endereço fora dos proxies;
   - um IPv4 mapeado em IPv6 (`::ffff:1.2.3.4`) sai na forma curta.
2. **Uma regra só:** a leitura do `X-Forwarded-For` saiu do limitador para uma função compartilhada, e o limite e o extrator nunca discordam sobre quem é o cliente.
3. **Sem camada nova:** o extrator resolve o IP só quando a action o pede. Requisições que não o usam não pagam nada ([ADR 0062](0062-alocacoes-por-requisicao.md)).
4. **Sem o IP da conexão** (um roteador servido sem `into_make_service_with_connect_info`): `ClientIp` responde `500` com a correção na mensagem, e `Option<ClientIp>` dá `None`.
5. **A chave continua em `security.rate_limit.trusted_proxies`**, já validada no boot: um CIDR inválido é erro, e `/0` é recusado.
6. **No exemplo:** `GET /meu-ip` (`home.client_ip`) no `hello`.
7. **Fora deste incremento:**
   - o cabeçalho `Forwarded` (RFC 7239), que chegou depois ([ADR 0176](0176-cabecalho-forwarded.md));
   - uma seção própria para os proxies confiáveis, fora do limite de requisições.

## Alternativas consideradas

- **Inserir o IP nas extensões em toda requisição:** custaria uma alocação por requisição para um dado que poucas actions usam.
- **Confiar no `X-Forwarded-For` por padrão:** falharia aberto; qualquer cliente escolheria o próprio IP.

## Consequências

- **Positivas:** uma forma óbvia e segura de saber o IP do cliente, coerente com o limite de requisições.
- **Negativas:** o nome da chave (`security.rate_limit.trusted_proxies`) sugere que ela vale só para o limite; a descrição no `KEY_DOCS` agora cita o extrator.
