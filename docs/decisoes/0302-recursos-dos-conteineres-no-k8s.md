# 0302. Recursos dos contêineres no Kubernetes

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0232](0232-grupos-de-worker-no-k8s.md), [ADR 0300](0300-limites-de-replicas-do-web-no-k8s.md), [ADR 0301](0301-limites-de-replicas-do-worker-no-keda.md)

## Contexto

O `rors deploy k8s --eject kustomize` grava os mesmos recursos no contêiner do web e no de cada worker: pede 100m de CPU e 128Mi de memória, com limite de 512Mi de memória e sem limite de CPU (ADR 0224). Um app que gasta mais memória, ou um worker com jobs pesados, precisa de outros valores. Para mudar, era preciso editar o YAML gerado. Os ADRs 0300 e 0301 deixaram os recursos de fora.

## Decisão

1. **`--web-resources` e `--worker-resources`** trocam os recursos do contêiner do web e de todos os Deployments de worker (um por grupo, ADR 0232). O valor é `cpu=<n>m|<n>,memory=<n>Mi|<n>Gi,memory-limit=<n>Mi|<n>Gi`, como `cpu=250m,memory=256Mi,memory-limit=1Gi`.
2. **Cada chave é opcional,** e a ausente fica com o padrão (100m, 128Mi e 512Mi). Sem a opção, nada muda.
3. **Sem limite de CPU,** como antes: o limite de CPU estrangula o processo mesmo com o nó ocioso, e o pedido já reserva a parte do app no agendamento.
4. **O valor é conferido antes de qualquer arquivo:**
   - só as três chaves, cada uma uma vez, separadas por vírgula, sem espaço;
   - a CPU em milicores (`250m`) ou núcleos inteiros (`2`), de 1m a 256 núcleos; sem fração (`1.5`), que tem a forma `1500m`;
   - a memória em `Mi` ou `Gi`, de 1Mi a 1024Gi;
   - números de até 6 dígitos, diferentes de zero;
   - o pedido de memória não passa do limite, que o Kubernetes recusaria só no `apply`. A conta vale depois dos padrões: `memory=1Gi` sozinho passa do limite padrão de 512Mi, e a mensagem pede para subir o `memory-limit` também.

   Um valor inválido sai com código 1 e uma mensagem que diz o formato, os padrões e os tetos.
5. **Fora deste incremento:**
   - recursos por grupo de worker (chegaram no [ADR 0314](0314-recursos-por-grupo-de-worker.md), com `<grupo>:` no `--worker-resources`);
   - recursos no `Job` da migração, que continua sem eles (chegaram no [ADR 0304](0304-recursos-do-job-da-migracao.md), os mesmos do web);
   - outras unidades (`k`, `M`, `G`, `Ti`) (chegaram no [ADR 0321](0321-unidades-de-memoria-no-k8s.md), com os oito sufixos de memória do Kubernetes) e o limite de CPU.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Três opções por componente (`--web-cpu`, `--web-memory`, `--web-memory-limit`) | Seis opções para um bloco só, e o par pedido-limite de memória ficaria espalhado |
| Forma posicional, `250m/256Mi/1Gi` | Quem lê o comando não sabe qual valor é o quê, e não dá para trocar só um |
| Aceitar toda quantidade do Kubernetes | A comparação do pedido com o limite e os tetos ficariam maiores que o ganho; `Mi` e `Gi` cobrem os casos comuns |
| Limite de CPU igual ao pedido (classe `Guaranteed`) | Estrangula o app em pico mesmo com o nó livre |

## Consequências

- **Positivas:**
  - os recursos saem do gerador, sem editar o YAML depois;
  - o erro de pedido acima do limite aparece no `rors`, não no `kubectl apply`.
- **Negativas:**
  - os grupos de worker com cargas diferentes recebem os mesmos recursos.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `resources_set_the_requests_and_the_memory_limit_of_the_web_and_of_every_worker` confere:
  - os recursos no web e nos Deployments de dois grupos de worker;
  - a chave ausente com o padrão e nenhum limite de CPU;
  - o padrão sem as opções;
  - dezenove valores recusados;
  - o pedido acima do limite recusado e o pedido igual ao limite aceito.
- **Num projeto gerado,** `--web-resources cpu=250m,memory=256Mi,memory-limit=1Gi` gravou o bloco no `deployment-web.yaml`, e os YAML gerados foram lidos sem erro. `--web-resources memory=1Gi` e `--worker-resources cpu=1.5` saíram com código 1 e a mensagem, sem criar arquivos.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o web com os recursos padrão;
  - o worker com os recursos padrão;
  - a chave repetida aceita;
  - o pedido acima do limite aceito;
  - sem o teto de CPU;
  - sem o teto de memória;
  - o zero aceito;
  - `Gi` lido como `Mi`.
