# 0022. Jobs em segundo plano com a fila no banco (M5.1)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/16 §16.1](../16-mensageria.md#161-três-mecanismos-três-propósitos), [docs/03 §3.6](../03-arquitetura-interna.md#36-equivalentes-dos-recursos-amados-do-rails), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0008](0008-schema-e-sql-verificado.md), [ADR 0019](0019-sessoes-no-banco.md)

## Contexto

O MVP (docs/13 §13.3) pede o `rors-jobs` com a fila no banco. O docs/16 separa jobs (trabalho assíncrono da própria aplicação: e-mail, relatório) de eventos e de mensageria entre sistemas. O docs/03 descreve `#[derive(Job)]`, `impl Perform` e o enfileiramento na transação da action: um job só existe se a transação fizer commit.

O framework já tem o que a fila precisa: `Db`/`Tx` para SQLite e PostgreSQL, migrations em Rust e o `sql!` com o mesmo executor dos Records. O reset de senha, o próximo passo da autenticação (ADR 0020), depende do envio de e-mail, e o envio de e-mail depende de jobs.

## Decisão

1. **Crate `rors-jobs`, reexportado em `rors::jobs`** e ligado às features `sqlite` e `postgres` do `rors`. O `rors-web` não depende dele: os comandos usam a porta `JobsAdmin` do `rors-core`, como o `db …` usa a `DatabaseAdmin` (ADR 0003).
2. **API:**

   ```rust
   #[derive(Job, Serialize, Deserialize)]
   #[job(queue = "mailers", max_attempts = 5)]          // os dois são opcionais
   pub struct SendWelcome { pub user_id: i64 }

   impl Perform for SendWelcome {
       async fn perform(self, ctx: Ctx) -> Result<(), JobError> { /* … */ Ok(()) }
   }

   SendWelcome { user_id }.enqueue(&mut tx).await?;     // ou `&ctx.db()`
   SendWelcome { user_id }.enqueue_in(Duration::from_secs(60), &db).await?;
   ```

   - `#[job(name, queue, max_attempts)]`. Os padrões são o nome do tipo, a fila `default` e 5 tentativas. Valores inválidos são erro de compilação.
   - `enqueue` recebe `&Db` ou `&mut Tx`. Com `&mut Tx`, o job só fica visível depois do commit.
   - O payload é o JSON do struct, até 64 KiB (`MAX_PAYLOAD_BYTES`): jobs levam ids, não documentos.
   - `JobError` recebe qualquer erro com `Display` por `?`. A mensagem vai para o log e para `last_error` (até 2000 caracteres).
   - `.jobs()` no `AppBuilder`, depois de `.database()`. Sem banco, o boot falha (`RORS-JOB-003`).
   - A tabela é criada por `rors::jobs::create_jobs_table(m)` numa migration da aplicação, como em `create_sessions_table` (ADR 0019).
3. **Tabela `rors_jobs`.** Um job pendente é uma linha. As colunas guardam fila, nome, payload, tentativas, `run_at`, a reserva (`locked_at`, `locked_by`), o último erro e `failed_at`. Os tempos ficam em milissegundos desde 1970, em `bigint`: o mesmo tipo e a mesma comparação nos dois bancos.
   - **Reserva:** um único `UPDATE … WHERE id = (SELECT … ORDER BY run_at, id LIMIT 1) RETURNING`. No PostgreSQL, a subconsulta usa `FOR UPDATE SKIP LOCKED`, e vários workers não disputam a mesma linha. No SQLite, o `UPDATE` é atômico. A reserva também incrementa `attempts`.
   - **Sucesso:** a linha é apagada.
   - **Falha:** erro devolvido, pânico (o job roda numa tarefa própria), prazo `jobs.timeout` estourado, payload ilegível ou nome sem job registrado no binário. O job volta com `run_at` adiado em 2^tentativas segundos (até 1 h, mais até 25% de variação). Na última tentativa, recebe `failed_at` e fica na tabela para inspeção.
   - **Job bloqueante:** código síncrono ignora o cancelamento pelo prazo. Se a tarefa não parar em 1 s depois do `abort`, o worker mantém a reserva e o lugar na concorrência até ela terminar de fato, e só então grava a falha. Liberar antes poria uma segunda cópia para rodar junto. A documentação de `Perform` manda usar `spawn_blocking`.
   - **Mensagens de erro:** cortadas em 2000 caracteres antes do log e do banco. Um payload ilegível registra só a categoria e a posição do erro, nunca trechos do payload. `jobs failed` escapa caracteres de controle antes de imprimir.
   - **Worker que caiu:** um job reservado há mais de `jobs.lock_timeout` volta a ser reservável. Se já tinha usado a última tentativa, é dado como falho sem rodar de novo. A conclusão e a falha só gravam se a reserva ainda é do mesmo worker.
