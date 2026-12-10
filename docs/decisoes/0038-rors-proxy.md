# 0038. `rors-proxy`: proxy reverso com troca blue/green depois do `/ready` (M6.11)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0029](0029-readiness.md), [ADR 0033](0033-deploy-onprem.md)

## Contexto

O `rors deploy onprem` (ADR 0033) troca a release reiniciando o serviço. Entre o fim do processo antigo e o `/ready` do novo, o app não atende: com um boot de 2 s, são 2 s de `502` no balanceador ou de conexão recusada.

O docs/11 pede um `rors-proxy` em Rust na frente do app, com:
- troca blue/green por host depois do `/ready`;
- TLS automático via ACME, HTTP/2 e TLS híbrido pós-quântico.

Com o proxy, a release nova sobe em outra porta enquanto a antiga atende, e o tráfego só muda quando a nova está pronta.

O proxy fica exposto à internet, então os limites e a escolha do destino precisam ser fixos e simples.

## Decisão

1. **Crate e binário `rors-proxy`.** Ele roda separado do app, como um serviço do host, e atende vários apps por host.
   - É construído sobre o `hyper` (servidor e cliente HTTP/1.1), que o `axum` já usa, e o `hyper-util` (pool de conexões e desligamento gracioso).
   - Só roda em Linux: o socket de controle é Unix. Em outros sistemas, o binário explica isso e sai com erro.
2. **`proxy.toml`** (padrão `/etc/rors-proxy/proxy.toml`):

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `server.http` | `0.0.0.0:80` | Endereço HTTP |
   | `server.control` | `/run/rors-proxy/control.sock` | Socket de controle |
   | `server.state` | `/var/lib/rors-proxy/state.json` | Upstream ativo de cada app, gravado a cada troca |
   | `server.connect_timeout` | `5s` | Conexão ao upstream |
   | `server.upstream_timeout` | `60s` | Até os cabeçalhos da resposta do upstream (`504` depois) |
   | `server.header_timeout` | `10s` | Leitura dos cabeçalhos do cliente |
   | `server.idle_timeout` | `60s` | Conexão sem nenhum byte lido ou escrito, fora da espera pelo upstream; depois disso é fechada |
   | `server.drain_timeout` | `30s` | Espera pelas requisições em andamento no desligamento |
   | `server.max_connections` | `10000` | Conexões simultâneas; as excedentes são fechadas |
   | `server.max_connections_per_ip` | `256` | Conexões simultâneas de um mesmo IP (até `max_connections`) |
   | `[[apps]]` `name`, `hosts`, `upstream`, `ready_path` | `ready_path = "/ready"` | Um app: os hosts que atende e o upstream inicial (`IP:porta`) |

   - Chave desconhecida, host repetido entre apps, upstream com nome de host (sem DNS) ou prazo fora da faixa impedem o início (`RORS-PROXY-001`).
   - `rors-proxy check` confere o arquivo sem subir nada.
3. **Encaminhamento:**
   - o app é escolhido pelo `Host` (sem porta, em minúsculas, sem ponto final). Um host desconhecido recebe `404` do próprio proxy;
   - a requisição precisa de exatamente um `Host` válido, e uma URI na forma absoluta (`GET http://host/…`) precisa apontar para o mesmo host. Senão, `400`: o proxy e o app nunca discordam do destino;
   - `CONNECT` recebe `405`;
   - o caminho e a query vão para `http://<upstream>`, com o `Host` original, reescrito depois de tirar os cabeçalhos de conexão (um `Connection: host` não o remove);
   - os cabeçalhos de conexão (`Connection` e os listados nele, `Upgrade`, `TE`, `Transfer-Encoding` etc.) são removidos nos dois sentidos;
   - `Forwarded`, `X-Forwarded-*` e `X-Real-IP` do cliente são descartados. O proxy escreve `X-Forwarded-For` (o IP da conexão), `X-Forwarded-Proto` e `X-Forwarded-Host`. No app, `security.rate_limit.trusted_proxies = ["127.0.0.1"]` faz o limite e o log usarem o IP real;
   - um upstream que não responde dá `502`, e um que passa do prazo dá `504`, com um texto curto e sem detalhes internos. O motivo vai para o log.
   - **Limites contra esgotamento:** `max_connections` no total e `max_connections_per_ip` por cliente; `header_timeout` para os cabeçalhos; `idle_timeout` fecha a conexão parada, inclusive a do cliente que pede uma resposta grande e para de ler. No início, o proxy avisa no log se o limite de arquivos abertos (`RLIMIT_NOFILE`) não comporta `max_connections` (dois descritores por conexão).
