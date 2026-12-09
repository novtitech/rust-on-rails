# 0161. `explain_analyze`: o plano com a execução real

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0096](0096-explain.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O `explain` ([ADR 0096](0096-explain.md)) mostra o plano que o banco escolheria, sem executar a consulta. Ele deixou o `ANALYZE` para depois. O plano previsto às vezes engana: a estimativa de linhas erra e um passo barato no papel domina o tempo. Para ver o que de fato aconteceu, ainda era preciso copiar o SQL para o console.

## Decisão

1. **`query.explain_analyze(&db) -> Result<String, DbError>`** executa a consulta do `all` (filtros, ordem e limites) e devolve o plano com o que aconteceu.
2. **PostgreSQL:** `EXPLAIN ANALYZE`, com o tempo e as linhas reais de cada passo e o `Execution Time`.
3. **SQLite:** o SQLite não tem `ANALYZE` no `EXPLAIN`. O texto é o do `explain` (`EXPLAIN QUERY PLAN`) seguido de uma linha `execução: <n> linha(s) em <t> ms`, medida rodando a consulta no mesmo executor. As linhas lidas são descartadas.
4. **Método separado, nunca o padrão:** o `explain` continua sem executar. Quem chama `explain_analyze` paga o tempo da consulta inteira, e o nome deixa isso explícito.
5. **O texto é do banco** (no SQLite, mais a linha de execução), como no `explain`: para ler em desenvolvimento, não para comparar em teste.
6. **Fora deste incremento:**
   - o plano no painel `/_rors`;
   - `BUFFERS`, `FORMAT JSON` e as outras opções do `EXPLAIN` do PostgreSQL;
   - `explain_analyze` em projeções, agrupamentos e joins.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Opção no `explain` (`explain(&db, Analyze::Yes)`) | Muda a assinatura de uma API existente; um método com outro nome deixa claro, na chamada, que a consulta roda |
| No SQLite, só o plano, sem medir | O método prometeria a execução e não a faria; a contagem de linhas e o tempo são o que o `ANALYZE` acrescenta |
| Contadores do SQLite (`sqlite3_stmt_scanstatus`) | Exigem uma compilação especial do SQLite e uma API que o `sqlx` não expõe |

## Consequências

- **Positivas:**
  - tempo e linhas reais da consulta que o builder gera, numa linha de código, nos dois bancos.
- **Negativas e riscos:**
  - executa a consulta: numa consulta lenta, é tão lento quanto ela, e a doc diz para usar em desenvolvimento;
  - no SQLite, o tempo medido inclui a leitura das linhas pelo driver, não só o trabalho do banco.
- **Migração e compatibilidade:**
  - API nova (`QueryOf::explain_analyze`); o `explain` não muda.
