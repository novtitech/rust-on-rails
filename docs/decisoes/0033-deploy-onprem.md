# 0033. `rors deploy onprem`: releases por SSH com migração, troca atômica e rollback (M6.6)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0029](0029-readiness.md), [ADR 0031](0031-rors-build.md), [ADR 0032](0032-unidades-systemd.md)

## Contexto

O MVP pede deploy em VPS via SSH, "inspirado no Kamal, sem exigir Kubernetes" (docs/11). As peças já existem:
- o `rors build` monta o pacote, com o SHA-256 de cada arquivo (ADR 0031);
- as unidades systemd rodam a release em `<path>/current` (ADR 0032);
- o `/ready` diz quando a release nova está pronta (ADR 0029).

Falta o comando que liga as peças. Hoje o deploy é feito à mão, com `scp`, `ln` e `systemctl`. Nesse caminho:
- um arquivo corrompido no envio só aparece no boot;
- uma migration que falha deixa o app numa release meio instalada;
- voltar atrás exige lembrar qual era a release anterior.

## Decisão

1. **`rors deploy onprem [--rollback] [--skip-build] [--skip-verify] [--json]`**, configurado em `config/deploy.toml`:

   | Chave de `[onprem]` | Padrão | O que faz |
   |---------------------|--------|-----------|
   | `hosts` | obrigatória | Destinos do `ssh` (`usuario@host` ou um `Host` do `ssh_config`), atualizados em ordem |
   | `path` | `/srv/<app>` | O mesmo do `rors generate systemd --path` |
   | `port` | `server.port` de produção | Porta do `/ready` no servidor |
   | `keep_releases` | `5` | Releases guardadas em cada host (de 1 a 50) |
   | `migrate` | `true` | Migrations no primeiro host, antes da troca |
   | `worker` | `false` | Reinicia também `<app>-worker.service` |
   | `ready_timeout` | `"60s"` | Espera pelo `/ready` (de 1 s a 10 min) |
   | `ssh_config` | — | Arquivo para `ssh -F`, por exemplo no CI |
   | `https` | detectado | `/ready` por HTTPS (`curl -k`, só no loopback). Ligado quando `server.tls.cert` está em `config/production.toml` ou no `rors.toml` |

   - Chaves desconhecidas são erro.
   - O arquivo fica fora do pacote: ele é da máquina que faz o deploy, não do servidor.
2. **Etapas em cada host.** O primeiro erro interrompe o host e os seguintes:

   | Etapa | Faz |
   |-------|-----|
   | `preflight` | Confere `tar`, `sha256sum`, `curl`, `sudo` e `systemctl`, que `<path>/releases` é gravável, e lê o `current` e as releases |
   | `upload` | `tar` local, enviado pelo `ssh` para um `tar -x` em `<path>/releases/<AAAAMMDDTHHMMSSZ>-<versão>`, criada com `mkdir`, que falha se a pasta já existe |
   | `verify` | `sha256sum` de cada arquivo no servidor, comparado ao `build-manifest.json`. Faltando, sobrando ou diferente, a pasta é apagada e nada muda |
   | `migrate` | Só no primeiro host e com `migrate = true`. Aponta `<path>/next` para a release e roda `sudo -n systemctl start <app>-migrate.service`. Se falha, o `current` não muda |
   | `switch` | `ln -sfn releases/<id> current.tmp` e `mv -Tf current.tmp current`: a troca é atômica |
   | `restart` | `sudo -n systemctl restart <app>.service` (e o worker, se configurado) |
   | `ready` | `curl` em `http://127.0.0.1:<port>/ready` até o `ready_timeout` |
   | `mark` | Cria `.rors-ok` na release nova, que passou no `/ready`, e na que estava ativa |
   | `prune` | Apaga as releases do `rors deploy` que nunca ficaram prontas e as prontas além de `keep_releases`. A ativa e a anterior nunca são apagadas, e uma falha aqui não desfaz o deploy |

   - Se `switch`, `restart` ou `ready` falham, o host volta para a release que estava ativa (`switch`, `restart` e `ready` de novo), e o erro diz se a volta deu certo. Uma release instalada à mão (`releases/v1`) também serve de volta.
   - Um envio interrompido ou que não confere com o manifest é apagado na hora. Uma release que falhou depois fica em `releases/` para diagnóstico, sem a marca, e o próximo `prune` a apaga.
   - `--rollback` vai para a release **pronta** (com `.rors-ok`) mais nova anterior à ativa, sem enviar nada nem migrar. Releases que falharam nunca são escolhidas. Se a escolhida não sobe, o host volta para a que estava ativa.
