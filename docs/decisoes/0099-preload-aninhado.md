# 0099. Carregamento antecipado aninhado com `then`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [docs/04 §4.9](../04-camada-de-dados.md#49-carregamento-antecipado-com-with)

## Contexto

O `with` carrega associações dos Records da consulta, uma consulta por associação ([ADR 0006](0006-associacoes.md)). Um segundo nível (posts com o autor e os outros posts do autor, ou categorias com a mãe e a avó) obrigava a ação a juntar ids e montar mapas à mão, ou caía em N+1. A docs/04 previa `.with(products::category.then(categories::parent))`.

## Decisão

1. **`associação.then(próxima)`** carrega a associação e, para os Records que ela trouxe, a `próxima`. A `próxima` é qualquer coisa que o `with` aceita, dos Records carregados: um descritor, uma tupla de até quatro ou outro `then`.
2. **O formato se mantém:** onde o `with` daria `T`, `Option<T>` ou `Vec<T>`, o `then` dá `With<T, _>`, `Option<With<T, _>>` ou `Vec<With<T, _>>`. O acesso continua sem `Result`, porque o tipo prova o carregamento.
3. **Uma consulta a mais por nível,** com os alvos de todos os Records juntos, nos mesmos blocos de chaves do `with`.
4. **Alvo repetido é carregado uma vez:** o mesmo autor de vários posts recebe a associação seguinte uma vez, e o resultado é copiado para cada post. Por isso o alvo e o que ele carrega precisam ser `Clone`, como o alvo de `belongs_to` já precisava.
5. **Fora deste incremento:** preload filtrado com limite por pai (`limit_per`) e carregamento por join (`join_load`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Caminho por texto (`"category.parent"`) | Erro de nome só em tempo de execução e tipo do resultado desconhecido |
| Carregar o segundo nível para cada cópia do alvo | Com `has_many` no segundo nível, só a primeira cópia receberia as linhas; com mais consultas, voltaria o N+1 |
| `then` no `WithQuery`, depois do `with` | Ficaria ambíguo a qual associação da tupla o próximo nível pertence |

## Consequências

- **Positivas:**
  - árvores de dois ou mais níveis sem N+1 e com tipos conferidos.
- **Negativas e riscos:**
  - o tipo do resultado cresce com o aninhamento; a ação monta o DTO com `into_parts()`, como no `with` simples;
  - a exigência de `Clone` no alvo de `has_many` quando ele vem depois de um `then`.
- **Migração e compatibilidade:**
  - API nova (`then` nos descritores, `Then` e `Nest`).
