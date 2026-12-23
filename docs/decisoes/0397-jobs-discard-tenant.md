# 0397. `jobs discard --tenant N` na CLI do app

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0396](0396-jobs-do-tenant-removido.md), [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0022](0022-jobs-no-banco.md), [docs/07](../07-cli.md)

## Contexto

O [ADR 0396](0396-jobs-do-tenant-removido.md) deu ao código do app o `rors::jobs::discard_tenant_jobs`, para apagar a fila de um tenant na transação que o remove. Falta o caminho da operação: um tenant removido antes dessa função existir, ou removido por fora do app, deixa jobs na fila. Hoje, para apagá-los, alguém teria de escrever SQL à mão contra a `rors_jobs`.

## Decisão

1. **`<app> jobs discard --tenant <id>`** apaga todos os jobs do tenant, com a mesma regra da função: pendentes, agendados, falhos e em execução. O comando imprime quantos apagou (`✔ 2 jobs do tenant 4 apagados`, ou `✔ nenhum job do tenant 4 na fila`).
2. **A porta `JobsAdmin` ganha `discard_tenant(tenant)`**, com um padrão que **recusa**. Uma implementação da porta que não conhece tenants não quebra ao compilar e não diz que apagou o que não apagou. O `rors-jobs` a implementa com `discard_tenant_jobs`.
3. **O `--tenant` só vale nessa forma.** Com outros argumentos (`jobs discard 5 --tenant 4`) ou em outro comando, a CLI recusa com código `2`. Sem isso, um `--tenant` que sobrasse seria ignorado, e a operação destrutiva errada rodaria.
4. **O id precisa ser um inteiro maior que zero**, como os ids de `jobs retry` e `jobs discard <id>`.
5. Sem a coluna `tenant_id`, o erro é o `RORS-JOB-011` da função, e o comando sai com `1`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Subcomando próprio (`jobs discard-tenant <id>`) | Mais um verbo para a mesma ação. `jobs discard` já é o verbo de apagar, e o `--tenant` diz o alvo. |
| Pedir confirmação interativa | A CLI do app roda em scripts e no CI, e nenhum outro comando dela pergunta. O comando diz quantos apagou, e o `jobs status` mostra o que ficou. |
| Método obrigatório na porta, sem padrão | Quebraria quem implementa `JobsAdmin` fora do framework. |

## Consequências

- `JobsAdmin` ganha um método com implementação padrão. Não quebra quem implementa a porta.
- A CLI do app ganha a opção `--tenant`, aceita só em `jobs discard`.

## Fora deste incremento

- `jobs failed --tenant N` (chegou no ADR 0398) e o `jobs status` por tenant.