3. **Segurança dos comandos remotos:**
   - todo valor que entra num script (host, `path`, nome do app, id da release) é validado antes e vai entre aspas simples;
   - o host não pode começar com `-` e vem depois de `--`, para não virar opção do `ssh`;
   - nomes lidos do servidor (`ls` e `readlink`) só são usados se tiverem o formato de um id de release;
   - o `ssh` roda com `BatchMode=yes`: sem senha interativa, e um host desconhecido falha em vez de ser aceito;
   - o `sudo` necessário é só `systemctl start <app>-migrate.service` e `systemctl restart` das duas unidades (ADR 0032), com argumentos fixos. Por ele, o usuário do SSH não vira root;
   - **o usuário do SSH tem, na prática, os segredos do app:** ele envia o código que roda como o app, com o `/etc/<app>/env` carregado. A chave do deploy vale tanto quanto os segredos e o banco: uma chave só para isso, com `from=` no `authorized_keys`, CI protegido e revisão (CODEOWNERS) em `config/deploy.toml`. Um `ssh_config` no repositório também executa comandos (`ProxyCommand`) na máquina do deploy;
   - a saída remota mostrada no terminal perde os caracteres de controle, para que um servidor comprometido não mande sequências ANSI ao terminal.
4. **Fora deste incremento:**
   - `rors-proxy` e troca blue/green sem janela de indisponibilidade;
   - `--bootstrap` (preparar o host);
   - acessórios em contêiner e o modo Docker/Podman;
   - deploy em paralelo e canary;
   - o `smoke` e o `guard` de SLO do docs/11 §11.2.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `rsync` | Mais uma ferramenta nos dois lados. O `tar` existe em todo Linux, e o manifest com SHA-256 confere o resultado melhor que o checksum do `rsync` |
| Biblioteca SSH em Rust (`russh`) | Mais dependências e criptografia própria. O `ssh` do sistema já respeita o `~/.ssh/config`, os agentes, os bastions e as chaves de hardware de quem faz o deploy |
| Migrar com `sudo systemd-run` | Um `sudo` com `systemd-run` livre é root. A unidade `migrate` deixa o `sudo` com comandos fixos |
| Migrar em todos os hosts | As migrations são do banco, não do host. Rodar uma vez, antes da primeira troca, segue o docs/11 §11.2 |
| Trocar todos os hosts e depois reiniciar | Um erro deixaria todos na release nova. Um host por vez limita o estrago ao primeiro que falha |
| Ids de release só com a versão | Dois deploys da mesma versão colidiriam. A data na frente torna o id único e a ordem alfabética, cronológica |

## Consequências

- **Positivas:**
  - um comando leva o código do commit verificado ao servidor, com a integridade conferida e a volta automática;
  - o rollback é imediato, porque as releases anteriores continuam no disco;
  - o `--json` serve ao CI e a agentes.
- **Negativas e riscos:**
  - o reinício do `systemd` tem uma janela curta em que o app não atende. Zero downtime exige o `rors-proxy` ou um balanceador na frente;
  - as migrations rodam antes da troca, então a release anterior precisa funcionar com o schema novo (expand/contract, docs/04). O rollback não desfaz migrations;
  - não há trava contra dois deploys simultâneos no mesmo host;
  - o `/ready` é conferido em `127.0.0.1`. Com `server.tls.cert` em `config/production.toml` ou no `rors.toml`, a checagem usa HTTPS com `curl -k`, porque o certificado é do nome público. Se o certificado vem só de variável de ambiente no servidor, defina `https = true`.
- **Migração e compatibilidade:**
  - comando novo;
  - o `rors generate systemd` passou a gerar também `<app>-migrate.service`;
  - o `config/deploy.toml` não entra no pacote do `rors build`.
