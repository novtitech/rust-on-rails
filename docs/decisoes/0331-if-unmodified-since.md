# 0331. `If-Unmodified-Since`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0166](0166-if-match.md), [ADR 0330](0330-last-modified.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O [ADR 0166](0166-if-match.md) trouxe a concorrência otimista pela etiqueta (`If-Match`) e deixou o `If-Unmodified-Since` para depois. Com o `Last-Modified` do [ADR 0330](0330-last-modified.md), o cliente que guarda só a data, como muitos caches e bibliotecas HTTP, ainda não tinha como dizer "só altere se ninguém mexeu depois disso".

## Decisão

1. **`rors::IfUnmodifiedSince`**, um extrator que lê a data e, como o `IfMatch`, nunca recusa sozinho. A action confere depois de carregar o recurso, com `if_unmodified_since.check(&last_modified)?`:
   - sem data, passa;
   - com ela, o recurso não pode ter mudado depois: o `Last-Modified` atual precisa ser igual ou anterior.
2. **Ignorado, como manda a RFC 9110 §13.1.4:**
   - quando a requisição também traz `If-Match`: a etiqueta é mais precisa que a data;
   - quando o valor não é uma data HTTP. A leitura é a do `http_date` do [ADR 0330](0330-last-modified.md): três formatos, até 64 bytes.
3. **Erro:** `412` com o mesmo `RORS-WEB-412` do `If-Match`, porque o significado é o mesmo (a pré-condição falhou). A mensagem fala da data: busque a versão atual, com o `Last-Modified` novo, e refaça a alteração.
4. **Sem `require`:** exigir uma pré-condição já é o `if_match.require(..)`. Uma segunda forma de exigir, pela data, recusaria quem manda `If-Match`.
5. **No exemplo:** o `categories.update` do `hello` confere o `If-Match` e o `If-Unmodified-Since`, com o `updated_at` como data.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Recusar com `400` uma data inválida | A RFC manda ignorar; o cliente perderia a escrita por um cabeçalho que ele não precisava mandar |
| Código novo (`RORS-WEB-412` só para o `If-Match`) | É a mesma falha para quem chama: a versão mudou. Um código por cabeçalho obrigaria o cliente a tratar dois iguais |
| Conferir no middleware | A camada não sabe a data do recurso antes da action carregá-lo |

## Consequências

- **Positivas:**
  - clientes que guardam só a data também evitam sobrescrever a alteração de outra pessoa.
- **Negativas e riscos:**
  - a data tem resolução de segundos: duas alterações no mesmo segundo passam pela conferência. O `If-Match` não tem essa janela, e a conferência e a gravação continuam não atômicas (item 6 do [ADR 0166](0166-if-match.md)).
- **Migração e compatibilidade:**
  - extrator novo, no prelude; o `categories.update` do exemplo passa a aceitar o cabeçalho.
- **Fora deste incremento:**
  - o `If-Match` e o `If-Unmodified-Since` gerados pelo `rors g api` (continua do [ADR 0166](0166-if-match.md); o `If-Match` chegou no [ADR 0332](0332-if-match-no-generate-api.md)).
