# 0206. `Download::file`: arquivo do disco em streaming

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0177](0177-resposta-download.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

O `Download` (ADR 0177) põe o nome seguro no `Content-Disposition`, mas recebe o conteúdo inteiro em memória (`Bytes`). Um backup, um vídeo ou um relatório de centenas de MB, multiplicado pelas requisições simultâneas, esgota a memória do processo. A docs/08 registrava o download em streaming como planejado.

O `tower-http`, já no workspace com a feature `fs`, tem o `ServeFile`: ele abre o arquivo e o envia em blocos de 64 KiB, com `Content-Length`. Não é preciso dependência nova.

## Decisão

1. **`Download::file(nome, caminho).await -> Result<Download, AppError>`** abre o arquivo e devolve um `Download` cujo corpo é lido do disco em blocos enquanto a resposta é enviada. O `nome` passa pela mesma limpeza do `Download::new`, e a resposta tem os mesmos cabeçalhos:
   - `Content-Disposition: attachment`;
   - `application/octet-stream`, que `.content_type(..)` troca, em vez do tipo adivinhado pela extensão;
   - `Cache-Control: no-store`.

   A resposta também traz o `Content-Length` do arquivo.
2. **Erros antes do `200`:**
   - um arquivo que não existe, ou um diretório, é `404` (`Arquivo não encontrado.`);
   - uma falha ao abrir é `500`, com o motivo só no log.

   O diretório é conferido antes (num `spawn_blocking`), porque no Linux ele abre como arquivo e o erro só viria no meio do envio, com o `200` já mandado.
3. **O caminho é da aplicação:** um caminho com `..` é recusado com `500`, como erro de programação. A documentação manda conferir um nome vindo do cliente contra uma lista ou um registro antes de virar caminho. O framework não adivinha uma raiz permitida.
4. **`Download` deixa de ser `Clone` e `PartialEq`:** um corpo em streaming só pode ser lido uma vez. O tipo ainda não saiu numa versão (está em `[Não lançado]`), então não há quebra para quem usa uma versão publicada.
5. **Sem `Range`:** a resposta é sempre o arquivo inteiro, em `200`. Retomar downloads com `206` fica para quando for pedido.

## Alternativas consideradas

- **Um tipo `Stream<S>` genérico sobre qualquer `Stream` de bytes:** cobriria também corpos gerados aos poucos, mas exige `futures-core` na API pública, uma decisão de dependência que continua em aberto. O arquivo do disco é o caso mais comum e não precisa disso.
- **`tokio::fs::File` lido à mão:** exigiria a feature `fs` do `tokio` no workspace e reimplementar o que o `ServeFile` já faz e testa.
- **Confinar o caminho a uma raiz configurada (`ServeDir`):** é certo para servir uma pasta pública por URL, mas aqui o caminho vem do registro da aplicação, que já sabe onde guardou o arquivo.

## Consequências

- Arquivos grandes saem com memória constante por requisição, com o mesmo nome seguro e os mesmos padrões do `Download::new`.
- O `Stream<S>` para corpos que não são arquivos continua planejado.
