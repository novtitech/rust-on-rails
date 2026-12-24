# 0480. Métricas do cache no `/metrics`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0427](0427-metricas-dos-webhooks-enviados.md), [ADR 0462](0462-cache-em-memoria.md), [ADR 0463](0463-cache-no-banco.md), [ADR 0479](0479-prazo-do-cache.md)

## Contexto

O cache não aparecia no `/metrics`. Sem a taxa de acerto, não dá para saber se o cache serve para alguma coisa: um prazo curto demais ou uma chave que muda a cada requisição fazem todo `fetch` calcular de novo. Sem os erros e os prazos estourados do `database` (ADR 0479), um banco lento fica escondido: o `fetch` continua respondendo, e só o log mostra o problema. O ADR 0463 deixou as métricas para depois.

## Decisão

1. **Dois contadores do processo**, como os dos webhooks enviados (ADR 0427):
   - `rors_cache_reads_total{result}`, com `result` entre `hit`, `miss`, `error` e `timeout`;
   - `rors_cache_writes_total{result}`, com `result` entre `stored`, `error` e `timeout`.
2. **O resultado é o único rótulo.** A chave nunca vira rótulo: ela pode ter o id de um usuário ou de um tenant, e a cardinalidade seria a das chaves.
3. **O que conta:**
   - uma leitura é a do `get` ou do `fetch`. Um valor que não venceu é `hit`, mesmo que seja de outro tipo (o `fetch` o calcula de novo, e o `get` dá `RORS-CACHE-004`);
   - uma gravação é a do `put` ou do `fetch` que chega ao serviço. O prazo zero, o valor grande demais e o `fetch` que não leu não gravam, e não contam;
   - o `null` conta as leituras, todas `miss`, e nenhuma gravação;
   - o `delete` não conta.
4. **As séries ficam de fora do `/metrics` até a primeira leitura ou gravação**, como as dos jobs: um app sem `.cache()` não ganha séries zeradas.
5. **Os contadores ficam em `rors_core::cache_metrics`**, que o `rors-cache` alimenta e o `/metrics` do `rors-web` lê, sem o `rors-web` depender do `rors-cache`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um rótulo com o prefixo da chave (`painel:`) | Exige uma convenção de chave que o framework não impõe, e um prefixo com id volta a ter cardinalidade ilimitada. |
| Um histograma da duração das operações | Mais séries, e o prazo estourado já mostra o banco lento. Fica para quando houver pedido. |
| Contar o `delete` | Raro no caminho da requisição, e não diz nada sobre a utilidade do cache. |
| Um contador só, com `operation` e `result` | As consultas de taxa de acerto ficam mais longas, e `stored` não faz sentido numa leitura. |

## Consequências

- A taxa de acerto é `rate(rors_cache_reads_total{result="hit"}[5m]) / rate(rors_cache_reads_total[5m])`.
- Os contadores são do processo: cada instância tem os seus, e o Prometheus soma.
- O `rors g monitoring` ainda não gera painel nem alerta do cache (chegaram no [ADR 0481](0481-painel-e-alerta-do-cache.md)).

## Fora deste incremento

- O painel do cache e um alerta de prazos estourados no `rors g monitoring` (chegou no [ADR 0481](0481-painel-e-alerta-do-cache.md)).
- Um histograma da duração das operações do `database`.
