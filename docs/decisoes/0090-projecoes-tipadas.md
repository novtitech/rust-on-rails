# 0090. `select`: projeções tipadas de uma ou mais colunas

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0005](0005-query-builder-e-colunas-tipadas.md), [ADR 0086](0086-agregacoes-simples.md), [docs/04 §4.4](../04-camada-de-dados.md#44-nível-2-query-builder-tipado-segurança-do-diesel)

## Contexto

O query builder sempre devolve o Record inteiro. Para preencher um `<select>` com nomes, exportar duas colunas de uma tabela larga ou juntar ids para outra consulta, isso lê e decodifica colunas que ninguém usa, inclusive textos grandes e binários. A docs/04 prevê `select` com tuplas tipadas, junto com o join. A projeção sobre a própria tabela não depende do join e cobre esses casos.

## Decisão

1. **`QueryOf::select(projeção) -> Selected<R, P>`**, com `.all(&db)` e `.first(&db)`:
   - uma coluna (`authors::name`) devolve `Vec<String>`, no tipo da coluna;
   - uma tupla de até 4 colunas (`(authors::id, authors::age)`) devolve `Vec<(AuthorId, Option<i32>)>`.
2. **Tipos conferidos na compilação** pela trait selada `Projection<R>`: só colunas do próprio Record entram, e o tipo de cada posição vem da coluna (`Option<T>` nas anuláveis, `Id<T>` nas chaves).
3. **A consulta vale inteira:** filtros, ordem, `limit` e `offset`. O `first` usa `LIMIT 1` e respeita o `offset`, como no Record.
4. **Apelidos posicionais** (`"name" AS "p0"`): a mesma coluna pode aparecer duas vezes, e a leitura não depende do nome.
5. **Fora deste incremento:** colunas de outra tabela (precisa do join), expressões e agregações na projeção (`group_by`), e tuplas com mais de 4 colunas (para isso, o Record inteiro ou um `sql!` com `#[derive(Row)]`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `pluck(col)` só de uma coluna | Resolve um caso; a tupla cobre também os pares id-nome, e uma coluna é o caso de tamanho 1 |
| Projeção para um struct (`select_as::<T>()`) | O `#[derive(Row)]` com `sql!` já faz isso, com SQL livre; aqui o ganho é não escrever SQL |
| Esperar o join | Os usos comuns são na própria tabela e ficariam sem solução tipada até lá |

## Consequências

- **Positivas:**
  - consultas que leem só o que usam, com o tipo do resultado decidido pelas colunas.
- **Negativas e riscos:**
  - `Projection` e `Selected` entram na API pública; por serem selados, o join pode ampliá-los sem quebrar ninguém.
- **Migração e compatibilidade:**
  - API nova, sem mudança no que existe.
