# 0190. O papel `all`: tudo num processo

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0031](0031-rors-build.md), [ADR 0046](0046-jobs-agendados-cron.md), [ADR 0114](0114-rors-server-no-worker.md), [docs/11 §11.1](../11-deploy.md)

## Contexto

A docs/11 lista os papéis do binário (`serve`, `worker`, `scheduler`, `migrate`) e um `all` planejado, para apps pequenos: tudo num processo, escalando na vertical. Até aqui, quem queria isso combinava à mão:

- o `db migrate` antes de subir;
- o `serve` com `jobs.worker_in_server = true` num arquivo de configuração.

A chave do worker existe para o desenvolvimento e mistura a escolha do papel com a configuração do ambiente.

## Decisão

1. **`<app> all`**, em ordem:
   - **Migrations:** com banco configurado, aplica as pendentes como o `db migrate`, com a mesma saída. Uma falha encerra com o código do `db migrate`, sem subir o servidor.
   - **Servidor:** sobe como o `serve`, com o mesmo desligamento gracioso.
   - **Worker:** com `.jobs()`, roda no mesmo processo, qualquer que seja `jobs.worker_in_server`. Ele roda também o agendador dos jobs com `cron` quando `jobs.scheduler_in_worker` (o padrão) está ligado.
   - **Sem `.jobs()`:** o `all` é o `serve` com as migrations antes.
2. **O papel não muda a configuração.** O `serve` continua obedecendo `jobs.worker_in_server`, e o `all` só decide o que roda no processo. Filas, concorrência e o agendador seguem as chaves de `[jobs]`.
3. **Fora deste incremento:** o despacho do outbox (planejado com o próprio outbox) e uma réplica do `all` com eleição de líder. Várias instâncias de `all` já não repetem horários do agendador ([ADR 0046](0046-jobs-agendados-cron.md)), mas aplicam as migrations ao mesmo tempo; para escalar na horizontal, use os papéis separados.

## Alternativas consideradas

- **Só documentar `db migrate && serve` com `jobs.worker_in_server = true`:** são dois comandos e uma chave por ambiente, e a chave pensada para desenvolvimento passa a valer em produção.
- **Sem as migrations:** o papel ficaria a meio caminho de "tudo num processo", e o primeiro deploy subiria sem as tabelas.

## Consequências

- **Positivas:** um app pequeno roda com um comando só (`./loja all`), num container ou num serviço do systemd.
- **Negativas:** migrar no boot alonga a subida, e uma migration demorada atrasa o tráfego. Para releases com migrations pesadas, o papel `migrate` separado continua sendo o caminho.
