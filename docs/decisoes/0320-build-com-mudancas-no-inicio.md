# 0320. Build com mudanças nos eventos de início

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.2](../10-observabilidade.md#102-logging-estruturado), [ADR 0250](0250-versao-e-commit-no-log-de-inicio.md), [ADR 0251](0251-versao-e-commit-no-inicio-do-worker.md), [ADR 0303](0303-build-com-mudancas-nos-logs.md)

## Contexto

Um binário do `rors build` compilado com mudanças não commitadas leva a marca `RORS_BUILD_DIRTY=1`. Ela aparece:
- no `/metrics`, como `dirty="true"` (ADR 0299);
- na raiz de toda linha `json`, como `"dirty": true` (ADR 0303).

No formato `pretty`, o padrão de desenvolvimento e o que muita gente usa num servidor com o `journalctl`, os eventos de início (`servidor iniciado`, `processo iniciado`) traziam o `commit` sem a marca. Quem lia o início do processo achava que o binário era exatamente aquele commit. O ADR 0303 deixou essa marca de fora.

## Decisão

1. **Os eventos `servidor iniciado` e `processo iniciado` de um build marcado ganham o campo `dirty=true`,** depois do `commit`. A regra é a mesma do `/metrics` e dos logs `json`: só com um commit válido e a marca `1` (`metrics::build_dirty`).
2. **O build limpo não ganha campo,** nem `dirty=false`, como no ADR 0303.
3. **É um campo do evento,** como o `commit` (ADR 0250). No formato `json`, ele vai também em `fields`, ao lado da marca na raiz, e as duas cópias trazem o mesmo valor, como já acontecia com o `commit`.
4. **Não há chave nova.**

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A marca em toda linha do `pretty` | O `pretty` não traz o build em linha nenhuma (só os eventos de início trazem o `commit`); alongaria toda linha de desenvolvimento |
| Um aviso (`WARN`) separado no início | Seria um segundo evento para o mesmo fato e ficaria fora da busca pelo `servidor iniciado` |
| O campo só no formato `pretty` | Pediria saber o formato onde o evento nasce; a cópia em `fields` do `json` é a mesma do `commit` |

## Consequências

- **Positivas:**
  - o início do processo avisa, em qualquer formato, que o binário não veio exatamente do commit.
- **Negativas:**
  - no `json`, os eventos de início de um build marcado trazem a marca duas vezes, na raiz e em `fields`.

## Verificação

- **Teste unitário** (`rors-web/src/app.rs`): `a_dirty_build_marks_the_start_events_and_a_clean_one_does_not` confere:
  - o `dirty=true` no `servidor iniciado` e no `processo iniciado` de um build marcado;
  - nenhum campo `dirty` no build limpo.
- **No `hello`,** compilado com `RORS_BUILD_COMMIT` e `RORS_BUILD_DIRTY=1` e rodado com `RORS__LOG__FORMAT=pretty`, o `serve` registrou:
  ```text
  INFO rors_web::app: servidor iniciado addr=127.0.0.1:38471 scheme="http" env="development" service_version="0.4.0" commit="60b30426cf61414ae3568a9e4bf6a9a9766b8966" dirty=true
  ```
  Compilado só com o commit, a mesma linha terminou no `commit`, sem `dirty`.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - sem o campo;
  - `dirty=false` no build limpo.
