# 0065. Firewall e node exporter no `rors deploy onprem --bootstrap`

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0058](0058-bootstrap-do-host.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md), [ADR 0028](0028-metricas-prometheus.md), [docs/11](../11-deploy.md)

## Contexto

O `--bootstrap` (ADR 0058) prepara o usuário, as pastas, as unidades e o sudoers. Ele deixou de fora o firewall e o node exporter, porque dependem da distribuição e da rede de cada empresa.

Sem firewall, as portas do host ficam abertas a quem chega até ele. Com o `rors-proxy`, só a 80 e a 443 precisam estar abertas. Sem o proxy, só a porta do app.

O node exporter dá as métricas do host (CPU, memória, disco, rede) que faltam ao `/metrics` do app (ADR 0028). O pacote das distribuições escuta em todas as interfaces, sem autenticação, na porta 9100.

## Decisão

1. **Opt-in, por seção do `config/deploy.toml`.** Sem as seções, nada muda.
   ```toml
   [onprem.firewall]
   tool = "ufw"            # ou "firewalld"
   ssh_port = 22           # padrão
   # ports = [80, 443]     # padrão: 80 e 443 com [onprem.proxy], senão a `port` do app
   activate = true         # padrão false: as regras ficam prontas e o firewall inativo só gera aviso

   [onprem.node_exporter]
   allow_from = ["10.0.0.5/32"]   # as redes do Prometheus
   # port = 9100
   ```
2. **O firewall é escolhido, não detectado.** `tool` aceita `ufw` (Debian, Ubuntu) e `firewalld` (Fedora, RHEL). Se a ferramenta não está instalada, o script para com a instrução. Detectar escolheria por quem administra, e um host com as duas ferramentas ficaria ambíguo.
3. **Só acrescenta regras.** O SSH e as portas públicas são liberadas. Uma regra que já existe aparece como `manter`, e nenhuma é apagada nem trocada. As regras de quem administra continuam valendo.
   - `ufw allow <porta>/tcp`, que o próprio `ufw` deduplica (`Skipping adding existing rule`).
   - No `firewalld` rodando, cada regra entra no runtime (`--add-port`) e na configuração permanente (`--permanent --add-port`), sem `--reload`. O `--reload` descartaria as regras só de runtime de quem administra. Com o serviço parado, a regra entra pelo `firewall-offline-cmd`. Antes de acrescentar, o script confere com `--query-*`.
4. **Ninguém fica trancado do lado de fora.**
   - O SSH é liberado antes de qualquer ativação.
   - O script recebe a porta da conexão SSH do próprio bootstrap: o 4º campo do `SSH_CONNECTION`, passado como argumento porque o `sudo` apaga o ambiente. A conferência é a primeira coisa do script de root, antes de qualquer mudança no host:
     - se a porta difere de `ssh_port`, o script para;
     - com `activate = true` e sem a porta, o script também para.
   - O firewall só é ativado com `activate = true`. Sem isso, um firewall inativo gera um aviso, e as regras ficam prontas para o `ufw enable`.
   - Com o `ufw` ativo e aceitando conexões de entrada por padrão, o script avisa (`ufw default deny incoming`).
5. **A política vem do repositório e precisa de aceite.** O ADR 0058 trata o repositório como menos confiável que o root, e um PR em `config/deploy.toml` poderia abrir o PostgreSQL de um host para a internet. Por isso:
   - o `--dry-run` mostra a política normalizada (ferramenta, porta do SSH, portas abertas a todos, `activate` e as redes do node exporter) e o SHA-256 dela;
   - o bootstrap só aplica a política com `--accept-firewall <sha256>`, e qualquer mudança na política muda o hash;
   - o `--dry-run --json` traz `firewall` (`policy` e `sha256`), ou `null` sem a seção.
