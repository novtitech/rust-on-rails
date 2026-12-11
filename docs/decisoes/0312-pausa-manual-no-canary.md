# 0312. Pausa manual no canary

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0237](0237-canary-com-argo-rollouts.md), [ADR 0306](0306-passos-do-canary.md)

## Contexto

O `--canary-steps` (ADR 0306) aceita só pausas com prazo, de 1 minuto a 24 horas. Terminada a última pausa, o Argo Rollouts promove a versão nova sozinho, se a análise dos SLOs não abortou. Um time que quer olhar a versão nova com 50% do tráfego e decidir a hora de ir a 100% não tinha como pedir isso, a não ser editando o YAML gerado. O Argo Rollouts já tem essa pausa: `pause: {}` espera, sem prazo, o `kubectl argo rollouts promote`.

## Decisão

1. **A pausa `manual` num passo do `--canary-steps`** gera `pause: {}`: `--canary-steps 10:5m,50:manual` vai a 10%, espera 5 minutos, vai a 50% e espera o `promote`.
2. **Qualquer passo pode ser `manual`,** não só o último. As regras dos pesos não mudam: de 1 a 99, sempre crescentes, até 10 passos.
3. **A análise dos SLOs continua ao fundo durante a pausa manual.** Um SLO estourado aborta o canary mesmo enquanto ele espera o `promote`.
4. **O comentário do `Rollout` gerado avisa** que um passo `manual` espera o `kubectl argo rollouts promote`. Sem passo manual, o comentário não muda.
5. **A palavra é exata,** em minúsculas. `Manual` e `manual5m` são recusados com a mensagem de uso, que passa a citar `manual`.
6. **Fora deste incremento:**
   - a divisão do tráfego pelo Ingress, pelo Gateway API ou por uma malha de serviço;
   - o blue/green do Argo Rollouts.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma opção `--manual-promotion` que torna manual a última pausa | Não cobre uma pausa manual no meio, e são duas opções para uma lista de passos |
| A pausa vazia (`50:`) | Um erro de digitação viraria uma pausa sem prazo |
| A pausa `0` ou `inf` | `0` parece "sem pausa", e nenhuma das duas diz o que o passo espera |

## Consequências

- **Positivas:**
  - a promoção manual sai do gerador, sem editar o YAML.
- **Negativas:**
  - um canary com pausa manual esquecida fica parado com parte do tráfego na versão nova até alguém promover ou abortar.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `a_manual_pause_waits_for_the_promotion_without_a_deadline` confere o `pause: {}` depois do peso, o comentário só com um passo manual e a recusa de `20:Manual`, `20:manual5m`, um passo manual seguido de peso menor e `manual:5m`. O `canary_steps_set_the_weights_and_the_pauses_of_the_rollout` continua conferindo as pausas com prazo.
- **Num projeto gerado** com SLOs, `rors deploy k8s --eject kustomize --rollouts --prometheus http://prometheus.monitoring:9090 --canary-steps 10:5m,50:manual` gravou no fim de `deploy/k8s/deployment-web.yaml`:
  ```yaml
        steps:
          - setWeight: 10
          - pause: {duration: 5m}
          - setWeight: 50
          - pause: {}
  ```
  Os YAML gerados foram lidos sem erro. Com `--canary-steps 20:Manual`, a CLI recusou antes de gerar, com a mensagem de uso que termina em `ou manual, que espera o promote`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `manual` lido como uma pausa de `0s`;
  - o passo manual gerado com `duration`;
  - o comentário sempre presente;
  - a mensagem de uso sem citar `manual`.
