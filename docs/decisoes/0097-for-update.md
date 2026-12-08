# 0097. `for_update` e `skip_locked`: travar as linhas lidas

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0022](0022-jobs-no-banco.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

"Ler o saldo, conferir e debitar" perde atualizações quando duas requisições fazem isso ao mesmo tempo: as duas leem o mesmo saldo. A saída é travar a linha na leitura (`SELECT … FOR UPDATE`). Repartir uma fila entre processos pede `SKIP LOCKED`, que o `rors-jobs` já usa em SQL escrito à mão ([ADR 0022](0022-jobs-no-banco.md)). A docs/04 previa `.for_update().skip_locked()`.

## Decisão

1. **`query.for_update()`** trava as linhas lidas até o fim da transação. **`query.skip_locked()`** faz o mesmo, mas pula as linhas que outra transação já travou em vez de esperar. Vale para `all`, `first`, `paginate` e `batches`.
2. **Só dentro de uma transação.** No pool, cada comando é a sua própria transação, e a trava acabaria junto com a consulta. Em vez de fingir que protege, a consulta falha com `RORS-DB-032` antes de ir ao banco.
3. **PostgreSQL:** `FOR UPDATE` e `FOR UPDATE SKIP LOCKED` no fim do `SELECT`.
4. **SQLite:** a cláusula é omitida. O SQLite não trava linhas: ele serializa as escritas no banco inteiro, e uma transação que leu e tenta escrever depois de outra ter escrito recebe um erro do banco em vez de sobrescrever. Não há atualização perdida, mas a espera vira erro. O `skip_locked` não pula nada, porque não há linha travada.
5. **`skip_locked` sozinho já trava:** é `FOR UPDATE SKIP LOCKED`, sem precisar de `for_update` antes, e o último chamado vale.
6. **Fora deste incremento:**
   - `NOWAIT`;
   - `FOR SHARE` e `FOR NO KEY UPDATE`;
   - trava em projeções (`select`), que agrupamentos não aceitam.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar `for_update` no pool | A trava duraria só a consulta: parece proteger e não protege |
| Abrir uma transação escondida no pool | A alteração que vem depois roda fora dela, e o problema continua |
| `skip_locked()` só depois de `for_update()`, com erro em tempo de execução | Dois métodos para dizer a mesma coisa e um erro a mais; `skip_locked` sozinho já é inequívoco |
| `BEGIN IMMEDIATE` no SQLite quando houver `for_update` | A transação já começou quando a consulta roda; mudar o `begin` é outra decisão |

## Consequências

- **Positivas:**
  - travas por linha pelo query builder, sem SQL à mão;
  - o erro no pool aponta o uso que não protege nada.
- **Negativas e riscos:**
  - no SQLite o comportamento é diferente (erro em vez de espera); os testes da aplicação em SQLite não exercitam a espera por linha.
- **Migração e compatibilidade:**
  - API nova (`QueryOf::for_update`, `QueryOf::skip_locked`) e o código `RORS-DB-032`.
