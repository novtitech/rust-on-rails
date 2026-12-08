# ADR 0149: cabeçalhos expostos no CORS (`security.cors.expose_headers`)

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O ADR 0143 deixou `Access-Control-Expose-Headers` planejado. Sem ele, o JavaScript de outra origem só lê os cabeçalhos simples da resposta (`Content-Type`, `Cache-Control`, `Content-Language`, `Content-Length`, `Expires`, `Last-Modified`, `Pragma`). Um frontend em `app.exemplo.com` não consegue ler, por exemplo, o `ETag` para mandar um `If-Match`, nem um total de paginação num cabeçalho próprio.

## Decisão

- Chave `security.cors.expose_headers`, lista de nomes de cabeçalho, padrão `[]`: nada além dos cabeçalhos simples.
- Com a lista, as respostas comuns a uma origem aceita, nos `paths` cobertos, levam `Access-Control-Expose-Headers` com os nomes em minúsculas e sem repetição. O preflight e as origens recusadas não recebem o cabeçalho.
- Validação no boot (`RORS-SEC-004`):
  - nome inválido é recusado;
  - `*` é recusado: só vale sem credenciais e esconde o que fica exposto, e a lista explícita deixa a decisão revisável;
  - `set-cookie` (e `set-cookie2`) é recusado: o navegador nunca o entrega ao JavaScript, e listá-lo indica uma configuração mal entendida.

## Alternativas consideradas

- **Aceitar `*` sem credenciais:** é o que a especificação permite, mas expõe qualquer cabeçalho que o app venha a enviar no futuro, inclusive de diagnóstico.
- **Expor uma lista padrão (`etag`, `x-request-id`):** o padrão fechado é a regra da docs/17; quem precisa lista.

## Consequências

- `CorsSection` ganhou o campo `expose_headers`; ela é `#[non_exhaustive]` e tem `Default`.
- Várias políticas por escopo continuam planejadas.
