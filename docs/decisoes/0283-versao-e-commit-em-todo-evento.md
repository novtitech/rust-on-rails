# 0283. Versão e commit em todo evento do formato `json`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0250](0250-versao-e-commit-no-log-de-inicio.md), [ADR 0251](0251-versao-e-commit-no-inicio-do-worker.md), [ADR 0197](0197-redacao-dos-campos-dos-logs.md), [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado)

## Contexto

O exemplo de linha de log do docs/10 traz a versão em todo evento. Os ADRs 0250 e 0251 puseram a versão do app e o commit do build só nos eventos de início (`servidor iniciado` e `processo iniciado`). Um erro registrado horas depois do início não dizia de qual versão vinha: quem buscava os logs de um deploy precisava cruzar o horário com o início do processo.

## Decisão

1. **No formato `json`, toda linha leva `service_version` e `commit` na raiz,** ao lado de `timestamp`, `level` e `target`:
   - os nomes e os valores são os do `rors_build_info` e do evento de início;
   - a versão vem de `App::builder().version(..)`;
   - o commit vem do binário do `rors build`, com a mesma conferência de SHA do git.
2. **Um valor ausente fica de fora,** como no ADR 0250. Um app sem `.version()` compilado por `cargo build` não ganha campo nenhum.
3. **Os campos do evento seguem em `fields`.** Um campo do evento chamado `commit` não é trocado nem movido.
4. **A mesma passada da redação (ADR 0197) põe os campos.** O formato `json` sempre passa pelo formatador que lê a linha pronta, mesmo com `log.filter_fields` vazia.
5. **Vale para os papéis `serve`, `all`, `worker` e `scheduler`.** O `rors::init_tracing` público não conhece a versão e põe só o commit.
6. **O formato `pretty` não muda.** Ele é o do desenvolvimento, em que a versão é a do código aberto, e a linha ficaria mais longa sem ganho.
7. **Não há chave nova.** Os campos só existem quando o app informa a versão ou o binário vem do `rors build`. Para tirá-los, basta não informar a versão ou compilar com `cargo build`.
8. **Fora deste incremento:**
   - o commit nos atributos de recurso dos traces, que dependem do OpenTelemetry;
   - os demais campos do exemplo do docs/10 que ainda não existem, como `service` e `role` em todo evento (chegaram no ADR 0285, com o `env`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um span raiz com a versão e o commit em volta do processo | O `json` do `tracing-subscriber` põe os campos do span em `span` e `spans`, não na raiz, e uma task criada sem o span perderia os campos |
| Pôr os campos em `fields`, junto dos do evento | Misturaria o que é do processo com o que é do evento, e um campo do evento com o mesmo nome se perderia |
| Chamar a versão de `version`, como o exemplo do docs/10 | O `rors_build_info` e os eventos de início já usam `service_version` |
| Uma chave `log.build_fields` para desligar | Os campos só aparecem quando o app os informa; a chave não protegeria nada |

## Consequências

- **Positivas:**
  - a busca por `service_version` ou `commit` encontra todo evento de um deploy, não só o início;
  - os logs casam com as séries do `rors_build_info` pelos mesmos nomes.
- **Negativas:**
  - com `log.filter_fields` vazia, o `json` passa a ler cada linha pronta, como já fazia com a lista padrão;
  - cada linha fica cerca de 50 bytes maior com o commit de 40 dígitos.

## Verificação

- Os testes `every_json_line_carries_the_version_and_the_commit_at_the_root` e `a_missing_version_or_commit_is_left_out_and_an_event_field_is_kept` (`rors-web/src/log_redaction.rs`) conferem os campos em várias linhas, a ausência e a redação junto.
- O `hello serve` com `RORS__LOG__FORMAT=json` e `RORS__LOG__LEVEL=debug`, compilado com `RORS_BUILD_COMMIT`, registrou (o `spans` encurtado):
  ```json
  {"commit":"81bcb940f4ea48881bffc1d63822656d68a710db","fields":{"latency":"0 ms","message":"finished processing request","status":200},"level":"DEBUG","service_version":"0.4.0","span":{"method":"GET","name":"request","path":"/","request_id":"01a25f0a-10dd-737f-bedb-728960877fea","trace_id":"-"},"spans":[…]}
  ```
