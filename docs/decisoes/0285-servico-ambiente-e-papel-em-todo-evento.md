# 0285. Serviço, ambiente e papel em todo evento do formato `json`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0283](0283-versao-e-commit-em-todo-evento.md), [ADR 0251](0251-versao-e-commit-no-inicio-do-worker.md), [ADR 0190](0190-papel-all.md), [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado)

## Contexto

O exemplo de linha de log do docs/10 traz em todo evento o serviço, o ambiente e o papel do processo, além da versão. O ADR 0283 pôs a versão e o commit na raiz de toda linha `json` e deixou os outros campos de fora. Num agregador com vários apps, ou com o servidor e o worker do mesmo app, uma linha de erro não dizia de onde vinha sem cruzar o host ou o processo.

## Decisão

1. **No formato `json`, toda linha leva também `service`, `env` e `role` na raiz,** junto de `service_version` e `commit`:
   - `service` é o `app.name` da configuração; vazio, fica de fora;
   - `env` é o ambiente do boot, o mesmo do evento de início;
   - `role` é o papel do processo, com o nome do comando: `serve`, `all`, `worker` ou `scheduler`.
2. **O `App::serve()` chamado pelo próprio app registra `role = "serve"`.** O `App::serve_all` do papel `all` registra `all`.
3. **O `rors::init_tracing` público não conhece o app** e segue só com o commit, como no ADR 0283.
4. **Os campos do evento seguem em `fields`.** Os eventos de início continuam com o `env` e o `role` deles, e uma chave da raiz que o formatador já escreveu não é trocada.
5. **O formato `pretty` não muda,** como no ADR 0283.
6. **Fora deste incremento:**
   - o `trace_id` e o `span_id` na raiz, que hoje vão no span `request` (o `trace_id` chegou no ADR 0286, com o `request_id`);
   - os campos de recurso nos traces, que dependem do OpenTelemetry.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `role = "web"` no servidor, como o exemplo do docs/10 | Os ADRs e a CLI chamam o papel de `serve`; um nome a mais confundiria quem filtra os logs |
| Uma chave de configuração `log.service` | O `app.name` já existe e é o nome que o banner do servidor mostra |
| Pôr os campos só no evento de início | É o que existia; uma linha de erro horas depois não diz de onde veio |

## Consequências

- **Positivas:**
  - uma busca por `service` e `role` separa o servidor e o worker de cada app sem depender do host;
  - a linha `json` traz o que o exemplo do docs/10 promete, menos o trace na raiz.
- **Negativas:**
  - cada linha fica algumas dezenas de bytes maior.

## Verificação

- Os testes `every_json_line_carries_the_version_and_the_commit_at_the_root` e `a_missing_version_or_commit_is_left_out_and_an_event_field_is_kept` (`rors-web/src/log_redaction.rs`) conferem os campos novos em todas as linhas e a ausência deles. O `the_log_stamp_carries_the_app_name_the_env_and_the_role` (`rors-web/src/app.rs`) confere os valores tirados do app.
- O `hello serve` com `RORS__LOG__FORMAT=json`, compilado por `cargo build` (sem o commit do `rors build`), registrou:
  ```json
  {"env":"development","fields":{"addr":"127.0.0.1:43225","env":"development","message":"servidor iniciado","scheme":"http","service_version":"0.4.0"},"level":"INFO","role":"serve","service":"hello","service_version":"0.4.0","target":"rors_web::app","timestamp":"2026-12-10T08:41:17.163699Z"}
  ```
