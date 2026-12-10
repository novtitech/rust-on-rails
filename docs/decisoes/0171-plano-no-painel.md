# 0171. Plano das consultas no painel `/_rors`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0035](0035-painel-de-desenvolvimento.md), [ADR 0036](0036-consultas-por-requisicao-e-n-mais-1.md), [ADR 0096](0096-explain.md), [ADR 0144](0144-db-query-somente-leitura.md)

## Contexto

O painel `/_rors` mostra as consultas de cada requisição, agrupadas pelo SQL e com o N+1 marcado, e a docs/04 e a docs/10 §10.10 deixavam o plano (`EXPLAIN`) no painel como planejado. Hoje, para ver o plano de uma consulta lenta, é preciso achá-la no código e chamar `.explain(&db)`. O painel só guarda o SQL com os marcadores (`$1`, `?`), nunca os valores, porque eles podem ser dados pessoais.

## Decisão

1. **Plano sem os valores e sem executar:**
   - no SQLite, `EXPLAIN QUERY PLAN` (os marcadores sem valor valem `NULL` no planejamento);
   - no PostgreSQL, `EXPLAIN (GENERIC_PLAN)`, que existe desde a versão 16. É o plano para valores genéricos, e pode diferir do plano com os valores reais.

   Nenhum dos dois executa o comando, nem um `DELETE`.
2. **Porta `DatabaseAdmin::plan(sql)`**, com implementação padrão que responde "não suportado", como as outras operações da porta. No `rors-record`:
   - só um comando de dados (`SELECT`, `WITH`, `INSERT`, `UPDATE`, `DELETE`), sem `;` no meio, até 10 000 caracteres;
   - no PostgreSQL, numa transação somente leitura, como segunda barreira, e pelo protocolo simples, sem bind dos `$n`;
   - prazo de 5 s;
   - erro com o código novo `RORS-DB-039`.
3. **No painel, `GET /_rors/plan?request=<id>&query=<n>`:** cada SQL da coluna "Consultas" ganha o link "plano". A página mostra o SQL e o plano.
   - **Segurança:** o painel só explica o SQL que ele mesmo gravou, achado pelo id da requisição e pela posição da consulta. Nenhum texto vindo da requisição chega ao `EXPLAIN`.
   - Valem as regras do painel: só em `development` e `test`, só do loopback, `Cache-Control: no-store`.
   - Respostas: um par que não existe mais (a requisição saiu do painel) é `404`; sem os parâmetros, `400`; um plano que falhou é `500` com a mensagem do banco.
4. **Fora deste incremento:**
   - o plano em JSON para agentes;
   - o `EXPLAIN ANALYZE` (exigiria os valores e executaria o comando);
   - o plano no MCP.

## Alternativas consideradas

- **Guardar os valores dos parâmetros para o `EXPLAIN` real:** dados pessoais na memória do painel e no HTML; o plano genérico basta para achar uma varredura completa ou um índice que falta.
- **Aceitar o SQL na query string:** qualquer página aberta no navegador poderia pedir o plano de um SQL arbitrário ao painel local.

## Consequências

- **Positivas:** de uma requisição lenta ao plano de cada consulta dela em um clique.
- **Negativas:** no PostgreSQL anterior ao 16, o plano não sai (o erro diz isso); o plano genérico pode não ser o escolhido com os valores reais.