4. **Entrega "pelo menos uma vez".** Um job pode rodar mais de uma vez: quando o worker cai depois do trabalho e antes de apagar a linha, ou quando o prazo estoura depois de um efeito já gravado. Jobs precisam ser idempotentes, e a documentação diz isso.
5. **Configuração `[jobs]`** (deixa de ser seção reservada):

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `jobs.queues` | `["default", "mailers"]` | Filas do worker, em ordem de prioridade (`mailers` desde o ADR 0023) |
   | `jobs.concurrency` | `5` | Jobs simultâneos por processo (1 a 256) |
   | `jobs.poll_interval` | `"1s"` | Espera entre consultas com as filas vazias (10 ms a 1 min) |
   | `jobs.timeout` | `"5m"` | Prazo de uma execução |
   | `jobs.lock_timeout` | `"30m"` | Tempo até um job travado voltar à fila; precisa ser maior que `timeout` |
   | `jobs.worker_in_server` | `false` | O `serve` também roda um worker |
   | `jobs.shutdown_timeout` | `"20s"` | No desligamento, quanto esperar os jobs em execução (até 1 h). Depois, eles são interrompidos e voltam à fila prontos, sem gastar a tentativa |

   Valores fora da faixa impedem o boot (`RORS-JOB-001`), assim como dois jobs com o mesmo nome (`RORS-JOB-002`).
   - Quando o worker inicia, ele avisa se `jobs.concurrency` não é menor que `database.pool.max_connections`: jobs que usam o banco esgotariam as conexões, e as requisições também, com `jobs.worker_in_server`.
   - Um job numa fila fora de `jobs.queues` gera um aviso quando o worker inicia. Não é erro, porque um deploy pode ter workers dedicados a filas diferentes.
6. **Linha de comando da aplicação:**
   - `worker`: processa as filas até Ctrl+C ou SIGTERM e espera os jobs em andamento antes de sair;
   - `jobs status [--json]`, `jobs failed [--json]`, `jobs retry <id>` e `jobs discard <id>`;
   - com `jobs.worker_in_server = true`, o `serve` sobe um worker no mesmo processo, e os dois param juntos. Sem `.jobs()`, o `serve` e o `config check` falham com `RORS-JOB-003`.
7. **Testes:** `TestApp::perform_jobs()` executa agora, um por vez, os jobs vencidos de todas as filas e devolve quantos deram certo e quantos falharam.
8. **Fora deste incremento:**
   - cron e jobs recorrentes, entregues no M5.9 ([ADR 0046](0046-jobs-agendados-cron.md));
   - unicidade (`unique_for`), entregue no M5.8 ([ADR 0045](0045-unicidade-de-jobs.md)), prioridades numéricas, entregues pelo [ADR 0080](0080-prioridade-de-jobs.md), e lotes;
   - métricas e spans;
   - painel em `/_rors`;
   - `rors g job`, entregue no M5.13 ([ADR 0050](0050-generate-job.md));
   - ferramenta `jobs_status` no MCP;
   - adaptador Redis;
   - limpeza automática dos jobs falhos.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Redis ou um broker como fila padrão | Mais uma peça para operar, e o job não entra na transação da action. O docs/16 deixa os brokers para a mensageria entre sistemas |
| `#[job(retries = 5, backoff = "exponential")]`, como no rascunho do docs/03 | "Tentativas" conta a execução original e evita a dúvida entre 5 e 6 execuções. A espera exponencial é a única oferecida, então não precisa de opção |
| `JobCtx` próprio | O `Ctx` da aplicação já dá acesso ao banco e aos serviços. Um tipo novo só seria útil com metadados (tentativa, id), que podem entrar depois sem quebrar a assinatura |
| Datas como `timestamp` do banco | `NOW()` e a aritmética de datas mudam entre SQLite e PostgreSQL. Milissegundos em `bigint` dão o mesmo SQL nos dois |
| Apagar os jobs que esgotaram as tentativas | Perderia a causa da falha. `jobs failed`, `retry` e `discard` deixam a decisão com quem opera |
| Configuração em `config/jobs.toml`, como no docs/06 | As outras seções do framework ficam nas camadas de `rors.toml` e `config/<env>.toml`; um arquivo à parte seria outra regra a aprender |

## Consequências

- **Positivas:**
  - trabalho assíncrono sem infraestrutura nova, enfileirado na transação da action;
  - o mesmo código no SQLite e no PostgreSQL. Os testes do `examples/hello` rodam nos dois quando `RORS_TEST_POSTGRES_URL` está definida, inclusive dois workers disputando a mesma fila sem repetir jobs;
  - falhas visíveis e recuperáveis pela linha de comando.
- **Negativas e riscos:**
  - a fila no banco tem limite de vazão menor que um broker: cada job custa algumas escritas;
  - no SQLite, os workers de processos diferentes disputam o lock de escrita do arquivo. Serve para desenvolvimento e cargas pequenas;
  - no SQLite em memória (testes), escritas concorrentes falham na hora ("database table is locked"). Testes com worker concorrente usam arquivo;
  - um job renomeado com linhas pendentes fica sem dono e falha com uma mensagem clara (`RORS-JOB-004`). Use `#[job(name = "…")]` para manter o nome antigo.
- **Migração e compatibilidade:**
  - `[jobs]` era seção reservada e aceitava qualquer chave; agora chaves desconhecidas nela são erro (`RORS-CFG-001`);
  - nada muda para aplicações que não chamam `.jobs()`.
