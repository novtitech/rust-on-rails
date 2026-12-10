# 0233. Grupos de worker no `rors generate systemd`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0032](0032-unidades-systemd.md), [ADR 0033](0033-deploy-onprem.md), [ADR 0058](0058-bootstrap-do-host.md), [ADR 0231](0231-worker-queues.md), [ADR 0232](0232-grupos-de-worker-no-k8s.md)

## Contexto

O ADR 0232 separou as filas em grupos de worker no Kubernetes e deixou de fora o `rors generate systemd`. Num servidor Linux, o problema é o mesmo: a `<app>-worker.service` atende todas as filas de `jobs.queues`, e uma rajada de uma fila lenta atrasa os jobs urgentes. O `--queues` da CLI do app (ADR 0231) já permite um processo por grupo. Faltavam as unidades, o sudo do deploy e o reinício no `rors deploy onprem`.

## Decisão

1. **`rors generate systemd --worker <nome>=<fila1,fila2>`**, repetível, troca a `<app>-worker.service` por uma unidade por grupo:
   - o arquivo é `deploy/systemd/<app>-worker-<nome>.service`;
   - o processo roda `worker --queues <filas>`;
   - a descrição diz o grupo, como `loja (jobs em segundo plano, grupo pagamentos)`.

   Sem `--worker`, nada muda. A validação é a do ADR 0232: nome de até 20 caracteres, filas pela regra do `rors-jobs`, até 10 grupos, sem nome repetido e cada fila num grupo só. O código passou para um módulo comum (`workers.rs`) usado pelos dois comandos.
2. **As unidades gravadas são a fonte dos grupos.** O `--bootstrap` e o `rors deploy onprem` leem `deploy/systemd/<app>-worker-<nome>.service` e tiram as filas do `ExecStart=… worker --queues …`, com a mesma validação. Uma unidade de grupo sem esse `ExecStart`, com filas inválidas ou que é um link faz o comando parar antes de qualquer conexão. Sem unidades de grupo, vale o worker padrão.
3. **Nomes exatos no sudo e no systemd:**
   - a regra do sudoers, no topo das unidades e no `--bootstrap`, lista um `systemctl restart <app>-worker-<nome>.service` por grupo, sem curingas;
   - o `--bootstrap` instala as unidades de grupo e, com `worker = true`, habilita cada uma;
   - o `rors deploy onprem` com `worker = true` reinicia cada grupo, com ou sem o `rors-proxy`.
4. **Fora deste incremento:**
   - um agendador separado dos workers;
   - remover a `<app>-worker.service` de um servidor que passou a usar grupos. O `--bootstrap` não apaga unidades, e essa precisa ser desabilitada à mão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Listar os grupos em `config/deploy.toml` | Duas fontes para o mesmo fato: a lista e as unidades poderiam divergir, e o sudoers liberaria nomes que não existem |
| Uma unidade modelo `<app>-worker@.service` com as filas na instância | As filas iriam no nome da instância, e o sudoers precisaria de curinga ou de um nome por combinação |
| Curinga no sudoers (`<app>-worker-*.service`) | No sudoers, `*` também casa espaços e liberaria outras unidades |

## Consequências

- **Positivas:**
  - o mesmo `--worker` serve o Kubernetes e o systemd;
  - o deploy reinicia exatamente as unidades geradas, e o sudo do usuário de deploy não ganha nada além delas.
- **Negativas:**
  - mudar os grupos exige gerar as unidades de novo, rodar o `--bootstrap` (o sudoers muda) e desabilitar à mão as que saíram;
  - o `rors deploy onprem` passa a ler `deploy/systemd/` mesmo sem `worker = true`. Uma unidade de grupo malformada interrompe o deploy.
- **Verificação:** a unidade gerada passou no `systemd-analyze verify`, que só reclamou do binário ausente na máquina de desenvolvimento. O comportamento num servidor real (o `enable` e o `restart` pelo sudo) é coberto pelos testes do script, não por uma execução num host.
