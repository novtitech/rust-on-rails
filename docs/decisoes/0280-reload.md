# 0280. `reload` nos Records

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0004](0004-records-e-changesets.md), [ADR 0085](0085-update-all.md), [ADR 0148](0148-soft-delete.md)

## Contexto

O ADR 0004 reservou o nome `reload` no `#[derive(Record)]` para um próximo marco, sem gerá-lo. Um Record em memória fica para trás quando a linha muda por outro caminho:

- um `update_all` ou um `increment` no mesmo comando SQL;
- um job, ou outra requisição;
- o `sql!`.

Para ver o valor gravado, a action escrevia `let post = Post::find(post.id, &db).await?`, que repete o tipo e o id e cria outra variável. O `update(&mut self, ..)` já troca `self` pela linha gravada; faltava o mesmo para só reler.

## Decisão

1. **`record.reload(&db).await?`** relê a linha pela chave primária e troca `self` por ela:

   ```rust
   Author::query().filter(authors::id.eq(ana.id)).update_all([authors::age.increment(1)], &db).await?;
   ana.reload(&db).await?;   // `ana.age` agora é o valor gravado
   ```

2. **É o `find`:** mesma consulta, mesmo executor (`&db`, `&ctx.db()` ou `&mut tx`, que vê as escritas da transação) e o mesmo soft delete. Uma linha marcada como apagada não volta.
3. **Erro sem efeito:** se a linha não existir mais, o `reload` devolve `RORS-DB-012` (`404` com `?` numa action) e `self` não muda, como no `update`.
4. **`&mut self`, e não um valor novo,** como o `update`: o Record continua sendo a mesma variável, e o compilador impede de reler enquanto há outra referência a ele.
5. **O nome continua reservado:** uma associação não pode se chamar `reload`. Agora o nome está na lista dos métodos gerados, e `exists` e `preload` seguem previstos.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `fn reload(&self) -> Result<Self>` | Deixa duas cópias, a antiga e a nova, e é o mesmo que o `find`; o ganho do `reload` é trocar a própria variável |
| Reler só as colunas mudadas | Não há como saber quais mudaram fora; a linha inteira é uma consulta pela chave |

## Consequências

- **Positivas:** depois de um `update_all`, de um job ou de um `sql!`, a action relê o Record numa linha, sem repetir o tipo e o id.
- **Negativas:** um Record de usuário com um método próprio chamado `reload` deixa de compilar (método duplicado). O nome estava reservado desde o ADR 0004, então a documentação já pedia para não usá-lo.
- **Fora deste incremento:** `exists` e `preload` como métodos do Record (chegaram no ADR 0281).

## Verificação

- **Teste em `crates/rors/tests/records.rs`:** `reload_rereads_the_row_and_keeps_self_when_it_is_gone` roda no SQLite e no PostgreSQL. Ele confere:
  - a linha mudada por um `update_all` relida, igual ao `find`;
  - a linha apagada por outra cópia, com `RORS-DB-012` e `self` sem mudança;
  - a linha marcada por soft delete, que não volta.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - o `reload` que lê e não troca `self`;
  - o `reload` que engole o erro;
  - a leitura que ignora o soft delete.
