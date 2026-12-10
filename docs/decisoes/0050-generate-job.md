# 0050. `rors generate job` (M5.13)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0007](0007-geradores-de-dados.md), [ADR 0022](0022-jobs-no-banco.md), [ADR 0046](0046-jobs-agendados-cron.md), [ADR 0049](0049-generate-mailer.md), [docs/07](../07-cli.md)

## Contexto

O ADR 0022 trouxe os jobs (`#[derive(Job)]`, `Perform`, fila em `rors_jobs`) e deixou o `rors g job` para depois. Um job novo pede:
- o struct com o derive e o `Perform`;
- `.jobs()` no `App::builder()`;
- a migration da fila;
- um teste que o enfileira e executa.

Hoje só o `rors g auth` cria a fila. Num projeto sem autenticação, quem escreve o primeiro job descobre a falta de `.jobs()` ou da tabela só quando o teste falha.

## Decisão

1. **`rors generate job <fatia> <Nome> [--queue fila] [--cron "expr"]`**, com `--dry-run` e `--json`. Também pela ferramenta MCP `generate` (`kind: "job"`, com `slice`, `name`, `queue` e `cron`).
2. **Projeto com banco e fatia existente.** Sem `db/migrations/`, ou sem `src/features/<fatia>/mod.rs`, o erro diz o que fazer, como no `rors g mailer` (ADR 0049).
3. **Em `<fatia>/jobs.rs`** (criado ou acrescentado, com os `use` que faltam):
   - um job comum é um struct com `#[derive(Debug, Serialize, Deserialize, Job)]` e `#[serde(deny_unknown_fields)]`;
   - ele tem um campo `id: i64` de exemplo, com o lembrete de guardar ids e não Records;
   - com `--cron`, o job é um struct sem campos com `Default` e `#[job(cron = "…")]` (ADR 0046);
   - `--queue` vira `#[job(queue = "…")]`; a fila padrão não aparece no atributo;
   - o `Perform` vem vazio, com um comentário sobre `ctx.db()`, `ctx.mailer()` e as tentativas.
4. **Conferido antes de gravar**, com as mesmas regras do derive:
   - nome em CamelCase;
   - fila com até 64 letras minúsculas, dígitos, `_` ou `-`;
   - cron lido pelo `rors-cron`;
   - o valor entra no código como literal escapado.
5. **Teste `tests/job_<nome>.rs`** com o `TestApp`: aplica as migrations, enfileira o job (o struct sem campos, no agendado) e exige `performed == 1` e `failed == 0` no `perform_jobs`.
6. **A fila funciona sem passo manual:**
   - sem a migration `create_rors_jobs`, o gerador cria a mesma do `rors g auth` (fila, unicidade e agendador) e avisa para rodar `rors db migrate`;
   - sem `.jobs()` no `src/lib.rs`, o gerador acrescenta a chamada depois de `.database()`, com o `use`, pela mesma função do `rors g auth`;
   - o gerador lembra que, em produção, os jobs rodam no `<app> worker`.
7. **Nada é sobrescrito:** um job com o mesmo nome em `jobs.rs` ou um teste com o mesmo nome faz o gerador recusar tudo.
8. **Fora deste incremento:**
   - campos escolhidos na linha de comando;
   - `--unique-for` e `--max-attempts` (escreva no atributo);
   - enfileirar o job a partir de uma action gerada.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `rors g job <Nome>` sem fatia, em `src/jobs/` | Contra a organização por fatias (docs/06): o job fica longe das actions que o enfileiram |
| Só avisar quando faltam `.jobs()` e a tabela | O teste gerado falharia de cara. O `rors g auth` já acrescenta os dois, e reaproveitar a mesma lógica mantém um comportamento só |
| Teste unitário que chama `perform` direto | Não confere o derive, o registro no `JOBS` nem o payload em JSON. O `perform_jobs` passa pelo mesmo caminho do worker |

## Consequências

- **Positivas:**
  - o primeiro job de um projeto já roda no teste e no `serve` em desenvolvimento, sem mexer na configuração;
  - erros de cron e de fila aparecem no gerador, antes da compilação.
- **Negativas e riscos:**
  - o gerador altera o `src/lib.rs` (só acrescenta `.jobs()` e o `use`), como o `rors g auth`;
  - o campo `id` de exemplo precisa ser trocado.
- **Migração e compatibilidade:**
  - comando novo e `kind: "job"` novo no MCP;
  - a função que acrescenta chamadas ao `App::builder()` passou a ser compartilhada, sem mudar o resultado do `rors g auth`;
  - nenhuma chave de configuração e nenhum código de erro novo.
