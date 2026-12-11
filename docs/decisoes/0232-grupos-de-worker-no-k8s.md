# 0232. Grupos de worker no `rors deploy k8s`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0225](0225-keda-no-worker.md), [ADR 0231](0231-worker-queues.md), [docs/11 §11.1](../11-deploy.md#111-o-artefato-um-binário-vários-papéis)

## Contexto

O `rors deploy k8s` (ADR 0224) gera um Deployment de worker para todas as filas de `jobs.queues`. Com o KEDA (ADR 0225), ele escala pela soma delas. Quando uma fila é crítica, como pagamentos ou e-mails transacionais, ela divide réplicas com filas lentas. Uma rajada de relatórios atrasa os jobs urgentes, e a escala não consegue separá-las. O `--queues` da CLI do app (ADR 0231) já permite um processo por grupo de filas. Faltava o manifest.

## Decisão

1. **`--worker <nome>=<fila1,fila2>`**, repetível, troca o `deployment-worker.yaml` por um Deployment por grupo:
   - o arquivo é `deployment-worker-<nome>.yaml`, e o Deployment se chama `<app>-worker-<nome>`;
   - o componente é `worker-<nome>`, no Deployment, no seletor e no pod;
   - o processo roda `worker --queues <filas>`.

   Sem `--worker`, nada muda: um worker com as filas de `jobs.queues`.
2. **Com `--keda`, um `ScaledObject` por grupo**, que conta só as filas dele. Assim a rajada de uma fila escala só o seu grupo. A autenticação (`TriggerAuthentication`) é uma só. Com grupos, `jobs.queues` não entra na contagem.
3. **Entrada conferida antes de qualquer arquivo:**
   - o nome do grupo é um rótulo DNS de até 20 caracteres;
   - as filas seguem a regra do `rors-jobs`;
   - o comando aceita até 10 grupos, sem nome repetido;
   - cada fila pertence a um grupo só, porque duas fontes para a mesma fila dividiriam a contagem do KEDA e a ordem de atendimento;
   - sem `.jobs()` no app, o `--worker` é recusado.
4. **A `NetworkPolicy` sem entrada passa a valer para todo componente do app que não é o `web`** (`NotIn ["web"]`), em vez de listar `worker` e `migrate`. Os grupos ficam sem entrada sem outra mudança, e um componente novo nasce fechado.
5. **Fora deste incremento:**
   - limites de réplicas e de recursos por grupo (os mesmos limites de réplicas para todos os grupos chegaram no [ADR 0301](0301-limites-de-replicas-do-worker-no-keda.md), e os mesmos recursos no [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md));
   - um agendador separado dos workers;
   - grupos no `rors generate systemd`, que chegaram no [ADR 0233](0233-grupos-de-worker-no-systemd.md).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um Deployment por fila | Muitas filas pequenas virariam muitos Deployments; o grupo é a unidade de escala que a pessoa escolhe |
| Permitir a mesma fila em dois grupos | Dois workers disputando a fila e duas escalas contando os mesmos jobs |
| Manter a `NetworkPolicy` com a lista de componentes | Cada componente novo precisaria lembrar de entrar na lista; esquecer abriria a entrada |
| Ler os grupos de `config/deploy.toml` | Possível depois; o argumento cobre o caso sem criar uma seção nova |

## Consequências

- As filas críticas ganham réplicas e escala próprias.
- Cada grupo roda o agendador dos jobs com cron (`jobs.scheduler_in_worker`). Vários agendadores não repetem horários (ADR 0046).
- Os manifests foram conferidos como YAML, pela coerência entre seletores e rótulos e num projeto gerado. O KEDA e o `kubectl` não rodaram no desenvolvimento deste incremento.
