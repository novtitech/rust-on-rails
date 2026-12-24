# 0479. Prazo das operações do cache (`cache.timeout`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0462](0462-cache-em-memoria.md), [ADR 0463](0463-cache-no-banco.md), [ADR 0473](0473-sqlite-em-wal.md)

## Contexto

O serviço `database` (ADR 0463) guarda os valores na tabela `rors_cache` e espera o banco em cada operação. Com o banco lento ou travado, a espera é a do driver: o `busy_timeout` de 5 s do SQLite, ou o tempo de pegar uma conexão do pool. O `fetch` já sobrevive a uma falha do banco (calcula, registra e não grava), mas só depois dessa espera. Um cache que demora 5 s para desistir custa mais que o cálculo que ele devia poupar. O ADR 0463 deixou um prazo próprio para depois.

## Decisão

1. **`cache.timeout`**, uma duração com padrão `1s` e faixa de `1ms` a `1m`. Fora da faixa, o boot falha com `RORS-CACHE-001`.
2. **Cada operação do `database` corre dentro do prazo**: a leitura do `get` e do `fetch`, a gravação do `put` e do `fetch`, e o `delete`. Estourado o prazo, a operação é abandonada e dá `RORS-CACHE-006`, com a causa "o banco não respondeu em 200ms (`cache.timeout`)".
3. **O `fetch` segue o que já fazia com uma falha do banco**: calcula o valor, devolve, registra a falha no log (`warn`) e não grava.
4. **A purga fica dentro do prazo da gravação que a dispara** (uma a cada 256). Com o banco lento, essa gravação pode dar `RORS-CACHE-006` mesmo com o valor já guardado. A purga pode ser cortada no meio, sem prejuízo: cada `DELETE` é uma instrução só, e a próxima purga recomeça do zero.
5. **O `memory` e o `null` não usam o prazo**: não esperam por nada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar a espera com o driver | O `busy_timeout` e o `acquire_timeout` servem às consultas da aplicação, que devem esperar. O cache é opcional e deve desistir cedo. |
| Um prazo só no `fetch` | O `get` e o `put` também ficam no caminho da requisição, e a mesma regra vale para todos. |
| A purga numa task à parte, fora do prazo | Precisa da feature `rt` do `tokio` no crate, e nenhum teste distinguiria isso do comportamento atual. Fica para quando uma purga lenta aparecer de fato. |
| Padrão maior, como `5s` | O cache que espera 5 s não poupa nada. Num banco saudável, uma operação por chave única leva milissegundos, e `1s` deixa folga para picos. |

## Consequências

- Com o banco travado, uma página que usa o `fetch` responde em até `cache.timeout` por chamada, em vez dos 5 s do `busy_timeout`.
- Um banco que responde devagar, mas dentro do prazo, continua servindo o cache.
- Abandonar uma operação no prazo cancela o futuro da consulta. Uma gravação cancelada pode já ter chegado ao banco: o valor fica guardado, e o próximo `get` o encontra.

## Fora deste incremento

- A purga numa task à parte, fora do prazo da gravação.
- Métricas de acerto, falta, falha e prazo estourado no `/metrics` (ADR 0463) (chegou no [ADR 0480](0480-metricas-do-cache.md)).
