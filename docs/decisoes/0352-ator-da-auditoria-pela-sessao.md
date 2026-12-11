# 0352. O ator da auditoria vem da sessão

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0348](0348-auditoria-de-records.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/04](../04-camada-de-dados.md), [docs/09](../09-seguranca.md)

## Contexto

A auditoria de Records ([ADR 0348](0348-auditoria-de-records.md)) grava o ator de `audit::with_actor(..)`. Sem ele, o ator fica nulo. Na prática, cada action que altera um Record auditado precisaria envolver a escrita em `with_actor(sessão.subject(), ..)`. Bastaria uma action esquecer para a trilha perder o autor, e nada avisaria. A sessão já sabe quem está logado (`Session::login`, ADR 0018).

## Decisão

1. **`rors_core::actor` guarda quem faz a requisição num valor de tarefa** (`tokio::task_local!`). `in_request(ator, futuro)` abre o escopo, `set(..)` troca o valor e `current()` o lê. Fora do escopo, `set` não faz nada e `current` devolve `None`. Fica no `rors-core` porque o `rors-web` e o `rors-record` não dependem um do outro. É o mesmo padrão de `read_routing`. O valor é um `RefCell`, que não aloca: um `Arc<Mutex<..>>` custaria uma alocação por requisição e passaria do teto do `rors-bench`.
2. **A camada de sessões abre o escopo com o `subject` da sessão carregada.** `Session::login` passa a valer na mesma requisição, e `Session::logout` zera o ator. Uma action que faz login e grava logo depois já assina a mudança.
3. **`audit::current_actor()` prefere o `with_actor` explícito e, sem ele, usa o ator da requisição.** `with_actor` continua valendo para jobs, tarefas de console e para trocar o ator dentro de uma action, como na representação de outro usuário.
4. **O limite do ator sobe de 255 para 256 bytes, e a coluna `actor` passa a ser `VARCHAR(256)`.** É o limite do `subject` da sessão (`MAX_SUBJECT`). Com 255, um login válido de 256 bytes faria toda escrita auditada falhar com `RORS-DB-042`. O ADR 0348 ainda não foi lançado, então a tabela muda sem migration de ajuste.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `with_actor` explícito em cada action | Um esquecimento apaga o autor sem aviso; a sessão já tem o dado |
| Ator a partir do `Current<T>` ([ADR 0201](0201-current-user.md)) | Só vale nas actions que pedem o extrator e carrega o usuário do banco; o `subject` da sessão já identifica quem age |
| Ler a sessão dentro do `rors-record` | Criaria a dependência `rors-record` → `rors-web` |
| Gravar o ator no `Ctx` | O `Ctx` é do app inteiro, não de uma requisição |

## Consequências

- **Positivas:**
  - toda mudança auditada feita por alguém logado leva o `subject` como ator, sem código na action.
- **Negativas e riscos:**
  - o `subject` vira dado da trilha. Se o app usa e-mail como `subject`, a trilha guarda um dado pessoal; o recomendado é um id (`user:42`);
  - tarefas criadas com `tokio::spawn` dentro da action ficam fora do escopo e gravam sem ator, a menos que usem `with_actor`;
  - quem usa token de API sem sessão continua sem ator automático.
- **Migração e compatibilidade:**
  - aditiva: o ator antes nulo passa a ter o `subject`. Com `with_actor`, nada muda;
  - quem já aplicou `create_audits_table` num banco de desenvolvimento antes desta versão tem a coluna com 255 no PostgreSQL. Como o ADR 0348 não foi lançado, não há migration de ajuste.
- **Fora deste incremento:**
  - o ator vindo de tokens de API;
  - um ator diferente do `subject`, como o id do `Current<T>` ([ADR 0201](0201-current-user.md)).

## Verificação

- **Teste unitário em `crates/rors-core/src/actor.rs`:** `the_actor_lives_in_the_request_and_follows_login_and_logout` cobre o escopo, o `set` fora dele e a troca dentro dele.
- **Teste unitário em `crates/rors-web/src/session.rs`:** `login_and_logout_change_the_request_actor` confere que o `login` e o `logout` trocam o ator na mesma requisição.
- **Teste de ponta a ponta em `examples/hello/tests/categories.rs`:** `an_audited_change_is_signed_by_whoever_is_logged_in`. A `Category` do hello passa a ser `audited`, com a migration `create_rors_audits`. Uma categoria criada com a sessão de "ana" tem "ana" como ator; uma criada sem sessão tem o ator nulo.
- **Teto de alocações do `rors-bench`:** `allocations_per_request_stay_under_the_ceiling` continua abaixo de 35 alocações por requisição além do Axum puro.
- **Teste em `crates/rors/tests/records.rs`:** um ator de 256 bytes cabe na coluna, no SQLite e no PostgreSQL.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o `current_actor` sem o ator da requisição;
  - a camada de sessões sem o `subject`;
  - o `login` sem trocar o ator;
  - o `logout` sem zerar o ator;
  - a coluna `actor` com 255 (o PostgreSQL recusa com `value too long`).
