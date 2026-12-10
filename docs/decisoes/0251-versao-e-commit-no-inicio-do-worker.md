# 0251. Versão e commit no início do `worker` e do `scheduler`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0250](0250-versao-e-commit-no-log-de-inicio.md), [ADR 0022](0022-jobs-no-banco.md), [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado)

## Contexto

O ADR 0250 pôs a versão do app e o commit do build no evento `servidor iniciado`. Os papéis `worker` e `scheduler` não passam por ele. O `rors-jobs` registra `worker de jobs iniciado` e `agendador de jobs iniciado`, mas não conhece a versão de `App::builder().version(..)`, que fica no `rors-web`. Quem lia os logs de um worker não sabia que versão estava rodando.

## Decisão

1. **Os papéis `worker` e `scheduler` registram o evento `processo iniciado`** no `rors-web`, logo depois de ligar os logs. O evento traz:
   - `role`: `worker` ou `scheduler`;
   - `env`;
   - `service_version` e `commit`, com os mesmos valores e a mesma conferência do `servidor iniciado` e do `rors_build_info`.
2. **Um campo sem valor fica de fora,** como no ADR 0250.
3. **O `rors-jobs` não muda:** a versão é do app, e o evento sai de quem a conhece. Os eventos `worker de jobs iniciado` e `agendador de jobs iniciado` seguem como estão, logo depois.
4. **O papel `serve` e o papel `all`** já registram `servidor iniciado` e não ganham o evento novo.
5. **Fora deste incremento:**
   - a versão e o commit em todo evento (chegou no ADR 0283, no formato `json`);
   - o commit nos atributos de recurso dos traces, que dependem do OpenTelemetry.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Passar a versão ao `JobsAdmin` para o `rors-jobs` registrar | Muda a porta `JobsAdmin` do `rors-core` (ADR 0022) para um campo de log |
| Um evento só, `servidor iniciado`, para todos os papéis | O worker não serve HTTP, e o nome enganaria quem filtra os logs |

## Consequências

- **Positivas:**
  - todo processo do app registra, no início, a versão e o commit que subiram;
  - a busca por `service_version` ou `commit` encontra o servidor, o worker e o agendador.
- **Negativas:**
  - o início do worker registra dois eventos, `processo iniciado` e `worker de jobs iniciado`.

## Verificação

- O teste `the_worker_and_scheduler_start_log_carries_the_role_version_and_commit_only_when_present` (`rors-web/src/app.rs`) confere os campos do evento com e sem versão e commit.
- O `hello worker` com `RORS__LOG__FORMAT=json`, compilado por `cargo build`, sem o commit do `rors build`, registrou:
  ```json
  {"fields":{"env":"development","message":"processo iniciado","role":"worker","service_version":"0.4.0"},"level":"INFO","target":"rors_web::app","timestamp":"2026-12-10T01:23:15.265958Z"}
  ```
