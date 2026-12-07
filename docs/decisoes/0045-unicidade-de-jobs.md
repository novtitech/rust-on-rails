# 0045. Unicidade de jobs: `#[job(unique_for = "…")]` (M5.8)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0043](0043-lint-de-migrations.md), [docs/03 §3.6](../03-arquitetura-interna.md#36-equivalentes-dos-recursos-amados-do-rails), [docs/16](../16-mensageria.md)

## Contexto

O ADR 0022 deixou a unicidade (`unique_for`) fora do M5.1. Sem ela, quem enfileira o mesmo trabalho várias vezes cria várias cópias na fila:
- uma action chamada de novo antes de o job rodar;
- dois pedidos simultâneos;
- um evento repetido.

Exemplos são recalcular um relatório, sincronizar um cadastro ou reenviar um resumo. Cada cópia roda, e o trabalho se repete.

A entrega continua "pelo menos uma vez": a unicidade evita cópias na fila, não torna o job idempotente.

## Decisão

1. **`#[job(unique_for = "10m")]`.**
   - A duração é um inteiro com unidade `s`, `m`, `h` ou `d`, de 1 s a 30 dias. Outro valor é erro de compilação.
   - Vira a constante `Job::UNIQUE_FOR: Option<Duration>`. O padrão é `None`, então um `impl Job` escrito à mão continua compilando.
2. **O que é "o mesmo job":** o mesmo nome e o mesmo JSON do payload. A chave é o SHA-256 dos dois, em hexadecimal, na coluna `unique_key`. O tamanho é fixo, cabe num índice e não guarda o payload de novo.
   - O JSON de um struct sai sempre na mesma ordem de campos. Um `HashMap` no payload não garante a ordem, e dois jobs iguais podem ganhar chaves diferentes.
3. **Por quanto tempo:**
   - `enqueue` grava `unique_until = agora + unique_for`, contado do enfileiramento e não do `run_at`;
   - enquanto um job igual estiver na tabela, pendente ou rodando, dentro do prazo, `enqueue` não cria cópia e devolve o id do job que já está lá;
   - a chave é liberada quando:
     - o job termina, porque a linha sai da tabela;
     - o job é dado como falho, porque um job falho não bloqueia uma cópia nova e continua em `jobs failed` para inspeção;
     - o prazo vence, mesmo com o job ainda na fila ou rodando, e uma cópia nova pode entrar.
4. **Sem disputa entre processos:** um índice único em `unique_key` decide. O `enqueue` de um job único faz, na mesma conexão ou transação:
   1. libera a chave vencida ou de um job falho (`UPDATE … SET unique_key = NULL`);
   2. `INSERT … ON CONFLICT (unique_key) DO NOTHING RETURNING id`;
   3. sem linha inserida, lê o id de quem tem a chave.

   - Se esse job terminar entre os passos 2 e 3, repete os três passos até três vezes. Sem decisão, devolve `RORS-JOB-005` pedindo nova tentativa.
   - Com `&mut tx`, a chave só vale para os outros depois do commit. Um rollback a desfaz junto com o job.
   - No PostgreSQL, uma inserção concorrente espera o commit da outra.
5. **Migration à parte: `rors::jobs::add_job_uniqueness(m)`.**
   - Acrescenta `unique_key` e `unique_until` (anuláveis) e o índice único.
   - O `create_jobs_table` não muda. Se mudasse, um banco novo criado pelas migrations antigas já teria as colunas, e a migration seguinte de uma aplicação existente falharia ao acrescentá-las.
   - O índice numa tabela existente dispararia o aviso `index_on_existing_table` do lint (ADR 0043). O próprio helper o aceita com o motivo: `rors_jobs` só guarda jobs pendentes e falhos, e a coluna nova está vazia.
   - O `rors generate auth` passa a chamar os dois na migration da fila, para que um projeto novo tenha a unicidade sem outra migration.
   - Sem as colunas, só os jobs com `unique_for` falham. A mensagem (`RORS-JOB-005`) indica a migration que falta, e os outros jobs seguem.
6. **Fora deste incremento:**
   - chave escolhida pelo job (só alguns campos);
   - unicidade "até começar a rodar";
   - substituir o job da fila pelo novo;
   - cron e jobs recorrentes;
   - prioridades numéricas.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Conferir com `SELECT` antes do `INSERT` | Dois processos leem "não existe" ao mesmo tempo e os dois inserem. O índice único decide no banco |
| Janela fixa no relógio (a chave inclui `agora / unique_for`) | Dois pedidos com um segundo de diferença, um de cada lado da virada da janela, criariam duas cópias |
| Payload inteiro como chave | O índice do PostgreSQL recusa valores grandes (até 64 KiB de payload), e o payload ficaria duplicado na linha |
| Pôr as colunas no `create_jobs_table` | Quebraria a migration de uma aplicação existente num banco novo (item 5) |
| `enqueue` devolver erro para a cópia | Quem enfileira quer que o trabalho aconteça, e ele vai acontecer. O id do job da fila deixa a chamada idempotente |

## Consequências

- **Positivas:**
  - um trabalho repetido vira um job só, sem disputa entre workers ou processos, nos dois bancos;
  - o `enqueue` de um job único é idempotente dentro do prazo e devolve o id do job da fila.
- **Negativas e riscos:**
  - quem chama não sabe se o job é novo ou o que já estava na fila: o id é o mesmo nos dois casos;
  - um job que roda além de `unique_for` pode ganhar uma cópia que roda junto;
  - um job único custa até três comandos a mais no banco.
- **Migração e compatibilidade:**
  - API nova: `Job::UNIQUE_FOR` (com padrão), `rors::jobs::add_job_uniqueness`, `EnqueueError::Unique` e `EnqueueError::Contended` (enum `non_exhaustive`). O `Conn` do `rors-record` passa a ser `Executor`, só para uso interno (`__private`);
  - aplicações existentes que quiserem `unique_for` precisam de uma migration com `add_job_uniqueness`;
  - nenhum código de erro e nenhuma chave de configuração nova.
