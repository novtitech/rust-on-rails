# 0084. `rors_db_n_plus_one_total`: os N+1 detectados no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0036](0036-consultas-por-requisicao-e-n-mais-1.md), [docs/10](../10-observabilidade.md#103-métricas)

## Contexto

O detector de N+1 ([ADR 0036](0036-consultas-por-requisicao-e-n-mais-1.md)) avisa no log e, em `test`, falha a requisição. A tabela de métricas da docs/10 prevê `rors_db_n_plus_one_total`, para acompanhar os N+1 num painel ou num alerta sem garimpar o log. A contagem acontece no próprio processo web, na camada que já faz a detecção, então não precisa de caminho novo até o Prometheus, ao contrário dos contadores de jobs ([ADR 0034](0034-metricas-de-jobs-e-banco.md)).

## Decisão

1. **`rors_db_n_plus_one_total{http_request_method, http_route}`** (contador) soma, por método e rota modelo, os SQL que o detector marcou como N+1 em cada requisição. Uma requisição com dois SQL repetidos soma 2.
2. **Só conta quando o detector mede:** `database.n_plus_one` em `warn` ou `raise` (o `auto` dá `warn` em `development` e `raise` em `test`), com o `/metrics` ligado. Em produção, o `auto` desliga o detector, e o contador não aparece; quem quer a métrica em produção define `database.n_plus_one = "warn"`, ciente do custo de registrar as consultas de cada requisição.
3. **Cardinalidade:** a rota é o modelo (`/products/{id}`), nunca o caminho real. Uma requisição sem rota registrada fica sem `http_route`. O limite de séries das métricas HTTP (10.000, depois `http_route="__other__"`) também vale aqui.
4. O `# HELP` e o `# TYPE` sempre aparecem; as séries, só depois do primeiro N+1.
5. **Fora deste incremento:**
   - N+1 em jobs;
   - o SQL como rótulo (cardinalidade alta e texto de consulta exposto no `/metrics`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Contar requisições com N+1, não SQL | Esconde a diferença entre um laço e vários; a soma por SQL segue o que o log já mostra |
| Rótulo com o SQL | Cada consulta vira série, e o SQL (mesmo sem valores) passa a sair do processo pelo `/metrics` |
| Ligar o detector em produção para ter a métrica | Mudaria o custo de toda requisição em produção sem pedido; o padrão continua não medindo |

## Consequências

- **Positivas:**
  - um N+1 que escapou dos testes aparece em staging (ou em produção, com `warn`) como série por rota, pronta para alerta;
  - sem dependência nova e sem custo com o detector desligado.
- **Negativas e riscos:**
  - com o `auto`, produção não tem o contador; é preciso escolher `warn`.
- **Migração e compatibilidade:**
  - métrica nova; nenhum nome ou rótulo existente muda.
