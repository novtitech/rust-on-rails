# 0100. `limit_per`: no máximo N linhas associadas por Record no `with`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), [ADR 0099](0099-preload-aninhado.md), [docs/04 §4.9](../04-camada-de-dados.md#49-carregamento-antecipado-com-with)

## Contexto

O `with` de um `has_many` carrega todas as linhas associadas de cada Record. "Os 20 posts mais recentes, cada um com os 3 últimos comentários" trazia todos os comentários de cada post. O `has_one` tinha o mesmo custo escondido: buscava todas as linhas e ficava com a primeira. A docs/04 previa `.with(products::reviews.filter(..).order(..).limit_per(3))`, com window function.

## Decisão

1. **`authors::posts.limit_per(n)`** num `has_many` dá um `LimitPer`, que o `with` aceita como qualquer associação: sozinho, numa tupla ou antes de um `then`. Cada Record recebe no máximo `n` linhas.
2. **Quais linhas:** as primeiras na ordem da associação (`order = ".."` do [ADR 0082](0082-escopo-e-ordem-de-associacoes.md), depois o `id`), e só as do `scope`. Para "os 3 últimos", declara-se uma associação com `order = "id desc"`.
3. **Uma consulta,** com `ROW_NUMBER() OVER (PARTITION BY <chave> ORDER BY …)` numa subconsulta e `WHERE rank <= n`, nos mesmos blocos de chaves do `with`. O SQLite (3.25 ou mais novo) e o PostgreSQL aceitam a mesma forma.
4. **O `has_one` passa a usar o mesmo mecanismo,** com `n = 1`: o resultado é o mesmo, e só uma linha por Record sai do banco.
5. **Fora deste incremento:** filtro e ordem escritos na hora (`.filter(..).order(..)` no descritor). O descritor é `Copy` e guarda funções, não consultas; filtros dinâmicos pedem outro tipo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma consulta com `LIMIT` por Record | Volta o N+1 que o `with` existe para evitar |
| `LATERAL JOIN` | Não existe no SQLite |
| Buscar tudo e cortar na memória | É o custo que o recurso existe para evitar |

## Consequências

- **Positivas:**
  - listas com prévia das linhas associadas, com memória e tráfego limitados;
  - o `has_one` deixa de trazer todas as linhas de cada Record.
- **Negativas e riscos:**
  - o limite usa só o escopo e a ordem declarados; um recorte diferente pede outra associação nomeada.
- **Migração e compatibilidade:**
  - API nova (`HasMany::limit_per`, `LimitPer`). O `with` de `has_one` devolve o mesmo resultado com outro SQL.
