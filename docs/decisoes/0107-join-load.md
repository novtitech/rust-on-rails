# 0107. Carregamento por join (`join_load`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0006](0006-associacoes.md), [ADR 0097](0097-for-update.md), [docs/04 §4.9](../04-camada-de-dados.md#49-carregamento-antecipado-com-with)

## Contexto

O `with` carrega associações com uma consulta a mais por associação ([ADR 0006](0006-associacoes.md)). Para um `belongs_to` em que cada Record aponta para um alvo diferente (um pedido e o endereço de entrega dele), são duas idas ao banco onde um `LEFT JOIN` bastaria. A docs/04 previa `.join_load(products::category)` para `belongs_to` e `has_one`.

O query builder gera colunas sem tabela (`"id"`, `"title"`). Num `JOIN`, nomes repetidos dos dois lados ficariam ambíguos, e o código gerado pelo `#[derive(Record)]` lê cada coluna pelo nome.

## Decisão

1. **`QueryOf::join_load(belongs_to)`** devolve `JoinQuery<R, T, F>`, com `all`, `first` e `paginate`. Cada item é o mesmo `With<R, T>` do `with`, ou `With<R, Option<T>>` com a chave opcional, e um `belongs_to` obrigatório sem a linha é o mesmo `RORS-DB-012`.
2. **A consulta principal vira uma subconsulta:** `SELECT "p".<colunas>, "j".<colunas do alvo> AS "j.<coluna>" FROM (<consulta>) AS "p" LEFT JOIN <alvo> AS "j" ON "j"."id" = "p".<chave> ORDER BY <ordem em "p">`. Filtros, ordem, limites e trava continuam sendo gerados como hoje, sem qualificar nomes, e não ficam ambíguos; a autorreferência (`nodes::parent`) funciona. Um `belongs_to` não multiplica linhas, então os limites da subconsulta são os do resultado.
3. **O alvo é lido com um prefixo no `Row`** (`"j."`), sem mudar o código gerado pelo derive: com o prefixo, `row.get("title")` lê `j.title`. Um nome de coluna de Record nunca tem ponto, então o apelido não colide com as colunas da consulta principal.
4. **`for_update` trava só as linhas da consulta principal** (a trava fica na subconsulta) e, como no [ADR 0097](0097-for-update.md), só numa transação (`RORS-DB-032`).
5. **Só `belongs_to`, uma associação por consulta.** O `has_one` com `JOIN` traria todas as linhas do filho e exigiria a janela do `limit_per` dentro do `JOIN`. Combinar com `with` e `then` também fica para depois. A docs/04 registra os dois como planejados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Qualificar todas as colunas do query builder com a tabela | Mudaria o SQL de todas as consultas, `explain` e mensagens, para servir a um recurso |
| Um método `__decode_prefixed` gerado pelo derive | Exigiria recompilar e mudar o contrato do derive; o prefixo no `Row` vale para todo Record existente |
| `join_load` como mais uma forma do `with` | O `with` busca os Records e depois as associações; o `JOIN` muda a busca principal, então o tipo próprio deixa claro o que acontece |

## Consequências

- **Positivas:**
  - um `belongs_to` 1 para 1 carregado em uma consulta, com o mesmo tipo de resultado do `with`.
- **Negativas e riscos:**
  - com muitos Records apontando para poucos alvos, o `JOIN` repete o alvo em cada linha; a documentação indica o `with` nesse caso.
- **Migração e compatibilidade:**
  - método e tipo novos. O `Row` (oculto, usado pelo código gerado) ganhou um segundo campo interno, sem mudança para quem usa o derive.
