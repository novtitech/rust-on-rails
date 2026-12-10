# 0300. Limites de réplicas do web no Kubernetes

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0236](0236-escala-do-web-por-rps.md)

## Contexto

O `rors deploy k8s --eject kustomize` escala o web de 2 a 10 réplicas, pelo HPA (ADR 0224) ou pelo `ScaledObject` do KEDA com `--rps` (ADR 0236). Um app com pico maior precisa de mais de 10 réplicas. Um app que precisa de folga desde o início quer mais de 2 no mínimo. Para mudar os limites, era preciso editar o YAML gerado, e o ADR 0236 deixou os limites configuráveis de fora.

## Decisão

1. **`--web-replicas <min>-<max>`** troca os limites do web, no HPA (`minReplicas`, `maxReplicas`) ou, com `--rps`, no `ScaledObject` (`minReplicaCount`, `maxReplicaCount`) e no comentário dele. Sem a opção, continua de 2 a 10.
2. **O valor é conferido antes de qualquer arquivo:**
   - o mínimo é pelo menos 2. O `PodDisruptionBudget` gerado mantém uma réplica no ar (`minAvailable: 1`). Com uma réplica só, a drenagem de um nó ficaria travada, e o app ficaria sem redundância;
   - o máximo vai até 1000 e não fica abaixo do mínimo. Mínimo igual ao máximo fixa as réplicas;
   - só `<dígitos>-<dígitos>`, sem sinal nem espaço.

   Um valor inválido sai com código 1 e uma mensagem que diz o formato e o motivo do mínimo.
3. **O worker não muda:** ele escala pela fila com o `--keda` (ADR 0225), com limites próprios.
4. **Fora deste incremento:**
   - os limites do worker no `--keda` (chegou no [ADR 0301](0301-limites-de-replicas-do-worker-no-keda.md));
   - os recursos (CPU e memória) configuráveis (chegaram no [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Duas opções, `--web-min` e `--web-max` | Duas opções para um par que sempre muda junto; o mínimo sozinho acima de 10 deixaria o máximo abaixo dele |
| Aceitar mínimo 1 | Uma réplica só, com o `PodDisruptionBudget` gerado, impede a drenagem do nó; o app perde redundância |
| Ler os limites de um arquivo de configuração | O gerador já recebe o resto pela linha de comando, e o YAML gerado continua editável |

## Consequências

- **Positivas:**
  - os limites do web saem do gerador, sem editar o YAML depois.
- **Negativas:**
  - um app que quer uma réplica só (um ambiente de teste) continua editando o YAML, e precisa tirar o `PodDisruptionBudget`.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `web_replicas_set_the_limits_of_the_hpa_and_of_the_keda_scaler` confere:
  - os limites no HPA e no `ScaledObject`, também no comentário;
  - o padrão sem a opção;
  - o mínimo igual ao máximo;
  - doze valores recusados.
- **Num projeto gerado,** `rors deploy k8s --eject kustomize --web-replicas 3-20` gravou o HPA com `minReplicas: 3` e `maxReplicas: 20`, e os YAML gerados foram lidos sem erro. `--web-replicas 1-5` saiu com código 1 e a mensagem, sem criar arquivos.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o HPA com os limites fixos;
  - o `ScaledObject` com o mínimo fixo;
  - o mínimo 1 aceito;
  - o máximo abaixo do mínimo aceito;
  - sem o teto de 1000.
