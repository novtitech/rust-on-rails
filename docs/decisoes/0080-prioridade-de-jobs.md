# 0080. Prioridade numérica de jobs: `#[job(priority = N)]`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0045](0045-unicidade-de-jobs.md), [docs/16](../16-mensageria.md), [docs/03](../03-arquitetura-interna.md)

## Contexto

O worker reserva os jobs de cada fila na ordem de chegada (`run_at`, depois `id`), e as filas na ordem de `jobs.queues` ([ADR 0022](0022-jobs-no-banco.md)). Para que um job urgente passe à frente dos comuns, hoje é preciso criar outra fila e pôr a fila antes em `jobs.queues`. O ADR 0022 deixou as prioridades numéricas para depois.

A coluna nova precisa chegar a aplicações que já têm a tabela `rors_jobs`, como a unicidade chegou ([ADR 0045](0045-unicidade-de-jobs.md)).

## Decisão

1. **`#[job(priority = N)]`**, com `N` de -100 a 100 e padrão 0, vira `Job::PRIORITY`. Fora da faixa, ou não inteiro, é erro de compilação.
2. **Dentro de cada fila, maior prioridade primeiro.** Entre os jobs prontos (`run_at` já passou), o worker reserva por `priority DESC`, depois `run_at` e `id`. As filas continuam na ordem de `jobs.queues`: a prioridade não passa um job à frente de outra fila. Um job agendado para depois (`enqueue_in`, espera entre tentativas) só disputa quando fica pronto.
3. **Coluna por migration separada:** `rors::jobs::add_job_priority(m)` acrescenta `priority` (`BIGINT`, padrão 0). Sem índice novo: a tabela só guarda os jobs pendentes e os falhos, e o índice `(queue, run_at)` continua filtrando a fila.
4. **Aplicações sem a coluna continuam funcionando.**
   - Um job com prioridade 0 é gravado sem citar a coluna.
   - O worker confere a coluna na primeira reserva. Sem ela, usa a ordem de chegada.
   - Um job com prioridade diferente de 0 sem a coluna falha ao enfileirar (`RORS-JOB-005`, com a migration que falta).
   - O worker e o `jobs run` também recusam começar se algum job registrado pedir prioridade (novo código `RORS-JOB-008`): sem isso, ele rodaria esses jobs fora de ordem sem avisar.
5. **`JobDef` ganha `priority`.** O tipo é detalhe de implementação das macros (`rors::__private::jobs`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só filas (`jobs.queues` em ordem) | Já existe e continua valendo, mas cada nível de urgência vira uma fila e uma linha de configuração em todos os workers |
| Menor número roda antes (como o Solid Queue) | "Prioridade 10" mais urgente que "prioridade 1" é a leitura comum; o sinal permite rebaixar um job (`-20`) sem mexer nos outros |
| Coluna em `create_jobs_table` | Aplicações com a tabela criada não a teriam; a migration separada segue o caminho da unicidade (ADR 0045) |
| Envelhecimento (prioridade que cresce com a espera) | Mais SQL em cada reserva para um problema que filas separadas já resolvem; fica para quando houver uso real |

## Consequências

- **Positivas:**
  - um job urgente passa à frente na mesma fila com um atributo, sem fila nova;
  - a migration é opcional para quem não usa prioridades.
- **Negativas e riscos:**
  - prioridade estrita pode deixar jobs de baixa prioridade esperando enquanto chegarem jobs mais urgentes. Para isolar volumes diferentes, use filas e workers separados;
  - a ordem de reserva é conferida uma vez por processo: depois de rodar a migration, reinicie os workers.
- **Migração e compatibilidade:**
  - sem mudança para quem não usa `priority`; para usar, crie a migration com `rors::jobs::add_job_priority(m)`.
