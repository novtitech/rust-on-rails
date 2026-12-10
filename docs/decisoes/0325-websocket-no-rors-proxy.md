# 0325. WebSocket no `rors-proxy`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0038](0038-rors-proxy.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md)

## Contexto

O `rors-proxy` (ADR 0038) repassa HTTP/1.1 e tirava o `Upgrade` de toda requisição, como cabeçalho de uma conexão só. Um app atrás dele não conseguia abrir um WebSocket: o handshake chegava ao app sem o `Upgrade` e voltava como uma resposta comum. O ADR 0038 deixou o WebSocket de fora, e a docs/11 o listava como planejado.

O framework ainda não tem o WebSocket próprio (o `rors-cable` é planejado para a 1.0). Um app usa o do `axum`, ligando a feature `ws` no próprio `Cargo.toml`. Sem o proxy, ele funcionava; atrás do proxy, não.

## Decisão

1. **Um pedido de WebSocket vira um túnel com o upstream ativo.** O pedido é reconhecido pela RFC 6455 §4.1:
   - `GET` em HTTP/1.1;
   - `Connection` com o token `upgrade`;
   - um único `Upgrade: websocket`, sem diferença de caixa.

   O proxy repassa o pedido com `Connection: upgrade` e `Upgrade: websocket` e os cabeçalhos de encaminhamento de sempre (`X-Forwarded-*`). Os `Sec-WebSocket-*` seguem como vieram.
2. **Só um `101` com `Upgrade: websocket` abre o túnel.** Com ele, o proxy:
   - responde o `101` ao cliente com os cabeçalhos do upstream (`Sec-WebSocket-Accept`, `-Protocol`, `-Extensions`);
   - liga as duas conexões, copiando os bytes nos dois sentidos até uma ponta fechar.

   Uma resposta comum (`400`, `404`, `403`) passa como antes. Um `101` para outro protocolo, ou para um pedido que não era WebSocket, vira `502`.
3. **Outros `Upgrade` continuam saindo,** como `h2c`: o proxy não fala HTTP/2, e repassar um protocolo que não conhece abriria um túnel arbitrário.
4. **O túnel continua na tarefa da conexão do cliente.** Por isso ele:
   - segue contando em `server.max_connections` e em `server.max_connections_per_ip`;
   - é fechado pelo `server.idle_timeout` quando nenhum byte passa nos dois sentidos. Um app com conexões quietas manda pings (o `axum` responde os do cliente) com intervalo menor que o `idle_timeout` (60 s por padrão).
5. **Troca blue/green:** o `switch` vale para as conexões novas; um túnel aberto fica no upstream em que nasceu, como uma requisição em andamento. Quando o `rors deploy onprem` desliga a porta antiga (ADR 0039), esses túneis caem, e o cliente se reconecta, já na release nova.
6. **No desligamento, o túnel fecha na hora,** sem esperar o `server.drain_timeout`: um WebSocket não tem fim natural, e o cliente se reconecta. Um `101` que chega com o desligamento já começado (o pedido esperava o upstream) não abre o túnel. As requisições HTTP em andamento continuam terminando dentro do prazo, como antes.
7. **Desligamento gracioso feito no próprio proxy.** O `GracefulShutdown` do `hyper-util` não aceita a conexão com upgrade (`http1::UpgradeableConnection`) na versão em uso. O proxy passou a fazer o mesmo com o `tokio::sync`, sem dependência nova:
   - um `watch` avisa cada conexão;
   - cada conexão chama `graceful_shutdown()` (a conexão parada fecha, e a requisição em andamento termina);
   - um canal fecha quando a última conexão sai.
