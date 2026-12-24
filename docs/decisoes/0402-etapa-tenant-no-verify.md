# 0402. `rors check tenant` e a etapa `tenant` no `rors verify`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0391](0391-check-tenant.md), [ADR 0389](0389-tenant-da-requisicao.md), [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0025](0025-policies-e-check-authz.md), [docs/07](../07-cli.md)

## Contexto

O `<app> check tenant` ([ADR 0391](0391-check-tenant.md)) lista os Records com `#[record(tenant = "..")]` e avisa (`RORS-DB-046`) quando o app não liga um resolvedor com `.tenant::<T>()`. Sem o resolvedor, toda action que toca esses Records falha com `RORS-DB-044` na primeira requisição. Mas o aviso só aparecia para quem rodasse o comando pelo binário do app (`cargo run -- check tenant`). O `rors` não tinha o subcomando, e o `rors verify`, a definição de pronto dos projetos e dos agentes, não o rodava.

## Decisão

1. **`rors check tenant [--json]`** repassa ao binário do app (`cargo run -- check tenant`), como o `rors check authz` e o `rors check sql`. Saída e código de saída são os do app.
2. **O `rors verify` ganha a etapa `tenant`**, logo depois da `authz`. Ela roda `check tenant --json` e lê o relatório:
   - `status: "ok"` (sem Records com tenant, ou com resolvedor) é `passed`;
   - `status: "warning"` é `warning`, com o motivo `[RORS-DB-046] N Record(s) com tenant e nenhum .tenant::<T>() …: rode rors check tenant`;
   - uma falha de compilação ou de boot é `failed`, com o fim da saída;
   - uma saída que não se entende é `warning`, nunca `passed`.
3. **A etapa nunca falha pelo aviso, nem no CI.** Abrir o escopo à mão com `with_tenant` é legítimo (um app só de jobs, um app sem HTTP), como o [ADR 0391](0391-check-tenant.md) decidiu para o próprio comando. É a diferença para a etapa `authz`, que falha no CI.
4. A etapa entra em `[verify] skip` com o nome `tenant`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Falhar no CI, como a `authz` | O CI recusaria um uso legítimo, e o app teria de ligar um resolvedor que não usa só para passar. |
| Rodar a etapa só quando o fonte tem `tenant =` | A leitura do fonte erraria com macros, `cfg` e crates do workspace. O registro no binário já é a fonte da verdade, e depois da `authz` a compilação está pronta. |
| Juntar o aviso à etapa `authz` | São perguntas diferentes, e `[verify] skip` não poderia desligar uma sem a outra. |

## Consequências

- Mais uma execução do binário do app no `verify`. A compilação é a da etapa `authz`, então o custo é o do boot.
- O `--json` do `rors verify` ganha uma etapa com `name: "tenant"`. Quem lê as etapas pelo nome não muda.

## Fora deste incremento

- A ferramenta `check` do MCP com `kind: "tenant"`: as dela não compilam o app.
