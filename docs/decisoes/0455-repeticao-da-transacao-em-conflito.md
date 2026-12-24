# 0455. Repetição da transação desfeita por conflito

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0452](0452-isolamento-e-savepoints.md), [ADR 0451](0451-transacao-com-rollback-esperado.md), [ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md)

## Contexto

O [ADR 0452](0452-isolamento-e-savepoints.md) trouxe o nível `Serializable`. Nele, o PostgreSQL desfaz uma transação que conflita com outra simultânea (`could not serialize access`, SQLSTATE `40001`) e pede que a aplicação a repita inteira. O mesmo vale para o *deadlock* (`40P01`), em qualquer nível. No SQLite, que grava uma transação por vez, o equivalente é o banco ocupado (`SQLITE_BUSY`, "database is locked") depois da espera do `busy_timeout`.

Até aqui, esses erros eram um `RORS-DB-003` como qualquer falha do driver:

- a action respondia `500`, embora o pedido estivesse certo e uma nova tentativa fosse funcionar;
- quem quisesse repetir precisava ler a mensagem do driver para separar o conflito das falhas de verdade;
- o laço de repetição ficava por conta de cada app, sem espera entre as tentativas, e com o risco de repetir erros que não são conflito.

A dificuldade é que o bloco da transação devolve o erro que o app escolheu (`AppError`, `DbError` ou um tipo próprio), e o `?` converte o `DbError` antes de a transação ver o erro. A repetição precisa reconhecer o conflito depois dessa conversão.

## Decisão

1. **O conflito ganha um código próprio, `RORS-DB-047`, e vira `409`.** O construtor único dos erros do driver (`DbError::driver`) reconhece o conflito e devolve `DbError::SerializationFailure`, com uma `ErrorClass` de conflito. O erro do driver é identificado pelo tipo concreto, atrás da feature de cada dialeto. São conflito:
   - no PostgreSQL, os SQLSTATE `40001` e `40P01`;
   - no SQLite, `SQLITE_BUSY` e os códigos estendidos dele, como `SQLITE_BUSY_SNAPSHOT`.

   A resposta diz "A operação conflitou com outra feita ao mesmo tempo. Tente de novo.", sem a mensagem do banco, que fica no log.

2. **`rors::ErrorCode`, o código estável de qualquer erro.** A trait `ErrorCode` fica no `rors-core` e tem o método `error_code() -> Option<&'static str>`:
   - todo `std::error::Error` tem o código do primeiro `ErrorClass` da cadeia de `source()`, ou nenhum. Isso cobre o `DbError` e todo erro do app que envolve um `DbError` como `#[source]`;
   - o `AppError` tem sempre o seu.

   O `AppError` não implementa `std::error::Error`, então as duas implementações não se sobrepõem.

3. **`Db::transaction_with_retry(isolation, tentativas, work)`.**
   - **O bloco:** é `AsyncFnMut`, porque pode rodar mais de uma vez. O erro dele precisa aceitar um `DbError` e dizer o próprio código (`From<DbError> + ErrorCode`).
   - **A repetição:** cada tentativa abre uma transação nova pelo `begin_with` e termina como o `transaction`, com o rollback esperado no erro ([ADR 0451](0451-transacao-com-rollback-esperado.md)). Só o `RORS-DB-047` é repetido, até o número de tentativas pedido (`0` vale como `1`). Qualquer outro erro volta na hora, e a última tentativa devolve o próprio erro.
   - **A espera:** entre as tentativas, a espera é aleatória entre zero e um teto que dobra de 10 ms até 160 ms (*full jitter*), para as transações em conflito não colidirem de novo. A aleatoriedade só espalha as tentativas e não protege nada, então vem do `RandomState` da biblioteca padrão, sem dependência nova.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Exigir que o bloco devolva `DbError` | O bloco não poderia devolver erros do negócio (`AppError::conflict`, um erro próprio), e o `transaction` aceita qualquer `E: From<DbError>` |
| Um predicado passado pelo app (`|e| …`) | Cada app reescreveria a mesma decisão, lendo o código ou a mensagem do driver; o código estável já diz |
| Reconhecer o conflito pela mensagem (`could not serialize`) | A mensagem muda com a versão e a língua do banco; o SQLSTATE e o código numérico do SQLite não |
| Repetir também o `SQLITE_LOCKED` | Ele aparece no cache compartilhado do banco em memória e, no framework, indicava um rollback que não tinha terminado ([ADR 0451](0451-transacao-com-rollback-esperado.md)); repetir esconderia esse tipo de bug |
| Espera fixa entre as tentativas | Duas transações que conflitaram tenderiam a colidir de novo no mesmo ritmo |
| Repetir por padrão no `transaction` e no `transaction_with` | O bloco teria de ser `AsyncFnMut` em todo lugar, e os efeitos fora do banco se repetiriam sem o app pedir |

## Consequências

- Um conflito entre transações responde `409` com `RORS-DB-047`, em vez de `500` com `RORS-DB-003`, também fora do `transaction_with_retry`. Quem procurava `RORS-DB-003` nesses casos passa a ver o código novo.
- No SQLite, o banco ocupado depois de 5 s também vira `409`: o cliente recebe "tente de novo" em vez de um erro interno.
- O bloco do `transaction_with_retry` pode rodar mais de uma vez, e os efeitos fora do banco se repetem junto. A documentação manda deixá-los para depois do `Ok` ou para a fila de jobs, que grava na mesma transação ([ADR 0346](0346-eventos-de-dominio-pela-fila-de-jobs.md)).
- `ErrorCode` e `transaction_with_retry` entram na API pública.

## Fora deste incremento

- `READ ONLY` e `DEFERRABLE` no `begin_with`.
- Métrica de quantas transações foram repetidas e quantas desistiram.
- Repetição automática nas escritas próprias dos Records (`create`, `update`), que abrem a própria transação.
