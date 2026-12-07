# 0046. Jobs agendados: `#[job(cron = "…")]` e o agendador (M5.9)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0022](0022-jobs-no-banco.md), [ADR 0045](0045-unicidade-de-jobs.md), [docs/11](../11-deploy.md), [docs/16](../16-mensageria.md)

## Contexto

O ADR 0022 deixou o cron fora do M5.1. O docs/11 prevê um papel `scheduler`, "1 instância (com lock no banco por segurança)", que enfileira as tarefas recorrentes: limpeza, relatórios e sincronizações.

Um agendador que só funciona com uma instância é frágil:
- se o processo cai, nada roda;
- se dois sobem por engano (deploy, réplica a mais), cada horário roda duas vezes.

O framework já tem a fila no banco com enfileiramento transacional. Falta decidir quando enfileirar, de modo que vários processos não repitam um horário.

## Decisão

1. **`#[job(cron = "30 3 * * *")]`** num job que implementa `Default`. O agendador enfileira `Default::default()`: um job agendado não tem dados de entrada, e o que muda entre execuções vem do banco.
   - **Sintaxe:** cinco campos (`minuto hora dia mês dia-da-semana`), com `*`, números, intervalos `a-b`, passos (`*/15`, `a-b/2`, `a/2`) e listas. Também valem `@hourly`, `@daily` (`@midnight`), `@weekly`, `@monthly` e `@yearly` (`@annually`). Com o dia do mês e o dia da semana restritos, basta um, como no cron do Unix.
   - **Fuso:** UTC. O horário de verão pula ou repete horas locais, e o resultado mudaria com o fuso do servidor.
   - **Conferência na compilação:** uma expressão inválida, ou uma data que nunca acontece (`0 0 30 2 *`), é erro com `RORS-JOB-006`. Sem `Default`, o erro aponta para o `cron`.
   - **Conferência no boot:** num `JobDef` escrito à mão, a expressão é conferida de novo no boot (`RORS-JOB-006`).
2. **Crate `rors-cron`:**
   - sem dependências;
   - leitura e conferência das expressões, `next_after`, `latest_at_or_before` e `format_utc`;
   - usado pela macro na compilação, pelo `rors-jobs` em execução e pelo `rors-web` para mostrar horários.

   As crates de cron conhecidas trazem `chrono` e fusos que o framework não usa. O código cabe em um arquivo, testado contra uma busca minuto a minuto.
3. **Tabela `rors_job_schedules`** (`name` único, `last_run_at` em ms), criada por `rors::jobs::create_job_schedules_table(m)`. O `rors generate auth` a cria na migration da fila.
4. **Passada do agendador**, a cada início de minuto. Para cada job com `cron`, calcula o último horário até agora (`latest_at_or_before`) e, numa transação:
   - **primeira vez:** `INSERT … ON CONFLICT (name) DO NOTHING` registra o horário **sem enfileirar**. Um job novo, ou um deploy no meio do dia, não dispara o horário que já passou: o job espera o próximo;
   - **depois:** `UPDATE … SET last_run_at = horário WHERE name = ? AND last_run_at < horário`. Se mudou uma linha, enfileira o job na mesma transação. Só um processo consegue avançar o horário, então vários agendadores enfileiram cada horário uma vez só, sem lock nem eleição de líder;
   - **horários perdidos:** com o agendador parado por dias, a volta enfileira um job só, o do último horário. Não há reposição dos horários perdidos;
   - **memória por processo:** o horário já tratado de cada job fica guardado no processo, e uma passada sem horário novo não consulta o banco.
5. **Onde roda:**
   - no `worker`, por padrão, com a chave nova `jobs.scheduler_in_worker` (padrão `true`). Um job agendado declarado funciona sem outro processo, e vários workers não repetem horários. O mesmo vale para o worker do `serve` com `jobs.worker_in_server`;
   - no comando `scheduler` do binário da aplicação, que roda só o agendador. É o papel do docs/11, para quem prefere separar; com `jobs.scheduler_in_worker = true`, ele avisa que os workers também agendam;
   - sem jobs com `cron`, o agendador não faz nada.
6. **Falhas:**
   - sem a tabela, ou com o banco fora, a passada registra `RORS-JOB-007` no log e tenta de novo no minuto seguinte. O worker continua processando a fila;
   - a falha ao enfileirar desfaz a transação, e o horário fica para a próxima passada.
7. **Inspeção e testes:**
   - `jobs schedules [--json]` lista nome, fila, expressão, último horário enfileirado e próximo horário (UTC);
   - `TestApp::enqueue_scheduled_jobs_at(SystemTime)` roda uma passada num instante escolhido e devolve quantos jobs enfileirou;
   - a porta `JobsAdmin` ganha `schedule`, `enqueue_scheduled_at` e `schedules`, e o tipo `JobSchedule`.
8. **Fora deste incremento:**
   - fuso por job;
   - segundos no cron;
   - nomes (`MON`, `JAN`);
   - argumentos por agendamento;
   - reposição de horários perdidos;
   - agendamentos definidos em configuração;
   - jobs agendados no painel `/_rors`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Uma instância de `scheduler` com lock no banco (docs/11) | Um lock que expira dá dois agendadores ao mesmo tempo quando o primeiro trava, e sem expiração um processo morto segura o lock. O `UPDATE` condicional decide por horário, sem dono |
| Unicidade do ADR 0045 para não repetir o horário | A chave é liberada quando o job termina: um agendador atrasado enfileiraria o mesmo horário de novo. O último horário precisa durar além do job |
| Agendamentos no `rors.toml` (`[jobs.schedule]`) | O nome do job e a expressão ficariam em dois lugares, sem conferência na compilação. A expressão junto do tipo é o que o agente lê e muda |
| Rodar os horários perdidos (backfill) | Um agendador parado por um dia enfileiraria 1440 cópias de um job de minuto em minuto. Tarefas recorrentes costumam olhar o estado atual, e uma execução basta |
| Disparar o horário que já passou na primeira vez | Todo deploy de um job novo rodaria na hora, fora do horário escolhido |
| Uma crate de cron do ecossistema | Traz `chrono` ou fusos, que o framework não usa, para um parser pequeno |

## Consequências

- **Positivas:**
  - tarefas recorrentes com a expressão conferida na compilação, sem processo novo e sem repetição com vários workers;
  - o agendador sobrevive à queda de qualquer processo.
- **Negativas e riscos:**
  - horários só em UTC;
  - a precisão é de cerca de um minuto, e o job ainda espera a vez na fila;
  - a primeira passada não roda o job: um job de `@monthly` recém-criado só roda no mês seguinte;
  - um job agendado que leva mais que o intervalo entre horários pode ter execuções sobrepostas. Combine com `unique_for` (ADR 0045) para evitar cópias na fila.
- **Migração e compatibilidade:**
  - crate novo `rors-cron`;
  - `JobDef` ganha o campo `recurring` (`Recurring`). Um `JobDef` escrito à mão precisa dele;
  - a porta `JobsAdmin` ganha três métodos obrigatórios, implementados pelo `rors-jobs`;
  - chave nova `jobs.scheduler_in_worker`; códigos novos `RORS-JOB-006` e `RORS-JOB-007`; comandos `scheduler` e `jobs schedules`;
  - aplicações existentes precisam de uma migration com `create_job_schedules_table` para usar `cron`.
