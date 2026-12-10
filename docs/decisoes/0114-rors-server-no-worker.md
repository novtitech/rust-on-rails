# 0114. `rors server --no-worker`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0051](0051-rors-server-com-reinicio.md), [docs/07 `rors server`](../07-cli.md#rors-server)

## Contexto

A docs/07 planejava o `rors server` com o worker de jobs embutido e a opção `--no-worker`. O worker no processo do servidor já existe pela chave `jobs.worker_in_server`, que o `rors g job` grava no `config/development.toml`. Faltava desligá-lo numa execução sem editar a configuração, por exemplo para depurar um `<app> worker` à parte ou para reproduzir uma fila parada.

## Decisão

1. **`rors server --no-worker`** passa `RORS__JOBS__WORKER_IN_SERVER=false` à aplicação, também com `--no-watch`. Pela precedência da configuração, a variável vence os arquivos.
2. **Sem a opção, a CLI não passa nada:** vale o que a aplicação configurou. A CLI não liga o worker por conta própria, porque não sabe se a aplicação tem `.jobs()`: ligar sem jobs falharia com `RORS-JOB-003`.
3. A mensagem do `RORS-JOB-003` perdeu espaços de uma quebra de linha no literal; agora há um teste que a confere.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A CLI ligar o worker sempre | Uma aplicação sem `.jobs()` não subiria (`RORS-JOB-003`) |
| Opção `--no-worker` no `serve` da aplicação | O `serve` já lê a chave; uma segunda forma de desligar seria redundante |

## Consequências

- **Positivas:**
  - desligar o worker numa execução de desenvolvimento sem tocar nos arquivos.
- **Negativas e riscos:**
  - nenhum relevante; os jobs enfileirados esperam um worker.
- **Migração e compatibilidade:**
  - opção nova; nada muda sem ela.