4. **Troca blue/green:** `rors-proxy switch <app> <IP:porta> [--timeout 60s]` pede ao proxy, pelo socket de controle, que:
   1. consulte `GET <ready_path>` no upstream novo a cada 250 ms até receber `200` ou estourar o prazo (até 10 min). Sem `200`, recusa com `RORS-PROXY-002`, e o tráfego continua no anterior;
   2. grave o estado (arquivo temporário novo, sem seguir link, `fsync` do arquivo, `rename` e `fsync` da pasta). Se a gravação falhar, recusa com `RORS-PROXY-004`, e nada muda;
   3. troque o upstream. As requisições já em andamento terminam no anterior; as novas vão para o novo.

   - Uma troca por vez.
   - `rors-proxy status [--json]` mostra o upstream ativo, as requisições em andamento e as atendidas de cada app.
5. **Socket de controle:**
   - criado com permissão `0660`: quem controla o tráfego é o dono e o grupo (o usuário do deploy);
   - a pasta do socket não pode dar acesso a outros usuários (por exemplo, `install -d -m 0750 -g deploy /run/rors-proxy`). Assim não há janela entre criar o socket e ajustar a permissão, nem como trocar o arquivo por um link;
   - uma linha de JSON por pedido (até 64 KiB, lida em até 5 s) e uma por resposta, com `ok`, `code` e `error`;
   - um socket esquecido no caminho é apagado no início, mas um socket que ainda aceita conexões (outro `rors-proxy` atendendo) impede o início. Qualquer outro tipo de arquivo também impede;
   - no desligamento, o proxy só apaga o socket se ainda for o que ele criou.
6. **Estado:** no início, o `state.json` vale mais que o `upstream` do `proxy.toml`, então a última troca sobrevive a um reinício. Um estado ilegível é ignorado com aviso, porque um arquivo corrompido não pode derrubar o site.
7. **Desligamento:** no `SIGTERM`, o proxy para de aceitar conexões, espera as requisições em andamento por até `drain_timeout` e apaga o socket.
8. **Fora deste incremento:**
   - TLS (certificado fixo, ACME e X25519MLKEM768), HTTP/2 e WebSocket (o WebSocket chegou no [ADR 0325](0325-websocket-no-rors-proxy.md));
   - a unidade systemd do proxy;
   - o `rors deploy onprem` usando o proxy: subir a release nova em outra porta, trocar e parar a antiga.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Caddy, Traefik ou o `kamal-proxy` | Mais um binário de terceiros para instalar e configurar, sem o TLS híbrido do framework e sem a troca ligada ao `/ready` do RoRs. Continuam possíveis: o app não depende do proxy |
| Troca por `SIGHUP` relendo o `proxy.toml` | Sem resposta para quem pediu a troca: o deploy não saberia se o `/ready` passou. O socket devolve o resultado e o código de erro |
| Controle por HTTP numa porta local com token | Mais um segredo para gerar e guardar. A permissão do arquivo do socket já diz quem pode trocar |
| Upstream por nome (`localhost:3001`) | Resolução de nomes a cada requisição e mais um caminho para o destino mudar sem um `switch`. `IP:porta` é o que o deploy local precisa |
| Escrever no estado depois de trocar | Uma falha na gravação deixaria o proxy num upstream que o próximo início desfaria. Gravar antes mantém o arquivo como a verdade |

## Consequências

- **Positivas:**
  - a troca de release passa a ser sem janela de indisponibilidade, quando o deploy usar o proxy;
  - uma release que não fica pronta nunca recebe tráfego;
  - o `status` diz para onde o tráfego vai, para pessoas e agentes (`--json`).
- **Negativas e riscos:**
  - mais um processo exposto à internet, com o próprio limite de conexões e de prazos;
  - sem TLS neste incremento: use só em rede interna ou sem dados sensíveis até o próximo incremento. Não ponha um balanceador na frente: o proxy descarta o `X-Forwarded-For` de quem o chama, então todos os clientes apareceriam com o IP do balanceador. Proxies confiáveis na frente do `rors-proxy` chegam junto com o TLS;
  - quem está no grupo do socket redireciona o tráfego de todos os apps do proxy;
  - WebSocket não passa pelo proxy (o `Upgrade` é removido; passou no [ADR 0325](0325-websocket-no-rors-proxy.md)).
- **Migração e compatibilidade:**
  - crate novo;
  - `hyper`, `hyper-util` e `bytes` entraram como dependências do workspace; já estavam no `Cargo.lock` pelo `axum`;
  - os códigos novos são `RORS-PROXY-001` a `RORS-PROXY-005`.
