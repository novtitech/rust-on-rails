# 0452. Nível de isolamento e savepoints

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0451](0451-transacao-com-rollback-esperado.md), [ADR 0003](0003-fundacao-da-camada-de-dados.md)

## Contexto

O docs/04 (§4.10) mostrava `ctx.db().begin_with(Isolation::Serializable)` e `tx.savepoint()` com `sp.rollback()`, como se existissem, mas nenhum dos dois estava no código. Havia só `begin`, `commit`, `rollback` e, desde o [ADR 0451](0451-transacao-com-rollback-esperado.md), `Db::transaction`.

Os dois recursos resolvem problemas reais:

- **Isolamento.** O padrão do PostgreSQL é `READ COMMITTED`. Uma conferência de saldo seguida de débito precisa de `SERIALIZABLE`, ou de `REPEATABLE READ`, para não aceitar duas retiradas simultâneas.
- **Savepoints.** No PostgreSQL, um comando que falha aborta a transação inteira: todo comando seguinte recebe `current transaction is aborted` até o rollback. Para tentar uma inclusão que pode ser recusada (um cupom repetido) e seguir, é preciso um savepoint.

## Decisão

1. **`Isolation`** (`ReadCommitted`, `RepeatableRead`, `Serializable`, `#[non_exhaustive]`), exportado em `rors::record`.

2. **`Db::begin_with(isolation)` e `Db::transaction_with(isolation, async |tx| { … })`.**
   - No PostgreSQL, a transação começa com `BEGIN ISOLATION LEVEL …`, pelo `begin_with` do `sqlx`.
   - No SQLite, toda transação já é serializável, o nível mais forte. O pedido é atendido sem mudar nada, e o mesmo código roda nos dois bancos.
   - O `transaction_with` tem as mesmas garantias do `transaction`: confirma com `Ok` e, com `Err`, espera o rollback.
   - A documentação avisa que, com `Serializable`, o `commit` pode falhar com `could not serialize access` e a operação precisa ser repetida. A repetição automática fica de fora.

3. **`Tx::savepoint(async |tx| { … })` em forma de bloco, não um objeto `Savepoint`.**
   - O método roda `SAVEPOINT rors_sp_<n>` e executa o bloco.
   - Com `Ok`, roda `RELEASE SAVEPOINT`. Com `Err`, roda `ROLLBACK TO SAVEPOINT` e `RELEASE SAVEPOINT`, esperando os dois, e devolve o erro do bloco com a transação utilizável.
   - O nome é gerado pelo framework a partir da profundidade (`Tx` conta os savepoints abertos), nunca a partir de entrada de fora, e por isso os savepoints podem ser aninhados.
   - Um objeto `Savepoint` descartado sem `rollback` deixaria gravado o que devia ser desfeito, porque não há `Drop` assíncrono. O bloco não tem esse caminho.

4. **Os testes rodam nos dois bancos** (`both` em `crates/rors/tests/records.rs`):
   - o savepoint que falha desfaz só as próprias escritas, inclusive aninhado, e a transação segue e confirma;
   - no PostgreSQL, `SHOW transaction_isolation` devolve o nível pedido.

   As provas sem a mudança falham:
   - sem o `ROLLBACK TO`, a linha do savepoint que falhou fica;
   - com `BEGIN` simples no PostgreSQL, o nível é `read committed`;
   - sem o `SAVEPOINT`, a transação falha.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Objeto `Savepoint` com `rollback()` e `release()`, como no docs/04 antigo | Descartado sem uma das duas, o que ele gravou ficaria. É o mesmo defeito de RAII sem `Drop` assíncrono que o [ADR 0451](0451-transacao-com-rollback-esperado.md) tirou das transações. |
| Os savepoints aninhados do `sqlx` (`tx.begin()` numa transação) | Devolvem uma `Transaction` com tempo de vida próprio, que não cabe no `Tx` nem nos executores do `rors-record`. O descarte deixaria o rollback para depois, como antes. |
| `SET TRANSACTION ISOLATION LEVEL` depois do `BEGIN` | Funciona, mas é um comando a mais. O `begin_with` do `sqlx` já abre a transação no nível certo. |
| Recusar `Isolation` no SQLite | Obrigaria o app a saber em qual banco está rodando. O SQLite atende qualquer nível com o mais forte. |
| Repetir automaticamente a transação serializável que falha | A repetição depende do que o bloco faz fora do banco (e-mails, chamadas HTTP); fica com quem escreve o bloco. |

## Consequências

- O mesmo código de transação com nível e savepoints roda no SQLite e no PostgreSQL.
- O docs/04 deixa de mostrar uma API que não existia.
- Um savepoint cancelado no meio (o *future* descartado) fica aberto até a transação terminar. A transação, descartada junto, é desfeita.

## Fora deste incremento

- Repetição automática em `could not serialize access` (`transaction_with_retry`) (chegou no [ADR 0455](0455-repeticao-da-transacao-em-conflito.md)).
- `READ ONLY` e `DEFERRABLE` no `begin_with`.
