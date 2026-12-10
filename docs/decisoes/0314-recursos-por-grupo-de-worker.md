# 0314. Recursos por grupo de worker no Kubernetes

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0232](0232-grupos-de-worker-no-k8s.md), [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md), [ADR 0311](0311-recursos-proprios-da-migracao.md)

## Contexto

O `--worker <nome>=<filas>` separa os workers por grupo de filas, cada um num `Deployment` (ADR 0232). O `--worker-resources` (ADR 0302) vale para todos os grupos ao mesmo tempo. Os grupos existem justamente porque os jobs são diferentes: um grupo de relatórios em lote pede memória que um grupo de e-mails não usa. Com uma opção só, ou o grupo leve reservava a memória do pesado, ou o pesado era morto por falta de memória. O ADR 0302 deixou os recursos por grupo de fora.

## Decisão

1. **O `--worker-resources` passa a ser repetível:**

   ```text
   rors deploy k8s --eject kustomize --worker critico=critical --worker lote=batch \
     --worker-resources cpu=250m --worker-resources lote:cpu=2,memory=2Gi,memory-limit=4Gi
   ```

   - sem prefixo, vale para todo worker, como antes; no máximo um;
   - com `<grupo>:`, vale só para esse grupo do `--worker`; no máximo um por grupo.
2. **O do grupo substitui o de todo worker por inteiro.** A chave ausente fica com o padrão (100m, 128Mi e 512Mi), não com a do valor sem prefixo, como no `--migrate-resources` (ADR 0311): o bloco gerado depende só do que está escrito na opção do grupo.
3. **Um grupo que o `--worker` não declara é recusado,** com o próximo passo: declarar o grupo ou tirar o prefixo. Sem `--worker`, nenhum prefixo é aceito.
4. **O erro de formato nomeia o grupo** (`--worker-resources lote: …`), e as regras do valor são as do ADR 0302.
5. **Fora deste incremento:**
   - os limites de réplicas do KEDA por grupo (chegaram no [ADR 0315](0315-replicas-por-grupo-de-worker.md), com `<grupo>:` no `--worker-replicas`);
   - os recursos por grupo nas unidades do systemd.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Os recursos dentro do `--worker` (`lote=batch;cpu=2`) | Mistura duas listas com vírgula na mesma opção e muda um formato que já existe |
| Uma opção por grupo (`--worker-lote-resources`) | O clap não declara opções com nome dinâmico |
| A chave ausente herda do valor sem prefixo | Duas opções para ler antes de saber o bloco gerado; o ADR 0311 já escolheu o contrário |

## Consequências

- **Positivas:**
  - cada grupo reserva o que os seus jobs usam.
- **Negativas:**
  - o `--worker-resources` sem prefixo não completa o do grupo; quem quer a mesma CPU repete a chave.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `worker_resources_can_be_set_for_one_group` confere:
  - o grupo com os seus recursos e os outros com os de todo worker;
  - só o do grupo, com o padrão nas chaves ausentes e nos outros grupos;
  - a recusa de um grupo que o `--worker` não declara, também sem `--worker`;
  - a recusa do valor sem prefixo repetido e do grupo repetido;
  - o erro de formato e de limite com o nome do grupo.
- O `resources_set_the_requests_and_the_memory_limit_of_the_web_and_of_every_worker` continua conferindo o valor sem prefixo em todo grupo.
- **Num projeto gerado** com `.jobs()`, o comando do item 1 gravou `deploy/k8s/deployment-worker-lote.yaml` com 2 de CPU, 2Gi e limite de 4Gi, e `deployment-worker-critico.yaml` com 250m, 128Mi e 512Mi. Os YAML gerados foram lidos sem erro. Com `--worker critico=critical --worker-resources outro:cpu=1`, a CLI recusou antes de gerar:
  ```text
  ✗ --worker-resources `outro:cpu=1`: o grupo `outro` não está no --worker; declare-o com --worker outro=<filas> ou tire o prefixo para valer para todo worker
  ```
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o grupo com os recursos de todo worker;
  - o grupo desconhecido aceito;
  - o valor sem prefixo repetido aceito;
  - o grupo repetido aceito;
  - o erro sem o nome do grupo.
