# 0177. Resposta `Download`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0170](0170-respostas-rest.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

A tabela de respostas da docs/08 prevê `Stream<S>` e `Download`. Para entregar um arquivo, a action precisava montar o `Content-Disposition` à mão. O nome costuma vir do usuário (o título de um relatório, o nome de um anexo), e os erros comuns são:

- aspas ou `;` no nome, que acrescentam parâmetros;
- quebra de linha, que o `HeaderValue` recusa, e a action responde com erro;
- `../` ou um caminho do Windows no nome sugerido;
- acentos sem `filename*`, que cada navegador interpreta de um jeito.

## Decisão

1. **`rors::Download::new(nome, conteúdo)`** responde `200` com:
   - o conteúdo em memória (`impl Into<Bytes>`: `String`, `Vec<u8>`, `&'static str`);
   - `Content-Type: application/octet-stream`, que `.content_type("text/csv; charset=utf-8")` troca. Um valor que não cabe num cabeçalho vira `500`;
   - `Content-Disposition: attachment`;
   - `Cache-Control: no-store`, porque arquivo costuma ter dado do usuário. Com isso, o `ETag` automático não se aplica ([ADR 0163](0163-etag.md)).
2. **O nome vem limpo:**
   - fica só o que vem depois da última `/` ou `\`, sem caracteres de controle, com até 200 caracteres e sem os espaços das pontas;
   - vira `download` quando nada sobra ou sobra só `.`/`..`;
   - vai em `filename="…"` só com ASCII: acentos, `"`, `\` e `%` viram `_`;
   - quando o original difere, vai também em `filename*=UTF-8''…` (RFC 6266 e RFC 8187), em `%XX`;
   - o `Content-Disposition` resultante é sempre um cabeçalho válido.
3. **Sempre `attachment`:** `inline` deixaria o navegador abrir um HTML ou SVG enviado pelo usuário na origem da aplicação. A CSP e o `nosniff` mitigam, mas não é o padrão.
4. **Fora deste incremento:** `Stream<S>` e o download em streaming, que dependem do trait `Stream` (`futures-core`), uma dependência nova a decidir; e o `Range`.
5. **No exemplo:** `GET /notas/{nome}` (`home.download`) no `hello`.

## Alternativas consideradas

- **Recusar nomes com caracteres especiais (`500`):** o nome costuma vir do usuário, e limpar é o comportamento útil.
- **`Cache-Control` público por padrão:** um proxy compartilhado guardaria o arquivo de um usuário e o entregaria a outro.

## Consequências

- **Positivas:** a forma óbvia de entregar um arquivo é a segura, com qualquer nome.
- **Negativas:** o arquivo vai inteiro na memória. Para arquivos grandes, o streaming é planejado.
