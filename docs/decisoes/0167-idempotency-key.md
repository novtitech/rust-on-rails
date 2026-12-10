# 0167. `Idempotency-Key` em `POST` e `PATCH`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0163](0163-etag.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

A docs/08 §8.4 prevê a idempotência com `Idempotency-Key` em `POST`: o cliente repete uma criação, por exemplo quando a rede cai antes da resposta, e recebe o mesmo resultado em vez de criar dois registros. O `POST` não é idempotente pelo protocolo. Sem a chave, quem repete corre o risco de cobrar duas vezes ou de criar o pedido em dobro.

## Decisão

1. **`web.idempotency`** (`enabled`, padrão `true`; `ttl`, padrão `24h`, de 1 s a 7 d; `max_keys`, padrão 10 000, de 1 a 1 000 000). Vale para `POST` e `PATCH` com o cabeçalho `Idempotency-Key`. Requisições sem o cabeçalho, e os outros métodos, não mudam.
2. **Escopo da chave:** o hash SHA-256 de método, caminho com a query string, chave, valor do `Authorization` e valor do cookie de sessão (`security.session.cookie_name`). A mesma chave vinda de outro cliente é outra entrada, e um cliente nunca recebe a resposta guardada de outro. Clientes anônimos sem sessão compartilham o escopo; por isso a chave precisa ser imprevisível.
3. **Fluxo:**
   - a primeira requisição executa, e a resposta fica guardada pelo `ttl`;
   - a repetição com o mesmo corpo (comparado pelo hash SHA-256) recebe a resposta guardada com `Idempotent-Replayed: true`, sem executar a action;
   - a mesma chave com outro corpo é `422` (`RORS-WEB-007`);
   - a repetição enquanto a primeira ainda roda é `409` (`RORS-WEB-006`).
4. **O que é guardado:** a resposta com status abaixo de 500 e corpo de tamanho conhecido até 1 MiB, sem o `Set-Cookie` (a repetição não renova a sessão de ninguém). Um `5xx` não é guardado, e a nova tentativa executa de novo. Se a requisição é cortada (prazo, pânico, conexão), a entrada em andamento sai, e a chave fica livre.
5. **Limites contra abuso:**
   - a chave tem de 16 a 255 caracteres ASCII visíveis (`400` fora disso);
   - o corpo da requisição com a chave vai até 1 MiB (`413`, `RORS-WEB-413`);
   - a soma das respostas guardadas vai até 64 MiB por processo;
   - cheio, o armazenamento descarta as entradas vencidas; sem vencidas, a requisição executa sem guardar, e um aviso vai para o log (alvo `rors.idempotency`).
6. **Na camada do prazo, sem camada própria:** cada camada a mais custa alocações em toda requisição ([ADR 0062](0062-alocacoes-por-requisicao.md)). Dentro do prazo, a leitura do corpo tem o mesmo limite de tempo. O `rors explain action` mostra a camada `idempotency` depois do `etag`.
7. **Armazenamento em memória, por processo:** com várias instâncias atrás de um balanceador, a repetição que cai em outra instância executa de novo. Um armazenamento compartilhado (banco ou Redis) fica para um incremento futuro.
8. **Fora deste incremento:**
   - o extrator `IdempotencyKey` da tabela de extratores da docs/08;
   - o armazenamento compartilhado;
   - a chave obrigatória por action.

## Alternativas consideradas

- **Guardar só no banco:** sobrevive a reinícios e serve a várias instâncias, mas exige `.database()` e uma migration em todo app, e uma consulta a mais por requisição com a chave. Fica como evolução, atrás de uma porta, como a sessão.
- **Escopo só pela chave:** mais simples, mas um cliente que adivinhasse a chave de outro receberia a resposta dele.
- **Guardar também os `5xx`:** o cliente repetiria para sempre a mesma falha passageira.

## Consequências

- **Positivas:** a repetição de uma criação é segura sem código na action, e o custo para requisições sem o cabeçalho é zero.
- **Negativas:** o armazenamento é por processo e some no reinício; o corpo das requisições com a chave é lido inteiro antes da action (até 1 MiB).