8. **Fora deste incremento:**
   - o HTTP/2;
   - o WebSocket sobre HTTP/2 (RFC 8441);
   - um limite de duração do túnel;
   - o número de túneis abertos no `status` (chegou no [ADR 0326](0326-tuneis-no-status-do-proxy.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Ligar a feature `server-auto` do `hyper-util` para usar o `GracefulShutdown` com upgrade | Uma feature nova numa dependência para o que o `tokio::sync` resolve em poucas linhas |
| Repassar qualquer `Upgrade` | Um túnel para um protocolo que o proxy não conhece passaria por cima das regras de `Host` e de encaminhamento |
| Esperar o `drain_timeout` pelos túneis no desligamento | Todo desligamento com um WebSocket aberto demoraria o prazo inteiro |
| Mover o túnel aberto para o upstream novo no `switch` | O WebSocket tem estado no app; mudar de processo no meio da conexão a quebraria do mesmo jeito |

## Consequências

- **Positivas:**
  - um app com WebSocket funciona atrás do `rors-proxy`, com os mesmos limites de conexões.
- **Negativas:**
  - um WebSocket sem tráfego além do `idle_timeout` cai, e o app precisa de pings;
  - o túnel não aparece no `in_flight` do `status`, que conta só as requisições esperando o upstream (o `status` ganhou o número de túneis no [ADR 0326](0326-tuneis-no-status-do-proxy.md)).
- **Incompatibilidade:** um `Upgrade: websocket` que antes chegava ao app sem o cabeçalho agora chega como WebSocket.

## Verificação

- **Testes de ponta a ponta** (`rors-proxy/tests/proxy.rs`, com upstreams de verdade):
  - `a_websocket_is_tunneled_and_stays_on_its_upstream_after_the_switch` confere:
    - o `101` com os cabeçalhos e a `Sec-WebSocket-Key` chegando ao app;
    - o eco pelo túnel;
    - o túnel aberto no upstream antigo depois do `switch`, e o novo no novo;
  - `a_websocket_counts_in_the_limits_and_closes_when_idle`:
    - com `max_connections_per_ip = 1`, a segunda conexão é recusada enquanto o túnel vive;
    - com `idle_timeout = "1s"`, o túnel parado fecha e a vaga volta;
  - `a_switch_to_another_protocol_is_a_502`;
  - `shutdown_closes_an_open_websocket_without_waiting_for_the_drain`;
  - `a_websocket_accepted_during_the_shutdown_does_not_hold_the_drain`: o desligamento começa com o pedido esperando o `101` (300 ms) e termina em menos de 3 s;
  - `forwarding_headers_come_from_the_proxy_not_the_client` passa a conferir que um `Upgrade: h2c` não chega ao app.
- **Teste unitário** (`rors-proxy/src/proxy.rs`): `only_a_websocket_get_over_http_1_1_is_upgraded` cobre o método, a versão, a caixa, a falta de `Connection: upgrade`, o `h2c`, a lista e o `Upgrade` repetido.
- **Com o binário `rors-proxy`:** um cliente `WebSocket` do Node 24 abriu `ws://localhost:38512/ws` pelo proxy, até um servidor WebSocket mínimo em Node. O cliente conferiu o `Sec-WebSocket-Accept` no handshake e recebeu o eco com o encaminhamento do proxy:

  ```text
  recebido: eco:ola pelo proxy (xff=127.0.0.1)
  ```
- **Revisão de segurança** (agente `auditor-seguranca`): sem achados de gravidade alta ou média. O único achado, de gravidade baixa, foi o `101` que chega com o desligamento começado: o túnel abria e segurava o `drain_timeout`. Ele foi corrigido antes do commit, com o teste acima. Sem a correção, o desligamento levou 5,0 s, o `drain_timeout` inteiro.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem o reconhecimento do WebSocket;
  - o túnel fora da tarefa da conexão (os limites e o desligamento);
  - sem o `idle_timeout` no túnel;
  - sem fechar o túnel no desligamento;
  - o túnel aberto com o desligamento já começado;
  - qualquer `101` aceito;
  - sem a conferência da versão;
  - sem a de um `Upgrade` só.
