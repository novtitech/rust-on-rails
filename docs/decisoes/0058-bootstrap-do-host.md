# 0058. `rors deploy onprem --bootstrap`: preparar o host para o primeiro deploy

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md), [docs/07](../07-cli.md), [ADR 0032](0032-unidades-systemd.md), [ADR 0033](0033-deploy-onprem.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md)

## Contexto

O `rors deploy onprem` (ADR 0033) supõe um host já preparado. Os passos de preparação estão comentados no topo das unidades do `rors generate systemd` (ADR 0032):

- o usuário de sistema do app;
- `<path>` e `<path>/releases`, do usuário do deploy;
- `/etc/<app>/env` com `0600`;
- as unidades em `/etc/systemd/system`;
- a regra do sudoers do deploy;
- o `systemctl enable`.

Esses passos eram feitos à mão, como root, em cada host. Um erro numa regra do sudoers, por exemplo, só aparecia no deploy. O docs/11 previa o `--bootstrap`, e os ADRs 0032, 0033 e 0039 o deixaram para depois.

## Decisão

1. **`rors deploy onprem --bootstrap --admin <usuário> [--dry-run] [--accept-units <sha256>] [--json]`.**
   - Para cada host de `[onprem] hosts`, em ordem, conecta como `<admin>@<host>`. O `--admin` é root ou um usuário com `sudo` sem senha (`sudo -n`).
   - O usuário do deploy vem da parte `usuario@` do host. Um host sem ela, como um apelido do `ssh_config`, é recusado com a explicação.
   - O primeiro host que falha interrompe os seguintes.
2. **O repositório e o usuário do deploy são menos confiáveis que o root.** O que vem deles é conferido antes de rodar como root, conforme a revisão de segurança:
   - **Unidades:** só as de `deploy/systemd/` com os nomes exatos que o `rors generate systemd` gera para o alvo (`<app>.service` ou `<app>@.service`, `-worker`, `-migrate`). Precisam ser arquivos comuns, sem links. Outros arquivos da pasta não saem da máquina.
   - **Conteúdo das unidades:** as diretivas (as linhas que o systemd lê, sem comentários nem linhas em branco) precisam ser as geradas para este alvo. Assim, o cabeçalho com a versão do rors e comentários de quem administra podem mudar. Uma diretiva alterada, como um `User=root` ou um `ExecStartPre=+` vindos de um PR, é recusada até que quem roda a revise com `--dry-run` e aceite com `--accept-units <sha256>`. O valor é o SHA-256 das unidades mostrado pelo `--dry-run`. Ele vale só para o conteúdo revisado: um `git pull` entre a revisão e o bootstrap muda o hash, e o aceite é recusado.
   - **Caracteres de controle:** uma unidade com caractere de controle (fora quebra de linha e tab) é recusada. Uma sequência ANSI ou um `\r` apagaria linhas na tela de quem revisa.
   - **Envio:** as unidades vão dentro do próprio script, entre aspas simples, e o root as grava numa pasta própria de `mktemp -d`. Não há `tar`, nem links, nem arquivos extras.
   - **Nome do app:** vira usuário de sistema. Precisa servir para o `useradd` (minúsculas, até 32 caracteres) e não pode ser uma conta conhecida (`root`, `postgres`, `www-data`, `nobody`, `systemd-*`…). O usuário do deploy não pode ser root nem o do app.
   - **`[onprem] path`:** precisa ter dois níveis ou mais e ficar fora das pastas de sistema (`/etc`, `/usr`, `/var`, `/home`, `/root`, `/tmp`…). O root nunca entrega uma pasta dessas ao deploy.
