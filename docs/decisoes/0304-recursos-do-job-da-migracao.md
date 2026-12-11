# 0304. Recursos do Job da migração no Kubernetes

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md)

## Contexto

O `rors deploy k8s --eject kustomize` grava a migração num `Job` em `deploy/k8s/migrate/` (ADR 0224). O web e os workers pedem CPU e memória, e o ADR 0302 tornou esses valores configuráveis, mas o contêiner do `Job` saía sem `resources`. Num namespace com `ResourceQuota` de CPU ou de memória, o Kubernetes recusa um pod sem pedidos. A migração nunca rodava, e o deploy parava antes do web. Num cluster sem cota, o pod sem pedidos entra na classe `BestEffort`: é o primeiro a ser despejado quando o nó aperta, no meio da migração.

## Decisão

1. **O contêiner do `Job` da migração leva o mesmo bloco de recursos do web:** os padrões (100m de CPU, 128Mi de memória, limite de 512Mi), ou os do `--web-resources`.
2. **Sem opção nova.** A migração roda o mesmo binário, com a mesma configuração, e o boot do app é o que mais pesa nela. Quem aumenta a memória do web por causa do boot quer o mesmo na migração.
3. **Sem limite de CPU,** como no web (ADR 0302).
4. **Fora deste incremento:**
   - uma opção própria para a migração (`--migrate-resources`), para uma migração com carga de dados maior que o web (chegou no [ADR 0311](0311-recursos-proprios-da-migracao.md));
   - o `activeDeadlineSeconds` do `Job` (chegou no [ADR 0338](0338-prazo-do-job-da-migracao.md), com o `--migrate-timeout`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Sempre os padrões, sem seguir o `--web-resources` | Um app cujo boot precisa de 1Gi seria morto por falta de memória na migração, com o web funcionando |
| Os recursos do worker | O worker é dimensionado pelos jobs, não pelo boot; sem `.jobs()` ele nem existe |
| Uma opção `--migrate-resources` já agora | Uma terceira opção para o caso raro; o YAML gerado continua editável |

## Consequências

- **Positivas:**
  - a migração roda num namespace com `ResourceQuota`;
  - o pod da migração deixa de ser o primeiro despejado.
- **Negativas:**
  - um web com pedido grande reserva o mesmo para a migração, que dura pouco.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `the_migration_job_requests_the_resources_of_the_web` confere o bloco padrão no `Job`, o do `--web-resources` e um bloco só.
- **Num projeto gerado,** `rors deploy k8s --eject kustomize --web-resources cpu=250m,memory=256Mi,memory-limit=1Gi` gravou em `deploy/k8s/migrate/job.yaml`:
  ```yaml
            resources:
              requests:
                cpu: 250m
                memory: 256Mi
              limits:
                memory: 1Gi
  ```
  Os YAML gerados foram lidos sem erro.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `Job` sem recursos;
  - sempre os padrões;
  - os recursos do worker.