6. **As portas do blue/green não abrem.** Com `[onprem.proxy]`, `ports` não pode conter as portas do `ports` do proxy, que ficam no loopback. O tráfego entra pelo `rors-proxy`.
7. **Node exporter só atrás do firewall:**
   - `[onprem.node_exporter]` sem `[onprem.firewall]` é recusado na leitura;
   - `allow_from` é obrigatório. Cada item é `ip` ou `ip/prefixo`, normalizado para a rede (`10.9.8.7/8` vira `10.0.0.0/8`);
   - redes mais amplas que `/8` (IPv4) ou `/32` (IPv6) são recusadas, porque `0.0.0.0/1` mais `128.0.0.0/1` valeriam um `/0`. Também é recusado o IPv4 escrito como IPv6 (`::ffff:…`);
   - nem a porta declarada nem a 9100, onde o pacote escuta sem configuração, podem estar entre as públicas ou ser a do SSH;
   - a porta só é liberada para as redes de `allow_from` (`ufw allow from … to any port …`, ou uma *rich rule* do `firewalld`);
   - o script só instala ou habilita o node exporter com o firewall ativo e negando a entrada por padrão. Para nos casos em que o node exporter ficaria público:
     - o firewall está inativo e `activate = false`;
     - o `ufw` tem `Default: allow (incoming)`;
     - a zona padrão do `firewalld` tem alvo `ACCEPT`;
     - uma regra antiga já abre a porta a todos;
   - um serviço existente (`prometheus-node-exporter`, `node_exporter` ou `node-exporter`) é mantido e habilitado. Sem nenhum, o script instala o pacote da distribuição com `apt-get install prometheus-node-exporter`, de repositório assinado. Sem `apt-get`, para com a instrução de instalar o pacote da distribuição. Nunca baixa binários avulsos.
8. **Validação na leitura**, com mensagens que dizem como corrigir:
   - `tool` desconhecido, porta 0, `ssh_port` 0;
   - mais de 32 portas ou redes;
   - rede inválida, com prefixo acima de 32 ou 128, ou ampla demais.

   Os valores vão para o script entre aspas simples, já normalizados. As redes são reescritas a partir do `IpAddr` lido, então nenhum texto do arquivo entra no script.

## Exemplo real

`rors deploy onprem --bootstrap --admin root --dry-run`, com `[onprem.proxy]`, `tool = "ufw"`, `activate = true` e `allow_from = ["10.0.0.5/32"]`. Trecho do script de root:

```sh
fwrule '22/tcp (ssh)' allow 22/tcp
fwrule '80/tcp' allow 80/tcp
fwrule '443/tcp' allow 443/tcp
fwrule '9100/tcp de 10.0.0.5/32 (node exporter)' allow from '10.0.0.5/32' to any port 9100 proto tcp
if LC_ALL=C ufw status | grep -q '^Status: active'; then fwon=1; echo "manter   firewall ativo (ufw)"
else LC_ALL=C ufw --force enable >/dev/null; fwon=1; echo "ativar   firewall (ufw)"
fi
```

Fim da saída do mesmo `--dry-run`:

```text
# Política de firewall de config/deploy.toml, aplicada como root:
#   tool = ufw
#   ssh_port = 22
#   ports abertas a todos = 80, 443
#   activate = true
#   node exporter: porta 9100 só para 10.0.0.5/32
# Depois de revisar, aceite exatamente esta política com:
#   rors deploy onprem --bootstrap --admin root --accept-firewall 19449f6671fa5e1eb52eb8627e4dbc2d1b3b3321f108e52005afaa33eeee1f70
```

Sem o aceite, e com redes amplas demais:

```text
$ rors deploy onprem --bootstrap --admin root
✗ config/deploy.toml tem [onprem.firewall]: as regras seriam aplicadas como root no host. Revise a política com `--dry-run` e aceite-a com `--accept-firewall <sha256>`
$ rors deploy onprem --bootstrap --admin root --dry-run     # allow_from = ["0.0.0.0/1", "128.0.0.0/1"]
✗ [onprem.node_exporter] allow_from: `0.0.0.0/1` é amplo demais (o mínimo é /8) e abriria as métricas do host a quase toda a internet; liste só as redes do Prometheus
```

Num contêiner Debian 13 com `ufw` e `apt-get` reais (só o `systemctl` substituído, sem systemd no contêiner), o script de root completo, com a porta SSH 22. Linhas do firewall na primeira execução:

```text
criar    firewall 22/tcp (ssh)
criar    firewall 80/tcp
criar    firewall 443/tcp
criar    firewall 9100/tcp de 10.0.0.5/32 (node exporter)
ativar   firewall (ufw)
instalar prometheus-node-exporter (porta 9100, só para as redes de allow_from)
habilitar prometheus-node-exporter.service
```

Na segunda execução, todas viram `manter`, menos o `habilitar`. O `ufw status verbose` depois:

```text
Status: active
Default: deny (incoming), allow (outgoing), deny (routed)
22/tcp                     ALLOW IN    Anywhere
80/tcp                     ALLOW IN    Anywhere
443/tcp                    ALLOW IN    Anywhere
9100/tcp                   ALLOW IN    10.0.0.5
```

Com a porta da conexão SSH em 2222, e no `ufw` real com a 9100 já aberta ou com a entrada aceita por padrão:

