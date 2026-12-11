# 0338. Prazo do Job da migração no Kubernetes

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0304](0304-recursos-do-job-da-migracao.md), [ADR 0311](0311-recursos-proprios-da-migracao.md), [docs/11](../11-deploy.md)

## Contexto

O `rors deploy k8s --eject kustomize` grava a migração num `Job` em `deploy/k8s/migrate/` ([ADR 0224](0224-deploy-k8s-kustomize.md)). O `Job` saía sem prazo. O comentário dele sugere um `kubectl wait --timeout=10m`, mas esse prazo é só de quem espera: o pod continua rodando depois que o `kubectl wait` desiste.

Uma migração presa num lock do banco, como um `ALTER TABLE` esperando uma transação longa, ficava rodando indefinidamente e segurando o lock. Enquanto isso, um novo deploy apagava o `Job` e criava outro, que esperava o mesmo lock. O [ADR 0304](0304-recursos-do-job-da-migracao.md) deixou o `activeDeadlineSeconds` para depois.

## Decisão

1. **O `Job` da migração sai com `activeDeadlineSeconds`.** O padrão é 10 minutos (`600`), o mesmo prazo do `kubectl wait` que o arquivo já sugeria. Passado o prazo, o Kubernetes encerra o pod e marca o `Job` como falho (`DeadlineExceeded`). O `backoffLimit: 0` continua: uma migração não é repetida sozinha.
2. **`--migrate-timeout <prazo>` troca o padrão:** `<n>s`, `<n>m` ou `<n>h`, de 1 minuto a 24 horas, como as pausas do canary ([ADR 0306](0306-passos-do-canary.md)). Fora disso, a CLI recusa com a faixa aceita.
3. **O comentário do `kubectl wait` usa o mesmo prazo:** `--timeout=30m` com `--migrate-timeout 30m`. Assim quem espera e o `Job` desistem juntos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Continuar sem prazo | Uma migração travada segura o lock e o deploy sem limite; é o padrão que falha aberto |
| Um prazo maior por padrão (1 h) | Uma migração que passa de 10 minutos é exceção, e quem a tem sabe disso e configura; o padrão curto libera o lock antes |
| O `statement_timeout` do PostgreSQL na migração | Vale só para o PostgreSQL e por comando; o prazo do `Job` cobre o processo todo, inclusive o boot e o SQLite |

## Consequências

- **Positivas:**
  - uma migração travada termina como falha visível em no máximo o prazo, e o lock é solto com a conexão.
- **Negativas e riscos:**
  - uma migração longa e legítima que passa de 10 minutos agora falha. A saída é `--migrate-timeout`, ou editar o YAML gerado.
- **Migração e compatibilidade:**
  - o gerador não reescreve arquivos: um `deploy/k8s/` já gerado continua sem o prazo até ser gerado de novo ou editado.
- **Fora deste incremento:**
  - o prazo de cada comando SQL da migração (`statement_timeout`, `lock_timeout`; a espera por lock chegou no [ADR 0339](0339-lock-timeout-nas-migrations.md)).
