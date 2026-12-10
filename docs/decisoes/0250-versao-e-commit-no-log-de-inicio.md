# 0250. Versão e commit no log de início do servidor

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0246](0246-versao-do-app-nas-metricas.md), [ADR 0247](0247-commit-no-binario.md), [ADR 0248](0248-commit-na-imagem-docker.md), [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado)

## Contexto

Os ADRs 0246 a 0248 levaram a versão do app e o commit do build ao `rors_build_info` do `/metrics`. Quem lê só os logs, porém, não sabia que versão estava rodando: o evento `servidor iniciado` trazia o endereço, o esquema e o ambiente. O docs/10 prevê a versão em cada evento JSON, e os ADRs 0247 e 0248 deixaram o commit nos logs para depois.

## Decisão

1. **O evento `servidor iniciado` ganha `service_version` e `commit`.** Os nomes são os mesmos dos rótulos do `rors_build_info`, e os valores também:
   - `service_version`: a versão de `App::builder().version(..)`;
   - `commit`: o commit que o `rors build` passa na compilação (ADR 0247), só se for um SHA do git, pela mesma conferência do rótulo.
2. **Um campo sem valor fica de fora,** sem texto vazio nem `null`: um app sem `.version(..)` ou um binário de um `cargo build` direto registram o evento como antes.
3. **Só o evento de início:** um campo em cada evento exigiria um span raiz ou uma camada de formatação própria, e repetiria o mesmo valor em toda linha. Um coletor de logs junta a versão às demais linhas pelo processo.
4. **Fora deste incremento:**
   - a versão e o commit em todo evento, como o exemplo JSON do docs/10 (chegou no ADR 0283, no formato `json`);
   - o mesmo no início do `worker` (chegou no ADR 0251, com o `scheduler`);
   - o commit nos atributos de recurso dos traces, que dependem do OpenTelemetry.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Os campos em todo evento, por um span raiz | Os spans de requisição ficariam aninhados num span de processo, e o formato `pretty` repetiria os campos em cada linha |
| Nomes `version` e `revision` | Os rótulos do `/metrics` já usam `service_version` e `commit`; nomes iguais deixam a busca igual nos dois |

## Consequências

- **Positivas:**
  - o log de início diz que versão e que commit subiram, também na imagem do `rors build --docker`;
  - a mesma conferência do SHA vale para o rótulo e para o log.
- **Negativas:**
  - as demais linhas de log não trazem a versão; é preciso o evento de início do mesmo processo.

## Verificação

- O teste `the_start_log_carries_the_app_version_and_the_build_commit_only_when_present` (`rors-web/src/app.rs`) confere os campos do evento com e sem versão e commit.
- O binário do `rors build` de um projeto gerado, no repositório git cujo `HEAD` é `81bcb94`, registrou com `RORS__LOG__FORMAT=json`:
  ```json
  {"fields":{"addr":"127.0.0.1:38611","commit":"81bcb940f4ea48881bffc1d63822656d68a710db","env":"development","message":"servidor iniciado","scheme":"http","service_version":"0.1.0"},"level":"INFO","target":"rors_web::app","timestamp":"2026-12-10T01:07:59.726532Z"}
  ```
