# 0311. Recursos próprios do Job da migração

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md), [ADR 0304](0304-recursos-do-job-da-migracao.md)

## Contexto

O ADR 0304 deu ao `Job` da migração os mesmos recursos do web, e deixou de fora uma opção própria. O caso que faltava é o de uma migração que move muitos dados: um backfill, uma tabela reescrita, um índice grande. Ela precisa de mais memória que uma requisição do web. A única saída era aumentar o `--web-resources`, o que reserva essa memória em cada réplica do web, o tempo todo, para um `Job` que dura minutos.

## Decisão

1. **`rors deploy k8s --eject kustomize --migrate-resources cpu=1,memory=2Gi,memory-limit=4Gi`** troca os recursos do contêiner do `Job` da migração, no mesmo formato e com as mesmas regras do `--web-resources` (ADR 0302).
2. **Sem a opção, a migração segue o web,** como no ADR 0304, com os padrões ou com o `--web-resources`.
3. **A opção substitui os recursos do web como um todo.** A chave ausente no `--migrate-resources` fica com o padrão (100m, 128Mi e 512Mi), não com o valor do `--web-resources`. É a mesma regra das outras duas opções, e o bloco gerado depende só do que está escrito na opção.
4. **O valor inválido é recusado antes de gerar,** com o nome `--migrate-resources` na mensagem: o pedido de memória acima do limite, a quantidade zero e a unidade desconhecida.
5. **Fora deste incremento:** o `activeDeadlineSeconds` do `Job`. Uma migração sem transação (o `CREATE INDEX CONCURRENTLY` do PostgreSQL) morta no meio deixa o banco num estado que precisa de limpeza à mão, e o prazo certo depende do volume de dados de cada app.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Herdar do `--web-resources` a chave ausente | Duas opções para ler antes de saber o bloco gerado; as outras opções não fazem isso |
| Os recursos da migração em `rors.toml` | Os outros recursos do k8s são opções da CLI; o YAML gerado continua editável |
| Continuar só com o `--web-resources` | Reserva a memória da migração em cada réplica do web |

## Consequências

- **Positivas:**
  - uma migração pesada roda sem aumentar o web;
  - o padrão do ADR 0304 não muda.
- **Negativas:**
  - mais uma opção no `rors deploy k8s`.

## Verificação

- **Testes unitários** (`rors-cli/src/k8s.rs`):
  - `migrate_resources_replace_the_resources_of_the_web_only_in_the_job` confere o bloco do `--migrate-resources` no `Job`, o web com os seus recursos e a recusa de dois valores inválidos com o nome da opção;
  - `the_migration_job_requests_the_resources_of_the_web` continua conferindo que, sem a opção, o `Job` segue o web.
- **Num projeto gerado,** `rors deploy k8s --eject kustomize --web-resources cpu=500m,memory=1Gi,memory-limit=2Gi --migrate-resources cpu=1,memory=2Gi,memory-limit=4Gi` gravou em `deploy/k8s/migrate/job.yaml`:
  ```yaml
            resources:
              requests:
                cpu: 1
                memory: 2Gi
              limits:
                memory: 4Gi
  ```
  O `deployment-web.yaml` ficou com 500m, 1Gi e 2Gi, e os YAML gerados foram lidos sem erro. Com `--migrate-resources memory=4Gi,memory-limit=1Gi`, a CLI recusou antes de gerar:
  ```
  ✗ --migrate-resources `memory=4Gi,memory-limit=1Gi`: o pedido de memória (4Gi) passa do limite (1Gi); suba também o memory-limit
  ```
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `Job` com os recursos do web mesmo com a opção;
  - o valor inválido trocado pelos recursos do web, sem erro;
  - sem a opção, os padrões no lugar dos recursos do web.
