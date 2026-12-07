# 0039. `rors deploy onprem` sem janela de indisponibilidade pelo `rors-proxy` (M6.12)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0032](0032-unidades-systemd.md), [ADR 0033](0033-deploy-onprem.md), [ADR 0038](0038-rors-proxy.md)

## Contexto

O `rors deploy onprem` (ADR 0033) troca o link `current` e reinicia `<app>.service`. Entre o fim do processo antigo e o `/ready` do novo, o app não atende. O `rors-proxy` (ADR 0038) já troca o upstream só depois do `/ready` do novo, mas o deploy ainda não o usa, e uma unidade única não deixa duas releases rodarem lado a lado.

## Decisão

1. **Duas portas, uma instância por porta.**
   - `rors generate systemd --proxy-ports 3001,3002` gera a unidade modelo `<app>@.service` no lugar de `<app>.service`.
   - Cada instância (`<app>@3001.service`) roda a release de `<path>/slots/<porta>`, escuta em `127.0.0.1:<porta>` (`RORS__SERVER__PORT=%i`, `RORS__SERVER__HOST=127.0.0.1`) e fica presa à sua release. Um reinício por falha não troca o código de uma porta.
   - `worker` e `migrate` continuam como no ADR 0033 (`current` e `next`).
2. **`[onprem.proxy]` em `config/deploy.toml`:**

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `ports` | obrigatória | As duas portas, diferentes e não nulas |
   | `app` | o nome do pacote | O nome do app no `proxy.toml` |
   | `socket` | `/run/rors-proxy/control.sock` | O socket de controle do proxy |

   `[onprem] port` junto com `[onprem.proxy]` é erro: com o proxy, a porta vem de `ports`.
3. **Etapas em cada host, depois de `preflight`, `upload`, `verify` e `migrate` (iguais às do ADR 0033):**

   | Etapa | Faz |
   |-------|-----|
   | `preflight` | Além do ADR 0033, confere o comando `rors-proxy` e lê `rors-proxy status --json`. A porta ativa é a do upstream do app, se for uma das duas no loopback. Senão (o primeiro deploy pelo proxy), a release nova vai para a primeira porta e nada é desligado |
   | `slot` | Aponta `slots/<porta livre>` para a release, de forma atômica |
   | `start` | `sudo -n systemctl restart` e `enable` de `<app>@<porta livre>.service` |
   | `ready` | `/ready` em `127.0.0.1:<porta livre>` até o `ready_timeout` |
   | `proxy` | `rors-proxy switch <app> 127.0.0.1:<porta livre>`, que confere o `/ready` de novo e só então troca (ADR 0038) |
   | `switch` | Aponta `current` para a release (o worker e o rollback usam esse link) |
   | `worker` | Reinicia `<app>-worker.service`, se configurado |
   | `stop` | `sudo -n systemctl disable --now` da porta antiga. As requisições em andamento terminam no desligamento gracioso do app. Uma falha aqui fica registrada e não desfaz o deploy |
   | `mark`, `prune` | Iguais às do ADR 0033 |

   - Se `slot`, `start`, `ready` ou `proxy` falham, o tráfego nunca saiu da porta ativa: a instância nova é desligada (`cleanup`) e o erro diz onde o tráfego está. Não há volta a fazer.
   - `--rollback` segue as mesmas etapas com a release pronta anterior, sem envio nem migrations.
   - O relatório `--json` ganha `port` em cada host: a porta que ficou com o tráfego.
4. **Segurança:**
   - o `sudo` do deploy continua com comandos fixos. O cabeçalho da unidade lista, sem curingas, `restart`, `enable` e `disable --now` de cada uma das duas instâncias. No sudoers, `*` casa também espaços e liberaria outras unidades;
   - o usuário do SSH precisa de acesso ao socket de controle (grupo do socket, ADR 0038). Quem tem esse acesso redireciona o tráfego: é o mesmo poder que o deploy já tem;
   - a saída do `rors-proxy status --json` vem do servidor e não é confiável: só a porta é usada, e só se for uma das duas configuradas no loopback.
5. **Fora deste incremento:** a unidade systemd do próprio `rors-proxy` e o `--bootstrap` que prepara o host.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Instâncias rodando `current` | Um reinício por falha da porta antiga, durante o deploy, subiria o código novo nela antes do `/ready`. Com `slots/<porta>`, cada porta fica com a sua release |
| `systemctl start` em vez de `restart` | Uma instância esquecida ligada de um deploy interrompido continuaria com o código velho. O `restart` sempre sobe a release do slot |
| Esperar `in_flight = 0` no proxy antes de desligar a porta antiga | O app já drena no `SIGTERM` (`server.shutdown_timeout`). Esperar no proxy duplicaria o prazo |
| Portas escolhidas pelo deploy, sem configuração | O sudo precisa de nomes de unidade fixos, e o `proxy.toml` e o firewall precisam saber as portas |

## Consequências

- **Positivas:**
  - o deploy e o rollback não têm janela de indisponibilidade: no teste de ponta a ponta, 406 requisições seguidas durante um deploy responderam `200`;
  - uma release que não fica pronta nunca recebe tráfego, e não é preciso voltar o host.
- **Negativas e riscos:**
  - durante o deploy, duas releases rodam ao mesmo tempo, com o dobro de memória e de conexões ao banco por alguns segundos;
  - como no ADR 0033, as migrations precisam ser compatíveis com a release anterior, agora também porque as duas atendem lado a lado;
  - quem já usa `<app>.service` precisa trocar para `<app>@.service` e as portas, e apontar o `proxy.toml` para uma delas.
- **Migração e compatibilidade:**
  - sem `[onprem.proxy]` e sem `--proxy-ports`, nada muda;
  - `HostReport` ganhou `port`, só presente com o proxy.