```text
firewall: esta conexão SSH usa a porta 2222, mas [onprem.firewall] ssh_port = 22: ajuste ssh_port para não perder o acesso
firewall: a porta 9100 já está aberta a todos no ufw (ufw status): remova a regra antes do node exporter
o firewall aceita conexões de entrada por padrão, e o node exporter ficaria público: negue a entrada por padrão antes
```

## Auditoria

A auditoria de segurança deste incremento (agente `auditor-seguranca`) não achou injeção de shell. Todos os achados foram corrigidos antes do commit:

- o firewall ativo que aceitava a entrada por padrão (agora o node exporter é recusado);
- a política vinda do repositório sem aceite (agora exige `--accept-firewall`);
- a recusa de `/0`, contornável com prefixos amplos (agora há prefixo mínimo);
- o `--reload` do `firewalld`, que descartava regras de runtime;
- a porta SSH ausente, que pulava a conferência;
- a 9100 do pacote, que podia ficar pública.

Um ponto fora do escopo ficou registrado. O `ssh_config` do `config/deploy.toml` também vem do repositório, e um `ProxyCommand` dele roda na máquina de quem faz o deploy. Isso não é novo: o `rors build` do deploy já roda o `build.rs` do repositório na mesma máquina.

## Testes

- Os testes executam o trecho gerado com `ufw`, `firewall-cmd`, `firewall-offline-cmd`, `systemctl` e `apt-get` falsos, que guardam estado.
  - Para as duas ferramentas: o SSH é liberado antes da ativação, e o node exporter só vem depois dela. Uma segunda execução só tem `manter` e `habilitar`.
  - Uma porta SSH diferente, ou ausente com `activate = true`, para o script antes de qualquer regra.
  - O node exporter é recusado, sem instalar nada, em quatro casos: firewall inativo, `ufw` aceitando a entrada por padrão, porta já aberta a todos no `ufw` e zona `ACCEPT` no `firewalld`.
  - O `firewalld` não usa `--reload`.
- Testes do aceite: sem `--accept-firewall`, com outro hash e com uma porta a mais, que muda o hash.
- Testes de configuração cobrem os padrões das portas, a normalização das redes e as recusas: porta do blue/green, redes amplas (`/0`, dois `/1`, `/7`), IPv4 escrito como IPv6, rede inválida, porta de métricas pública (também a 9100 com outra `port`) e node exporter sem firewall.
- O script completo das duas ferramentas passa no `sh -n`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Detectar o firewall da distribuição | Um host com `ufw` e `firewalld`, ou com `nftables` à mão, ficaria ambíguo. A escolha é de quem administra |
| `nftables` direto | Exigiria gerenciar uma tabela própria e conviver com as regras do `ufw` ou do `firewalld`, que também usam o `nftables` |
| Substituir as regras pelas geradas | Apagaria as regras de quem administra (VPN, monitoramento, backup). O ADR 0058 nunca sobrescreve |
| Ativar o firewall por padrão | Um `ssh_port` errado, ou uma regra que faltava, tiraria o acesso ao host. `activate` é uma decisão explícita |
| Baixar o node exporter do GitHub | Binário como root sem a assinatura do repositório da distribuição. O pacote vem de repositório assinado e recebe as atualizações de segurança |
| Node exporter escutando só numa interface | Mudar a configuração do pacote seria sobrescrever um arquivo da distribuição. O firewall limita quem chega à porta |

## Consequências

- **Positivas:**
  - um host novo fica com só o SSH e as portas do app abertas, com um comando;
  - as métricas do host chegam ao Prometheus sem ficar públicas.
- **Negativas e riscos:**
  - o node exporter só é instalado sozinho em distribuições com `apt-get`. Nas outras, o pacote é instalado à mão, e o bootstrap o habilita;
  - o `--bootstrap` nunca fecha uma porta. Uma regra antiga aberta demais continua lá, e a saída mostra só o que o bootstrap acrescentou;
  - o `firewalld` aplica as portas na zona padrão. Um host com interfaces em zonas diferentes precisa de ajuste à mão.
- **Fora deste incremento:** `nftables` e `iptables` diretos, fechar portas, rate limit no SSH (`ufw limit`) e o exporter de PostgreSQL.
- **Migração e compatibilidade:** seções novas e opcionais no `config/deploy.toml` e a flag `--accept-firewall`. O `--dry-run --json` ganha o campo `firewall`. O script de root recebe a porta SSH como `$1`, o que não muda nada para quem não usa `[onprem.firewall]`.
