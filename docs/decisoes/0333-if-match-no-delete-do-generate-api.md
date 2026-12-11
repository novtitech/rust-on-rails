# 0333. `If-Match` no `delete` do `rors g api`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0166](0166-if-match.md), [ADR 0332](0332-if-match-no-generate-api.md), [docs/07 `rors generate api`](../07-cli.md)

## Contexto

O [ADR 0332](0332-if-match-no-generate-api.md) pôs o `If-Match` no `update` gerado pelo `rors g api` e deixou o `delete` para depois. Sem ele, um cliente que leu uma versão antiga apaga o registro mesmo que outra pessoa o tenha alterado depois, e a alteração se perde junto. A RFC 9110 §13.1.1 vale para qualquer método que muda o estado, `DELETE` incluso.

## Decisão

1. **O `delete` gerado recebe `if_match: IfMatch`** e confere a etiqueta do registro carregado antes de apagar, como o `update`: `if_match.check(&ETag::of_json(&{Resource}::from(record.clone()))?)?`. A etiqueta é a do `show` sem `?fields=`.
2. **Sem o cabeçalho, apaga como antes**: nenhum cliente que já chama a API quebra.
3. **Com dono, depois da policy**: quem não é dono recebe `403`, nunca `412`, pelo mesmo motivo do [ADR 0332](0332-if-match-no-generate-api.md).
4. **O teste gerado** tenta apagar com a etiqueta de outra versão (`412` com `RORS-WEB-412`), confere que o registro continua lá e então apaga com a etiqueta atual (`204`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Deixar o `delete` sem pré-condição, já que o registro some | Quem apaga a partir de uma versão antiga descarta, sem saber, a alteração que outra pessoa fez depois |
| Uma etiqueta só do `id` no `delete` | Não protegeria nada: o `id` não muda quando o registro é alterado |

## Consequências

- **Positivas:**
  - a API gerada não apaga, sem aviso, um registro alterado depois que o cliente o leu.
- **Negativas e riscos:**
  - o `delete` serializa o registro para calcular a etiqueta, mesmo sem `If-Match`;
  - a conferência e a exclusão não são atômicas (item 6 do [ADR 0166](0166-if-match.md)).
- **Migração e compatibilidade:**
  - só o código gerado daqui para frente.
- **Fora deste incremento:**
  - o `If-Unmodified-Since` gerado, para Records com `updated_at` (continua do [ADR 0332](0332-if-match-no-generate-api.md)).
