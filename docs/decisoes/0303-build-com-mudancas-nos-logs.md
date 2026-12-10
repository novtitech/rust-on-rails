# 0303. Build com mudanças nos logs `json`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado), [ADR 0283](0283-versao-e-commit-em-todo-evento.md), [ADR 0299](0299-build-com-mudancas-nas-metricas.md)

## Contexto

O `rors build` marca o binário compilado de uma árvore com mudanças não commitadas (`RORS_BUILD_DIRTY=1`), e o `/metrics` publica a marca como `dirty="true"` no `rors_build_info` (ADR 0299). No formato `json`, toda linha de log leva o `commit` na raiz (ADR 0283). Uma linha de um binário marcado dizia o commit sem dizer que o código não era exatamente o dele: quem investigava um erro pelos logs abria o commit e não achava o código que rodou. O ADR 0299 deixou a marca nos logs de fora.

## Decisão

1. **No formato `json`, toda linha de um binário marcado leva `"dirty": true` na raiz,** ao lado do `commit`.
2. **A regra é a do rótulo do `/metrics`:** só com um commit válido e a marca `1`. Uma única função (`metrics::build_dirty`) decide as duas saídas. Sem commit, não há de que o binário se afaste, e a marca fica de fora.
3. **O binário limpo não ganha campo,** nem `"dirty": false`. A ausência é o caso comum e não alonga a linha.
4. **O valor é booleano,** e não a string `"true"` do rótulo do Prometheus: os rótulos só aceitam strings, e o JSON tem o tipo próprio para a busca (`dirty:true`).
5. **Os campos do evento seguem em `fields`,** como no ADR 0283: um campo do evento chamado `dirty` não é trocado.
6. **Não há chave nova.** A marca só existe num binário do `rors build` compilado com mudanças; para tirá-la, basta commitar antes do build.
7. **Fora deste incremento:**
   - a marca nos eventos de início (`servidor iniciado`, `processo iniciado`) do formato `pretty` (chegou no [ADR 0320](0320-build-com-mudancas-no-inicio.md), como o campo `dirty=true`);
   - a marca na imagem do `rors build --docker`;
   - recusar o deploy de um build marcado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `"dirty": false` em todo binário com commit | Alonga toda linha do caso comum para dizer o que a ausência já diz, e diverge do `/metrics` |
| A string `"true"`, como no rótulo | O JSON tem booleano; a busca por `dirty:true` nos agregadores de log espera o tipo |
| Pôr a marca no commit (`<sha>-dirty`) | Quebraria a busca pelo commit e a junção com o `rors_build_info` |

## Consequências

- **Positivas:**
  - os logs avisam, como o `/metrics`, que o binário não veio exatamente do commit;
  - uma busca por `dirty:true` acha os processos que rodam um build marcado.
- **Negativas:**
  - o formato `pretty` não traz a marca.

## Verificação

- **Teste unitário** (`rors-web/src/log_redaction.rs`): `a_dirty_build_marks_every_json_line_and_a_clean_one_does_not` confere:
  - a marca em toda linha;
  - o campo `dirty` do evento em `fields`;
  - a ausência no build limpo e sem commit.
- **No `hello`,** compilado com `RORS_BUILD_COMMIT` e `RORS_BUILD_DIRTY=1` e rodado com `RORS__LOG__FORMAT=json`, o `serve` registrou (os `fields` encurtados):
  ```json
  {"commit":"60b30426cf61414ae3568a9e4bf6a9a9766b8966","dirty":true,"env":"development","fields":{…,"message":"servidor iniciado",…},"level":"INFO","role":"serve","service":"hello","service_version":"0.4.0","target":"rors_web::app","timestamp":"2026-12-10T13:00:49.206961Z"}
  ```
  Compilado só com o commit, as linhas trouxeram o `commit` e nenhum `dirty`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem a marca;
  - a marca sem commit;
  - `"dirty": false` no build limpo.
