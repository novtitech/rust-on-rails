# 0096. `explain`: o plano de uma consulta

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

Uma consulta lenta quase sempre é um índice faltando. Para ver o plano, era preciso copiar o SQL do log, trocar os parâmetros à mão e rodar `EXPLAIN` no console, com o risco de errar o SQL que o builder gera. A docs/04 previa `.explain(&db)` com `EXPLAIN ANALYZE` mostrado no painel `/_rors`.

## Decisão

1. **`query.explain(&db) -> Result<String, DbError>`** devolve o plano que o banco escolheria para o `all` da mesma consulta (filtros, ordem e limites), um passo por linha.
2. **Não executa a consulta:** `EXPLAIN QUERY PLAN` no SQLite e `EXPLAIN` no PostgreSQL. Sem `ANALYZE`, chamar `explain` não custa o tempo da consulta nem pode ter efeito colateral, e pode rodar em produção.
3. **O texto é do banco,** sem tradução nem estrutura. Ele muda entre versões dos bancos, então a documentação diz para ler em desenvolvimento, não para comparar em teste.
4. **Fora deste incremento:**
   - `ANALYZE`, que executa a consulta (chegou depois como `explain_analyze`, [ADR 0161](0161-explain-analyze.md));
   - o plano no painel `/_rors`;
   - `explain` em projeções (`select`) e agrupamentos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `EXPLAIN ANALYZE` por padrão, como na docs/04 | Executa a consulta: numa consulta lenta, o `explain` fica tão lento quanto ela |
| Plano estruturado (JSON, `FORMAT JSON` no PostgreSQL) | Os formatos dos dois bancos não têm nada em comum; um tipo próprio prometeria uma estabilidade que os bancos não dão |
| Expor o SQL gerado (`to_sql`) | Útil, mas é outra decisão: o texto com marcadores e parâmetros separados vira contrato |

## Consequências

- **Positivas:**
  - o plano do SQL real do builder, numa linha de código.
- **Negativas e riscos:**
  - o formato do texto não é estável; quem testar contra ele depende da versão do banco.
- **Migração e compatibilidade:**
  - API nova (`QueryOf::explain`).