3. **O script roda como root e é idempotente.** Pode rodar de novo a qualquer momento, e nunca sobrescreve nada:
   - **Pré-requisitos:** confere os comandos (`systemctl`, `sudo`, `useradd`, `usermod`, `install`, `visudo`, `id`, `cmp`, `getent`) e a existência do usuário do deploy. Criá-lo com a chave SSH continua manual, porque a chave é decisão de quem administra.
   - **Usuário do app:** cria o usuário de sistema, sem shell (`/usr/sbin/nologin`), se faltar. Um usuário existente só serve se tiver a pasta `<path>` e o shell `nologin`, ou seja, se for o que o bootstrap criou. Caso contrário, o script para.
   - **Pastas:** `<path>`, `<path>/releases` e, com o `rors-proxy`, `<path>/slots` (dono: o usuário do deploy, `0755`); `/etc/<app>` (`root`, `0750`).
     - São criadas com `mkdir -m` e `chown -h`, que não seguem links.
     - Um link no lugar de uma pasta é recusado. Sem isso, o deploy poderia trocar `releases` por um link para `/etc` e ganhar o dono dela no bootstrap seguinte.
     - Uma pasta existente nunca tem dono ou modo trocado: se difere, vira aviso, e no caso de `/etc/<app>` o script para.
   - **Segredos:** `/etc/<app>/env` vazio, com `0600`, só se não existir. O bootstrap nunca escreve segredos.
   - **Unidades:** instala em `/etc/systemd/system` as que faltam e roda `daemon-reload`. Uma unidade instalada que difere, ou que é um link (unidade mascarada), é mantida e aparece como aviso.
   - **Sudoers:** a regra é a mesma do cabeçalho das unidades, para o usuário do deploy real. Antes de ir para `/etc/sudoers.d/rors-<app>` (`0440`), passa por `visudo -cf`. Uma regra existente que difere é mantida, com aviso. Sem `/etc/sudoers.d`, o script falha; se o `/etc/sudoers` não o inclui, avisa.
   - **Ativação sem o `rors-proxy`:** `systemctl enable <app>.service`, mais o worker com `[onprem] worker = true`.
   - **Ativação com o `rors-proxy`:** nenhuma unidade `<app>@` é habilitada à mão (o deploy habilita a porta), e o usuário do deploy entra no grupo `rors-proxy`, se o grupo existir.
4. **Saída:**
   - cada linha diz o que aconteceu: `criar`, `ajustar`, `manter`, `habilitar` ou `aviso`;
   - o `--json` usa o relatório do deploy com `action: "bootstrap"` e, por host, `changes`;
   - o `--dry-run` mostra as unidades (marcando as que diferem das geradas) e o script de cada host, sem conectar. Com `--json`, traz `units` (`name`, `generated`, `content`), `units_sha256` e, por host, `ssh`, `deploy_user` e `script`;
   - antes de rodar como root, o `sudo -n` é conferido à parte, com mensagem própria. Erros do `systemctl enable` aparecem na saída.
5. **Fora deste incremento:**
   - firewall, que depende da distribuição (`ufw`, `firewalld`, `nftables`) e da rede de cada empresa (chegou, opcional, no [ADR 0065](0065-firewall-e-node-exporter-no-bootstrap.md));
   - logrotate, porque os logs vão para o journald, que tem rotação própria;
   - node exporter (chegou no [ADR 0065](0065-firewall-e-node-exporter-no-bootstrap.md));
   - a instalação do próprio `rors-proxy` e do certificado.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Usar o usuário do deploy com mais sudo | Daria ao deploy, de forma permanente, o poder de criar usuários e escrever no sudoers |
| Ansible ou cloud-init gerados | Ferramenta externa para cinco passos. Fica como opção para o `--eject` da infraestrutura como código (docs/11 §11.5) |
| Sobrescrever unidades e sudoers com a versão gerada | Apagaria ajustes de quem administra o host (limites, `Environment=` extra). O aviso mostra a diferença sem decidir por ela |
| Enviar `deploy/systemd/` por `tar` | Enviaria a pasta inteira, com links: um `deploy/systemd/sudoers -> /etc/sudoers` faria o root escrever no arquivo alvo. Embutir só as unidades conferidas elimina o problema |
| `install -d -o` nas pastas | Segue links e troca dono e modo de pastas que já existem |
| Criar o usuário do deploy com uma chave | A chave do deploy é segredo de quem administra, e cada empresa tem a própria forma de distribuí-la |

## Consequências

- **Positivas:**
  - o host fica pronto com um comando, e um segundo `--bootstrap` mostra o que divergiu;
  - a regra do sudoers é conferida pelo `visudo` antes de entrar em vigor.
- **Negativas e riscos:**
  - o `--admin` precisa de root no host durante o bootstrap;
  - o script supõe Linux com systemd e as ferramentas de usuário do `shadow` (`useradd`, `usermod`).
- **Migração e compatibilidade:** flags novas no `rors deploy onprem`. O relatório JSON ganha `changes`, que fica ausente quando está vazio.
