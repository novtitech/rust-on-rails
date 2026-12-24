# 0391. `check tenant`: Records com tenant e o resolvedor da requisição

- **Status:** Proposta
- **Data:** 2026-12-12
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0390](0390-tenant-nos-jobs.md), [ADR 0054](0054-explain-action-e-model.md), [docs/04](../04-camada-de-dados.md)

## Contexto

Um Record com `#[record(tenant = "..")]` ([ADR 0387](0387-multi-tenant-por-linha.md)) só é lido ou gravado dentro de um escopo de tenant. Fora dele, a consulta é `RORS-DB-044`. Um app que marca Records com tenant e esquece o `.tenant::<T>()` ([ADR 0389](0389-tenant-da-requisicao.md)) compila e sobe. A falha só aparece na primeira requisição que toca um desses Records. Faltava um jeito de ver, antes disso, quais Records têm tenant e de onde vem o tenant da requisição.

## Decisão

1. **O registro do Record leva a coluna do tenant.** O `#[derive(Record)]` grava `tenant: Option<&'static str>` na entrada do slice `RECORDS`, e a descrição do Record (`RecordInfo`, a porta `DatabaseAdmin`) a expõe no campo `tenant`. O campo fica fora do JSON quando é `None`.
2. **`<app> check tenant [--json]`** lista os Records com tenant (nome, tabela e coluna) e o tipo ligado em `.tenant::<T>()`.
3. **Records com tenant sem resolvedor são aviso `RORS-DB-046`, não falha.** O comando sai com `0` e o JSON traz `status: "warning"` e `code`. Abrir o escopo à mão com `with_tenant` (num job, numa tarefa, num app sem HTTP) é legítimo. Por isso, o comando não pode exigir o resolvedor. A mensagem diz as duas saídas.
4. Sem Records com tenant, o comando diz isso e sai com `0`, com ou sem resolvedor.

O JSON:

```json
{
  "command": "check tenant",
  "status": "warning",
  "code": "RORS-DB-046",
  "resolver": null,
  "records": [{ "name": "Issue", "table": "issues", "column": "org_id" }]
}
```

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Falhar o boot quando há Record com tenant e nenhum `.tenant::<T>()` | Barraria apps que abrem o escopo à mão, e os apps sem HTTP. |
| Ler os Records com tenant no código-fonte, com o `syn`, no `rors check` | O registro já existe no binário (`explain model`), com o nome final da tabela. Ler o fonte repetiria a leitura do atributo e erraria com macros e `cfg`. |
| Falhar (`1`) no comando | O `verify` e o CI tratariam um uso legítimo como erro. Um aviso revisável segue o `check authz` com as leituras sem `Load` ([ADR 0376](0376-check-authz-confere-leituras.md)). |

## Consequências

- `RecordDef` ganha um campo. É detalhe de `rors::__private`, preenchido só pela macro.
- `RecordInfo` ganha `tenant`, ausente no JSON quando não há. Leitores existentes do `explain model --json` não mudam.
- Novo código de erro `RORS-DB-046` (aviso).

## Fora deste incremento

- A etapa `tenant` no `rors verify` (chegou no [ADR 0402](0402-etapa-tenant-no-verify.md)).
- Conferir que a coluna do tenant existe e é indexada (chegou no ADR 0393, no `db lint`).
