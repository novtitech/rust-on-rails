# 0301. Limites de réplicas do worker no KEDA

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0225](0225-keda-no-worker.md), [ADR 0232](0232-grupos-de-worker-no-k8s.md), [ADR 0300](0300-limites-de-replicas-do-web-no-k8s.md)

## Contexto

Com `--keda`, o `rors deploy k8s --eject kustomize` escala o worker pela fila, de 1 a 10 réplicas, num `ScaledObject` por grupo de filas (ADR 0225 e ADR 0232). Uma fila com rajadas maiores precisa de mais de 10 workers. Para mudar os limites, era preciso editar o YAML gerado. O ADR 0300 trouxe `--web-replicas` e deixou de fora os limites do worker.

## Decisão

1. **`--worker-replicas <min>-<max>`** troca o `minReplicaCount` e o `maxReplicaCount` de todos os `ScaledObject` do worker, também no comentário de cada um. Sem a opção, continua de 1 a 10.
2. **Só junto do `--keda`.** Sem o KEDA, o worker é um Deployment de réplica fixa e não há limite a trocar. A CLI recusa a opção sem `--keda` (código 2, pelo clap), e o gerador também recusa, para quem o chama sem passar pela CLI.
3. **O valor é conferido antes de qualquer arquivo,** pelo mesmo leitor do `--web-replicas`:
   - o mínimo é pelo menos 1. O agendador dos jobs com cron roda no worker (ADR 0224): com zero réplicas, nenhum job agendado dispararia enquanto a fila estiver vazia;
   - o máximo vai até 1000 e não fica abaixo do mínimo;
   - só `<dígitos>-<dígitos>`.

   Um valor inválido sai com código 1 e uma mensagem que diz o formato e o motivo do mínimo.
4. **Os mesmos limites para todos os grupos.** Um limite por grupo (`--worker critico=critical` com limites próprios) fica fora deste incremento, como os recursos (CPU e memória) configuráveis, que chegaram no [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md), os mesmos para todos os grupos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar mínimo 0 (escala a zero) | O agendador do cron roda no worker; com zero réplicas, os jobs agendados param |
| Limites por grupo já agora | Muda a sintaxe do `--worker`; o caso comum é um limite só, e o YAML gerado continua editável |
| Aceitar a opção sem `--keda` e ignorá-la | Uma opção que não faz nada esconde um erro de quem a escreveu |

## Consequências

- **Positivas:**
  - os limites do worker saem do gerador, sem editar o YAML depois;
  - o leitor de `<min>-<max>` é um só para o web e para o worker.
- **Negativas:**
  - grupos com cargas muito diferentes ainda recebem os mesmos limites.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `worker_replicas_set_the_limits_of_every_keda_worker` confere:
  - os limites nos `ScaledObject` de dois grupos, também no comentário;
  - o padrão sem a opção;
  - o mínimo igual ao máximo;
  - cinco valores recusados (`0-10`, `5-2`, `1-1001`, `a-3`, `3`);
  - a recusa sem `--keda`.
- **Num projeto gerado,** `--worker-replicas 2-5` sem `--keda` saiu com código 2 e a mensagem do clap; `--keda --worker-replicas 0-5` saiu com código 1 e a mensagem, sem criar arquivos.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `ScaledObject` com o mínimo fixo;
  - o mínimo 0 aceito;
  - a opção aceita sem `--keda`;
  - o web com o piso do worker;
  - o máximo abaixo do mínimo aceito.
