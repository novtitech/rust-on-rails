# 0342. `Last-Modified` no `Download` de arquivos e `Download::revalidate`

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0330](0330-last-modified.md), [ADR 0206](0206-download-de-arquivo.md), [ADR 0177](0177-resposta-download.md), [ADR 0163](0163-etag.md), [docs/08](../08-sistema-web.md)

## Contexto

O [ADR 0330](0330-last-modified.md) criou o `Last-Modified` e o `304` por `If-Modified-Since`, mas deixou o `Download` de arquivos para depois. O `Download::file` ([ADR 0206](0206-download-de-arquivo.md)) já abre o arquivo pelo `ServeFile` do `tower-http`, que calcula o `Last-Modified` pela data do arquivo, mas a resposta descartava esse cabeçalho.

Além disso, todo `Download` sai com `Cache-Control: no-store` ([ADR 0177](0177-resposta-download.md)), e uma resposta `no-store` nunca recebe `304` (ADR 0330, item 3). Para um manual em PDF ou uma planilha de preços que muda pouco, o navegador baixa o arquivo inteiro a cada vez, sem como evitar.

## Decisão

1. **`Download::file` leva o `Last-Modified`** com a data de modificação do arquivo, lida pelo `ServeFile` na abertura.
2. **`Download::revalidate()`** troca `no-store` por `Cache-Control: private, no-cache`. O navegador guarda uma cópia, mas confere com o servidor antes de usá-la. Com o `Last-Modified` do arquivo (ou o `ETag` automático de um corpo pequeno), a camada do ADR 0330 responde `304` sem corpo enquanto o arquivo não mudar. `private` mantém a cópia fora de caches compartilhados.
3. **O padrão continua `no-store`.** Um arquivo costuma ter dado do usuário; quem chama `revalidate()` decide que a cópia no navegador é aceitável.
4. **Sem método `last_modified` no `Download`:** para um `Download::new`, a tupla `(LastModified, Download)` do ADR 0330 já põe o cabeçalho. Uma forma só de fazer.
5. **No exemplo:** o `home.download_revalidated` do `hello` (`GET /arquivos/Cargo.toml`) usa `revalidate()`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Revalidar todo `Download::file` por padrão | Deixaria no disco do navegador arquivos com dados do usuário sem que a aplicação pedisse |
| `Cache-Control` livre (`.cache_control("…")`) | Permite `public` num arquivo privado sem perceber; os dois modos cobrem o uso comum, e quem precisa de outro monta a resposta à mão |
| `Range` e `If-Range` no `Download::file` | Outro recurso (retomar download); fica para outro incremento |

## Consequências

- **Positivas:**
  - um arquivo revalidável sai com `304` enquanto não muda, sem reler o disco nem enviar o corpo;
  - o `Last-Modified` aparece também nos downloads `no-store`, útil para quem lê a resposta.
- **Negativas e riscos:**
  - a data de modificação do arquivo revela quando ele mudou pela última vez; para a maioria dos arquivos isso não é sensível, e o mesmo dado já aparecia no `ServeFile` dos arquivos estáticos.
- **Migração e compatibilidade:**
  - aditiva: o `Download::file` ganha um cabeçalho, e o `revalidate()` é novo.
- **Fora deste incremento:**
  - `Range` e `If-Range` no `Download::file`, para retomar um download interrompido.
