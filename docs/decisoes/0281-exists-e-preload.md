# 0281. `exists` e `preload` nos Records

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0006](0006-associacoes.md), [ADR 0280](0280-reload.md)

## Contexto

O ADR 0004 reservou três nomes no `#[derive(Record)]` para próximos marcos: `reload` (gerado no ADR 0280), `exists` e `preload`. Os outros dois cobrem dois casos comuns:

- **Saber se um id existe.** Para conferir um id antes de agendar um job, a action escrevia `Post::query().filter(posts::id.eq(id)).exists(&db)`, ou lia a linha inteira com `find` só para descartá-la.
- **Carregar associações de Records já lidos.** O `with` (ADR 0006) só funciona a partir de uma consulta. Para Records que vieram de outro caminho, como um `find`, um `find_by`, um `sql!` ou uma lista montada na action, era preciso refazer a consulta ou navegar Record por Record, com uma consulta por Record (N+1).

## Decisão

1. **`Post::exists(id, &db)`** devolve `bool` sem ler as colunas, pela mesma consulta do `query().exists(..)`. Com `#[record(soft_delete)]`, uma linha marcada como apagada não existe.
2. **`record.preload(associações, &db)`** carrega as associações de um Record já lido e devolve o mesmo `With` do `query().with(..)`. Aceita um descritor ou uma tupla, com `then`, `filter` e `limit_per`:

   ```rust
   let author = Author::find(id, &db).await?;
   let row = author.preload((authors::posts, authors::sample), &db).await?;   // With<Author, (Vec<Post>, Option<Sample>)>
   ```

3. **`rors::record::preload(records, associações, &db)`** faz o mesmo para uma lista:
   - devolve um `Vec<With<..>>` na ordem recebida;
   - faz uma consulta por associação, como o `with`, e não uma por Record;
   - existe para que um laço com `record.preload(..)` não seja o caminho óbvio para uma lista;
   - uma lista vazia não vai ao banco.
4. **Os erros são os do `with`:** `RORS-DB-012` se um `belongs_to` obrigatório apontar para uma linha que não existe, e `RORS-DB-003` em falha do banco.
5. **`preload` consome o Record,** que passa para dentro do `With`, como no `with`. O `With` dá acesso a ele por `Deref` e o devolve com `into_parts()`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `exists` devolvendo `Result<(), DbError>` com `404` | O uso comum é decidir um caminho; para o `404`, o `find` já existe |
| `preload(&mut self)` guardando as associações no Record | O Record só tem colunas (ADR 0006); as associações carregadas vivem no `With`, com o tipo do que foi carregado |
| Só o `preload` de um Record | Uma lista viraria um laço com uma consulta por Record, o N+1 que o `with` evita |

## Consequências

- **Positivas:**
  - conferir um id custa uma consulta sem colunas;
  - Records lidos por qualquer caminho ganham o mesmo carregamento do `with`, sem N+1.
- **Negativas:** um Record de aplicação com um método próprio chamado `exists` ou `preload` deixa de compilar (método duplicado). Os nomes estavam reservados desde o ADR 0004, e a documentação já pedia para não usá-los.
- **Fora deste incremento:** nenhum nome reservado fica pendente no `#[derive(Record)]`.

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `exists_and_preload_work_on_records_already_read` roda no SQLite e no PostgreSQL. Ele confere:
  - o `exists` de uma linha que existe, de uma apagada e de uma marcada por soft delete;
  - o `preload` de uma tupla (`has_many` e `has_one`) num autor, igual ao `query().with(..).first(..)`;
  - o `preload` de um `belongs_to` num post;
  - o `rors::record::preload` numa lista, com cada post e o próprio autor na ordem recebida, e numa lista vazia.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `exists` sem filtrar pelo id;
  - o `exists` sem o soft delete;
  - o `preload` da lista com os alvos fora de ordem.
