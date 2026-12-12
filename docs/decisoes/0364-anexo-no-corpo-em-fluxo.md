# 0364. Nome de arquivo no corpo em fluxo

- **Status:** Proposta
- **Data:** 2026-12-11
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0177](0177-resposta-download.md), [ADR 0363](0363-corpo-em-fluxo.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

O caso mais comum do `StreamBody` (ADR 0363) é uma exportação: um CSV montado linha a linha que o navegador deve baixar como arquivo. Sem `Content-Disposition: attachment`, o navegador mostra o CSV na aba. A action poderia montar o cabeçalho sozinha, numa tupla, mas aí cada uma repetiria a limpeza do nome. Um nome vindo de dados (o nome de um cliente, de um relatório) com `"`, `;` ou quebra de linha injetaria parâmetros no cabeçalho. O `Download` (ADR 0177) já limpa o nome e codifica os acentos pela RFC 8187.

## Decisão

1. **`StreamBody::attachment(nome)` põe `Content-Disposition: attachment`** com o nome limpo e codificado pelas mesmas funções do `Download`:
   - sem diretórios nem controles, com até 255 caracteres; um nome vazio vira `download`;
   - em ASCII no `filename`, com `"`, `\` e `%` trocados por `_`;
   - com outros caracteres, também em `filename*=UTF-8''…`.
2. **`StreamBody::filename()` devolve o nome já limpo**, como o `Download::filename()`, para a action e os testes conferirem.
3. **Sem `attachment`, nada muda:** a resposta sai sem `Content-Disposition`, e o navegador decide.
4. **O `Download` não muda de comportamento.** A montagem do cabeçalho sai do método dele para uma função do crate, usada pelas duas respostas.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A action monta o cabeçalho numa tupla | Cada action repetiria a limpeza do nome, e um nome com `"` ou `;` injetaria parâmetros |
| `Download::stream(nome, stream)` | Duas APIs para o corpo em fluxo; o canal e o NDJSON do `StreamBody` ficariam de fora |
| `inline` com nome (`Content-Disposition: inline; filename=…`) | Nenhum caso pediu; fica para quando pedir |

## Consequências

- **Positivas:**
  - uma exportação em fluxo baixa como arquivo com uma chamada;
  - o nome sai limpo igual ao do `Download`, pela mesma função.
- **Negativas e riscos:**
  - o nome perde o que a limpeza tira (diretórios, controles, o que passa de 255 caracteres).
- **Migração e compatibilidade:** aditiva: `StreamBody::attachment` e `StreamBody::filename` são novos.

## Verificação

- **Teste unitário em `crates/rors-web/src/stream_body.rs`:**
  - `an_attachment_carries_the_cleaned_filename_like_a_download`: diretórios e acentos, e um nome hostil com `"`, `;` e `\r\n` que não injeta cabeçalho;
  - `a_finished_channel_delivers_every_chunk_and_ends_the_body` confere que, sem `attachment`, não há `Content-Disposition`.
- **Teste de ponta a ponta em `examples/hello/tests/stream_body.rs`:** o CSV em fluxo sai com o nome acentuado no `filename*`.
- **Os testes do `Download`** continuam passando com a função compartilhada.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - o cabeçalho montado e não inserido na resposta;
  - o nome guardado sem a limpeza.

## Fora deste incremento

- `inline` com nome de arquivo.
- A compressão do corpo em fluxo.
