# 0315. Limites de réplicas por grupo de worker no KEDA

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0225](0225-keda-no-worker.md), [ADR 0232](0232-grupos-de-worker-no-k8s.md), [ADR 0301](0301-limites-de-replicas-do-worker-no-keda.md), [ADR 0314](0314-recursos-por-grupo-de-worker.md)

## Contexto

Com `--keda`, cada grupo do `--worker` tem o seu `ScaledObject`, que conta só as filas do grupo (ADR 0232). O `--worker-replicas` (ADR 0301) dava os mesmos limites a todos os grupos. Um grupo de relatórios em lote pode crescer até 100 réplicas de madrugada, e um grupo de pagamentos que fala com um serviço externo limitado não pode passar de 5. O ADR 0314 trouxe os recursos por grupo e deixou os limites de réplicas de fora.

## Decisão

1. **O `--worker-replicas` passa a ser repetível, com a regra do `--worker-resources` (ADR 0314):**

   ```text
   rors deploy k8s --eject kustomize --keda --worker critico=critical --worker lote=batch \
     --worker-replicas 2-30 --worker-replicas lote:1-100
   ```

   - sem prefixo, vale para todo worker, como antes; no máximo um;
   - com `<grupo>:`, vale só para o `ScaledObject` desse grupo do `--worker`; no máximo um por grupo;
   - o grupo que o `--worker` não declara é recusado, e as regras do valor são as do ADR 0301 (mínimo a partir de 1, máximo até 1000).
2. **O comentário do `keda.yaml`** continua com os limites de todo worker e, quando algum grupo tem os seus, diz quais: `# Com limites próprios (--worker-replicas <grupo>:…, ADR 0315): lote.`
3. **Uma regra só para os dois:** o `--worker-resources` e o `--worker-replicas` leem o prefixo pela mesma função, com as mesmas mensagens de erro.
4. **Fora deste incremento:** os recursos e as réplicas por grupo nas unidades do systemd.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Os limites dentro do `--worker` (`lote=batch;1-100`) | O mesmo motivo do ADR 0314: duas listas na mesma opção |
| Limites por grupo também sem `--keda` | Sem o KEDA, cada worker tem uma réplica fixa e não há limites a trocar |

## Consequências

- **Positivas:**
  - cada grupo escala dentro do que o seu trabalho permite.
- **Negativas:**
  - o `--worker-replicas` repetível deixa de ser uma opção de valor único; quem a montava em script com um valor continua igual.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `worker_replicas_can_be_set_for_one_group` confere:
  - o `ScaledObject` do grupo com os seus limites e o outro com os de todo worker;
  - o comentário só quando algum grupo tem limites próprios;
  - a recusa de um grupo desconhecido, de um valor fora das regras com o nome do grupo, do grupo repetido, do valor sem prefixo repetido e do prefixo sem `--keda`.
- O `worker_replicas_set_the_limits_of_every_keda_worker` continua conferindo o valor sem prefixo.
- **Num projeto gerado** com `.jobs()` e PostgreSQL, o comando do item 1 gravou no `deploy/k8s/keda.yaml` o `ScaledObject` `genkeda-worker-lote` com `minReplicaCount: 1` e `maxReplicaCount: 100`, o `genkeda-worker-critico` com 2 e 30, e o comentário `# Com limites próprios (--worker-replicas <grupo>:…, ADR 0315): lote.`. Os YAML gerados foram lidos sem erro. Com `--worker-replicas lote:0-5`, a CLI recusou antes de gerar:
  ```text
  ✗ --worker-replicas lote: `0-5` inválido: use <min>-<max>, como 2-30, com o mínimo a partir de 1 (o agendador dos jobs com cron roda no worker: nunca zero) e o máximo até 1000
  ```
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o grupo com os limites de todo worker;
  - o comentário sempre presente;
  - o prefixo aceito sem `--keda`;
  - o erro sem o nome do grupo.
