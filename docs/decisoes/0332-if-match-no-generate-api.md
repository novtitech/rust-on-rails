# 0332. `If-Match` no `update` do `rors g api`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0044](0044-generate-api.md), [ADR 0166](0166-if-match.md), [ADR 0331](0331-if-unmodified-since.md), [docs/07 `rors generate api`](../07-cli.md)

## Contexto

O [ADR 0166](0166-if-match.md) trouxe a concorrência otimista pela etiqueta: o extrator `IfMatch` e o `ETag::of_json`, com `412` (`RORS-WEB-412`) quando o cliente edita uma versão que não é mais a atual. Só o exemplo `hello` usava isso. O `update` gerado pelo `rors g api` gravava qualquer `PATCH`, e duas pessoas editando o mesmo recurso perdiam uma das alterações sem aviso. O ADR 0166 e o [ADR 0331](0331-if-unmodified-since.md) deixaram o gerador para depois.

## Decisão

1. **O `update` gerado recebe `if_match: IfMatch`** e confere a etiqueta do recurso carregado antes de gravar: `if_match.check(&ETag::of_json(&{Resource}::from(record.clone()))?)?`. A etiqueta é a do JSON que o `show` devolve sem `?fields=`, a mesma do `ETag` automático do `GET` ([ADR 0163](0163-etag.md)). O cliente copia o `ETag` do `show` para o `If-Match`.
2. **A resposta leva o `ETag` da versão nova**: o `update` devolve `(ETag, Json<{Resource}>)`, e o cliente pode encadear outra edição sem um `GET` no meio.
3. **Sem o cabeçalho, nada muda**: o `PATCH` sem `If-Match` continua gravando, como antes. Exigir a pré-condição (`if_match.require(..)`, `428`) fica a critério da aplicação; o gerador não quebra os clientes que já existem.
4. **Com dono (`--owner`), a conferência vem depois da policy**: quem não é dono recebe `403` da `authorize!`, nunca `412`. Assim um estranho não descobre, pela etiqueta, se acertou a versão de um recurso que não é dele.
5. **O teste gerado cobre os dois lados**: lê o `ETag` do `show`, recebe `412` com `RORS-WEB-412` para uma etiqueta de outra versão e `200` com `ETag` novo para a etiqueta atual.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar também o `If-Unmodified-Since` | Exige um `updated_at` no Record, que o `rors g api` não pode supor; quem tem a coluna acrescenta a conferência com uma linha ([ADR 0331](0331-if-unmodified-since.md)) |
| Exigir o `If-Match` (`428` sem ele) no código gerado | Quebraria todo cliente que já chama a API; a aplicação liga com `require` quando quiser |
| Conferir antes da policy | Um `412` para quem não é dono revelaria que o recurso existe e qual versão ele tem |

## Consequências

- **Positivas:**
  - a API gerada evita a perda silenciosa de alterações concorrentes, sem código à mão.
- **Negativas e riscos:**
  - o `update` calcula uma etiqueta a mais (serializa o recurso antes de gravar), mesmo sem `If-Match`;
  - a conferência e a gravação não são atômicas (item 6 do [ADR 0166](0166-if-match.md)).
- **Migração e compatibilidade:**
  - só o código gerado daqui para frente; o que já foi gerado não muda. A resposta do `update` gerado ganha o cabeçalho `ETag`.
- **Fora deste incremento:**
  - o `If-Unmodified-Since` gerado, para Records com `updated_at`;
  - o `If-Match` no `delete` gerado (chegou no [ADR 0333](0333-if-match-no-delete-do-generate-api.md)).
