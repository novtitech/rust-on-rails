# 0451. `Db::transaction` e o rollback esperado no erro

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0003](0003-fundacao-da-camada-de-dados.md), [ADR 0348](0348-auditoria-de-records.md), [ADR 0349](0349-auditoria-das-operacoes-em-massa.md), [ADR 0162](0162-gravacao-aninhada.md)

## Contexto

O teste `subcategories_navigate_load_and_filter_by_the_parent` do `hello` falhou uma vez nos gates. Uma leitura logo depois de uma criação recusada pela chave estrangeira voltou `500` com `database table is locked: categories`. Sob carga (60 execuções presas a uma CPU), a falha se repetia 7 vezes.

A causa:

1. `Category` é auditada. A criação abre uma transação própria para gravar a linha e a trilha juntas ([ADR 0348](0348-auditoria-de-records.md)).
2. O `INSERT` falha, e o `?` devolve o erro, descartando a transação sem `rollback`.
3. O `sqlx` desfaz uma transação descartada depois, na thread da conexão, sem esperar.
4. No SQLite em memória dos testes, as conexões do pool compartilham o cache (`cache=shared`). Até o rollback rodar, a transação segura a trava da tabela, e a requisição seguinte, em outra conexão, recebe `SQLITE_LOCKED_SHAREDCACHE` (código 262). Esse erro não espera o `busy_timeout`.

O mesmo vale para toda transação aberta pelo framework (`create_all`, `upsert` auditado, escritas aninhadas, operações em massa auditadas). Vale também para a do app que usa `db.begin()` e sai por um `?` antes do `commit`.

## Decisão

1. **As transações que o framework abre esperam o rollback no erro.**
   - `audit::Scoped::finish(result)` e `audit::finish_tx(tx, result)` confirmam com `Ok` e, com `Err`, chamam `rollback().await` antes de devolver o erro.
   - Elas valem para a criação, a alteração, a exclusão, a exclusão definitiva e a restauração auditadas, para o `create_all`, o `upsert` auditado, as escritas aninhadas e as operações em massa auditadas.
   - Se o rollback falhar, o erro vai para o log (`warn`) e quem chamou recebe o erro original da escrita.

2. **`Db::transaction(async |tx| { … })` para o app.** O método roda o bloco numa transação:
   - confirma com `Ok`;
   - com `Err`, desfaz, espera o rollback terminar e devolve o erro do próprio bloco;
   - aceita qualquer erro `E: From<DbError>`, como `AppError` e `DbError`;
   - usa *closures* assíncronas (`AsyncFnOnce(&mut Tx)`), estáveis desde o Rust 1.85, abaixo do MSRV 1.94 do workspace.

   O `begin`/`commit` manual continua existindo, para quem precisa de savepoints ou do `Tx` fora de um bloco.

3. **Testes de regressão que pegam a corrida sem carga.**
   - Cada teste faz 3000 escritas que falham, cada uma seguida de uma leitura por uma segunda conexão do mesmo banco, fora do pool.
   - Sem a correção, o da criação auditada falhou 10 de 10 vezes; o do `Db::transaction`, com o rollback trocado por um descarte, falha na rodada 10.
   - Com a correção, a reprodução sob carga caiu de 7 falhas em 60 para 0.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma conexão só no pool do SQLite em memória | Serializa tudo e deixa o rollback pendente rodar antes do próximo uso. Mas um código que segura uma transação e pede outra conexão ao pool travaria até o `acquire_timeout`, e testes de concorrência deixariam de testar concorrência. |
| `PRAGMA read_uncommitted` no cache compartilhado | Tira a trava das leituras, mas elas passariam a ver o que ainda não foi confirmado, e as escritas continuariam se travando. |
| Repetir a operação que recebe `SQLITE_LOCKED` | Esconde a causa e não ajuda quem lê no meio do caminho; a transação esquecida continua aberta. |
| Só documentar que o `?` deixa o rollback para depois | O framework cometia o mesmo erro nas próprias escritas; texto não corrige código. |

## Consequências

- Uma escrita que falha devolve o erro só depois do rollback, alguns microssegundos a mais no caminho de erro e nenhum no de sucesso.
- O `Db::transaction` passa a ser o jeito recomendado de agrupar escritas no app.
- Uma transação cancelada no meio (o *future* descartado por um timeout) ainda é desfeita só ao ser descartada, sem esperar, porque não há `Drop` assíncrono.

## Fora deste incremento

- `transaction_with(Isolation::…)` e savepoints dentro do `Db::transaction` (chegaram no [ADR 0452](0452-isolamento-e-savepoints.md)).
- Um lint que aponte `begin()` seguido de `?` antes do `commit` no código do app.
