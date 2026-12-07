# 0032. `rors generate systemd`: unidades com hardening para VPS (M6.5)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0031](0031-rors-build.md)

## Contexto

O MVP pede deploy em VPS via SSH (docs/13 §13.3). O docs/11 pede que o binário rode como "binário puro com unidades **systemd** geradas (com hardening: `ProtectSystem`, `NoNewPrivileges`, usuário dedicado)".

O `rors build` já produz o pacote (ADR 0031). Falta o jeito de executá-lo no servidor. Uma unidade systemd escrita à mão costuma:
- rodar como root;
- não ter sandbox;
- guardar segredos em `Environment=`, visível para qualquer usuário com `systemctl show`;
- não dar tempo para o desligamento gracioso.

O `rors deploy onprem` (envio por SSH e troca de release) depende de saber como o serviço é instalado e reiniciado. Por isso as unidades vêm primeiro.

## Decisão

1. **`rors generate systemd [--path /srv/<app>] [--dry-run] [--json]`** cria três unidades em `deploy/systemd/`:
   - `<app>.service` (`serve`) e `<app>-worker.service` (`worker`), que rodam a release ativa (`<path>/current`);
   - `<app>-migrate.service` (`db migrate`, `Type=oneshot`, sem `[Install]`, prazo de 15 min), que roda a release que o deploy está instalando (`<path>/next`), antes da troca ([ADR 0033](0033-deploy-onprem.md)).
   - Nunca sobrescreve: se uma das três existe, nada é gravado.
   - `--path` é a pasta de instalação. Ela precisa ser absoluta, sem `..`, e só com letras, dígitos, `/`, `_`, `-` e `.`, porque vai para a unidade sem aspas.
2. **Layout no servidor**, comentado no topo de cada unidade:
   - `<path>` e `<path>/releases`, do usuário do SSH (`deploy` nos exemplos), com uma pasta por release e o pacote do `rors build`;
   - `<path>/current`, um link para a release ativa, e `<path>/next`, para a que está sendo instalada;
   - um `sudoers` que só permite ao usuário do SSH `systemctl start <app>-migrate.service` e `systemctl restart` de `<app>.service` e `<app>-worker.service`;
   - `/etc/<app>/env` (`0600`, dono root) com os segredos, lido por `EnvironmentFile=`. Sem o arquivo, o serviço não sobe;
   - `/var/lib/<app>` (`StateDirectory=`, `0700`) para dados graváveis, como um SQLite.
3. **Execução:**
   - `User=` e `Group=` com o nome do app, um usuário de sistema sem shell;
   - `RORS_ENV=production`, `RORS_ROOT` e `WorkingDirectory` em `<path>/current`;
   - `Restart=on-failure`;
   - `KillSignal=SIGTERM` com `TimeoutStopSec=30`, acima do `server.shutdown_timeout` padrão (10 s), para o desligamento gracioso e o `/ready` em `503` (ADR 0029);
   - `UMask=0077` e `LimitNOFILE=65536`.
4. **Hardening:**
   - `NoNewPrivileges`, `CapabilityBoundingSet=` vazio, `ProtectSystem=strict` e `ProtectHome`;
   - `PrivateTmp`, `PrivateDevices` e as proteções de kernel, cgroups, relógio e hostname;
   - `ProtectProc=invisible` com `ProcSubset=pid`;
   - `RestrictNamespaces`, `RestrictSUIDSGID`, `RestrictRealtime`, `LockPersonality`, `MemoryDenyWriteExecute` e `RemoveIPC`;
   - `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`;
   - `SystemCallFilter=@system-service` sem `@privileged` e `@resources`, só na arquitetura nativa.
   - Sem capabilities, a porta precisa ser 1024 ou maior. O comentário recomenda um proxy na frente.
5. **Fora deste incremento:**
   - o `--bootstrap` (preparar o host);
   - o `rors-proxy`;
   - `scheduler`;
   - o socket activation.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `DynamicUser=yes` | Muda o UID a cada início, o que complica arquivos fora do `StateDirectory` e o `ssh` do deploy. Um usuário de sistema fixo é o que o docs/11 pede |
| Segredos em `Environment=` na unidade | Ficam legíveis por qualquer usuário com `systemctl show`. O `EnvironmentFile` em `0600` não |
| `EnvironmentFile=-` (opcional) | Sem o arquivo, o serviço subiria sem `RORS__DATABASE__URL` e falharia mais tarde. Exigir o arquivo falha cedo |
| Migrar com `sudo systemd-run` | Um `sudo` que aceita `systemd-run` com argumentos equivale a root. A unidade `migrate` deixa o `sudo` restrito a três comandos fixos |
| Uma unidade só, com o worker no `serve` | Os papéis escalam e reiniciam de forma diferente (docs/11 §11.1). O worker fica numa unidade que só é ligada se houver jobs |
| `SystemCallFilter` mais restrito | `@system-service` é a lista que o systemd mantém para serviços comuns. Uma lista própria quebraria em versões novas do Tokio ou da libc |

## Consequências

- **Positivas:**
  - o serviço roda sem root, sem capabilities e com a maior parte do sistema somente leitura;
  - os segredos ficam fora da unidade;
  - o mesmo layout (`releases/`, `current` e `next`) serve ao `rors deploy onprem`.
- **Negativas e riscos:**
  - o hardening pode bloquear uma dependência que precise de algo fora do `@system-service`. O erro aparece no `journalctl` como `EPERM`, e o comentário da unidade diz que o arquivo é do projeto;
  - a verificação local roda como usuário comum (`systemd-run --user`), que não aplica `CapabilityBoundingSet`, `PrivateDevices`, `ProtectKernelModules`, `ProtectKernelLogs` nem `ProtectClock`. As demais diretivas foram aplicadas, e o `examples/hello` subiu, migrou, respondeu e parou com elas.
- **Migração e compatibilidade:** comando novo; o `AGENTS.md` de projetos novos ganhou a linha "Servidor Linux (systemd)".
