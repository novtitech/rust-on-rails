# 0202. `Idempotency-Key` compartilhada entre instâncias

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0167](0167-idempotency-key.md), [ADR 0174](0174-extrator-idempotency-key.md), [ADR 0019](0019-sessoes-no-banco.md), [docs/08](../08-sistema-web.md)

## Contexto

Desde a ADR 0167, a resposta de um `POST` ou `PATCH` com `Idempotency-Key` fica guardada em memória, por processo. Com duas ou mais instâncias atrás de um balanceador, a repetição do cliente pode cair na instância que não executou a primeira requisição. Essa instância executa a operação de novo, e a chave existe para evitar isso. A docs/08 registrava o armazenamento compartilhado como planejado.

## Decisão

1. **A porta `IdempotencyStore`** (`rors::idempotency`) tem três operações:
   - `claim(scope, request, lease)` reserva a chave de forma atômica e devolve `Claimed`, `Running`, `Mismatch` ou `Done(resposta)`;
   - `complete(scope, resposta, ttl)` guarda a resposta;
   - `release(scope)` desfaz uma reserva em execução.

   `scope` e `request` são o SHA-256 em hexadecimal do escopo (método, caminho, chave e credenciais do cliente) e do corpo. O armazenamento nunca vê a chave, o corpo nem as credenciais.
2. **A configuração `web.idempotency.store`** aceita `memory` (padrão, o comportamento da ADR 0167) ou `database`. Com `database` e `.database()`, o `rors` registra o `DbIdempotencyStore` sobre a tabela `rors_idempotency`, a menos que a aplicação já tenha registrado outro armazenamento. A tabela é criada por uma migration da aplicação com `rors::idempotency::create_idempotency_table(m)`, como a `rors_sessions` (ADR 0019).
3. **A reserva no banco** apaga a linha vencida do escopo e depois faz `INSERT … ON CONFLICT (scope) DO NOTHING`. Uma linha inserida significa que esta requisição executa; senão, a linha existente diz se a chave está em andamento, se foi usada com outro corpo ou qual é a resposta guardada. Isso vale no SQLite e no PostgreSQL. A cada 100 reservas, as linhas vencidas são apagadas numa task, fora da requisição.
4. **Prazo da reserva (`lease`):** o maior prazo das rotas (`web.timeout` ou o `timeout` de uma action) mais 30 s. Depois dele, a requisição original já foi cortada. Uma instância que caiu no meio não trava a chave além disso.
5. **Falha fechada:**
   - Se o armazenamento não responde na reserva, a resposta é `503` com `RORS-WEB-009`, a action não executa e o detalhe vai só para o log (`rors.idempotency`).
   - Se a resposta não é guardada depois da execução, o erro vai para o log e a chave fica reservada até o fim do `lease`: a repetição recebe `409` em vez de executar de novo.
   - Uma resposta guardada ilegível é tratada como em andamento até vencer, nunca como chave livre.
   - Com `database` sem um armazenamento registrado (sem `.database()`), o boot falha.
6. **Liberação:** um `5xx`, um prazo estourado ou um pânico liberam a reserva, como em memória. No caminho compartilhado, a liberação roda numa task a partir do `Drop`.
7. **Outros armazenamentos** (Redis, por exemplo) entram com `.provide::<dyn rors::idempotency::IdempotencyStore>(..)`.

## Alternativas consideradas

- **Guardar a chave em claro:** facilitaria depurar, mas a tabela passaria a conter identificadores dos clientes e o escopo com as credenciais. O hash basta para casar a repetição.
- **Prender a linha com `SELECT … FOR UPDATE` durante a execução:** seguraria uma conexão do pool e uma transação aberta pelo tempo da action, e não existe no SQLite. A reserva com prazo não segura nada.
- **Executar sem a reserva quando o banco falha (falha aberta):** manteria a disponibilidade, mas repetiria pagamentos e pedidos justamente quando o cliente está repetindo.
- **Um dono por reserva (token aleatório) para que só ela possa liberar:** evitaria que uma requisição muito atrasada liberasse a reserva de outra. Hoje isso não acontece, porque o `lease` é maior que o prazo de qualquer rota. Fica para quando a porta precisar dele.

## Consequências

- Várias instâncias passam a respeitar a `Idempotency-Key`, ao custo de três consultas no máximo por requisição com chave e de uma tabela a mais.
- Com `database`, uma queda do banco recusa as requisições com chave (`503`), e as sem chave seguem o caminho normal.
- Os limites por processo (`max_keys` e o total de bytes guardados) valem só para `memory`. No banco, o limite é o `ttl` e o corpo de até 1 MiB por resposta.
