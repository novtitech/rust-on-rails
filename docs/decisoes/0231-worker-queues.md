# 0231. `--queues` na CLI do app

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0225](0225-keda-no-worker.md), [docs/11 §11.1](../11-deploy.md#111-o-artefato-um-binário-vários-papéis)

## Contexto

A docs/11 §11.1 mostra o papel `worker` como `./ecommerce worker --queues default,mailers`. Hoje as filas de um worker vêm só de `jobs.queues`, na configuração ou em `RORS__JOBS__QUEUES`. Separar workers por grupo de filas é o caso comum: um para `critical`, com mais réplicas, e outro para `default` e `mailers`. Isso exige variáveis de ambiente diferentes por processo, menos legíveis numa unidade systemd ou num Deployment do que um argumento.

## Decisão

1. **`--queues <a,b,…>`** é uma opção global da CLI do app, como `--port` e `--host`. Ela sobrescreve `jobs.queues` só no processo que a recebe: `<app> worker --queues critical,default`.
2. **Mesma validação de `jobs.queues`:** os nomes são separados por vírgula, sem os espaços das pontas, e passam pela regra do `rors-jobs` no boot (letras minúsculas ASCII, dígitos, `_` e `-`). Um nome inválido ou vazio (`a,,b`) impede o processo de subir, com a mensagem de `jobs.queues`. Sem o valor, a CLI recusa a opção.
3. **A ordem é a prioridade:** a mesma de `jobs.queues`, em que a primeira fila com jobs prontos é atendida antes.
4. **Fora deste incremento:** o `--queues` no `rors deploy k8s`, com um Deployment e um `ScaledObject` por grupo de filas, que chegou depois ([ADR 0232](0232-grupos-de-worker-no-k8s.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só `RORS__JOBS__QUEUES` | Funciona, mas esconde a intenção num ambiente; o comando com `--queues` diz o que o processo faz |
| `--queues` só no subcomando `worker` | A opção também vale para o `serve` com `jobs.worker_in_server` e para o `all`; global é coerente com `--port` e `--host` |
| Validar na CLI | A regra já existe no boot do `rors-jobs`; duas cópias divergiriam |

## Consequências

- Um worker por grupo de filas sai com um argumento: `worker --queues critical`.
- O `config show jobs.queues --queues …` mostra o valor efetivo do processo.
