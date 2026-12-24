# 0456. Tipo do arquivo pelo conteúdo no upload

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0438](0438-upload-multipart.md), [ADR 0440](0440-upload-no-scaffold.md), [ADR 0454](0454-envio-direto-no-scaffold.md), [docs/09](../09-seguranca.md)

## Contexto

O docs/09 pede que o tipo de um upload seja conferido pelos primeiros bytes (*magic bytes*), e os ADRs [0438](0438-upload-multipart.md) e [0440](0440-upload-no-scaffold.md) deixaram isso para depois. Até aqui, o `put_upload` gravava qualquer conteúdo e repassava o nome e o `Content-Type` que o cliente declarou, sem conferir nada.

O nome e o `Content-Type` são escolhidos por quem envia. Um formulário de "foto do perfil" aceitava um SVG com `<script>` declarado como `image/png`, ou um HTML chamado `foto.png`. O download do `rors-storage` sai sempre como anexo (`Content-Disposition: attachment`): servido pela aplicação, com `application/octet-stream` e `X-Content-Type-Options: nosniff`; pela URL pré-assinada do `s3`, como anexo pedido ao bucket. O navegador o baixa em vez de executá-lo. Mesmo assim:

- o app não tinha como recusar o que não é o tipo esperado;
- o arquivo podia ser servido inline por outro caminho, como um CDN ou uma URL pública do bucket;
- outra parte do sistema podia processá-lo como imagem ou PDF.

## Decisão

1. **`FileKind`, o tipo pelo começo do arquivo.**
   - **Tipos reconhecidos:** `Pdf`, `Png`, `Jpeg`, `Gif`, `Webp` e `Zip`. Os formatos do Office são ZIP por dentro e aparecem como `Zip`.
   - **Assinaturas:** são as fixas e públicas de cada formato, sem dependência nova. `FileKind::detect(&bytes)` olha no máximo os primeiros 12 bytes (`SIGNATURE_BYTES`, a do WebP) e devolve `None` quando nenhuma assinatura bate.
   - **Texto fora:** SVG, HTML, CSV e outros textos não têm assinatura confiável e nunca são reconhecidos.
   - **O que acompanha cada tipo:** o tipo de mídia (`media_type`), a extensão (`extension`) e o nome para mensagens (`label`).

2. **O `put_upload` lê a cabeça antes de gravar e informa o tipo.** Os pedaços da parte são lidos até somarem 12 bytes, ou até o fim do arquivo, se for menor; só esses 12 bytes são copiados para a conferência, e os pedaços lidos são guardados como estão, sem cópia. Eles voltam para a frente do resto, e o arquivo é gravado inteiro, em *streaming*, como antes. O `Upload` ganha o campo `kind: Option<FileKind>`. A chave continua com a extensão do nome enviado, então o comportamento de quem já usa o `put_upload` não muda.

3. **`put_upload_as(prefix, part, &[FileKind])` só aceita os tipos da lista.**
   - O arquivo de outro tipo, ou não reconhecido, é recusado com `415` (`RORS-WEB-415`) antes de gravar qualquer byte, e um arquivo vazio também.
   - A mensagem diz os tipos aceitos ("envie PDF ou PNG"), nunca o nome nem o tipo que o cliente declarou.
   - Com o tipo conferido, a chave leva a extensão do tipo real: `Foto.PNG` com conteúdo JPEG dá `<prefixo>/<uuid v7>.jpg`, e o download sai com o nome certo.

4. **Duas funções, cada uma com seu papel.** O `put_upload` aceita qualquer arquivo e continua sendo o caminho para quem guarda arquivos de qualquer tipo. O `put_upload_as` é o caminho para quem espera um tipo. Uma lista vazia no `put_upload_as` recusa tudo, que é o que ela diz, e não "aceita tudo".

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma crate de detecção (`infer`, `tree_magic`) | Dependência nova para seis assinaturas fixas de poucos bytes; as crates reconhecem centenas de tipos que o upload de um app não precisa, e a lista de dependências aprovadas não a inclui |
| Conferir pelo `Content-Type` ou pela extensão do nome | São escolhidos pelo cliente; é justamente o que a conferência existe para não aceitar |
| Gravar e apagar depois, quando o tipo não bate | O arquivo chegaria a existir no serviço (e no bucket, que pode ter outros leitores), e no `s3` em partes custaria o envio inteiro antes da recusa |
| Reconhecer SVG e HTML por heurística (`<svg`, `<!DOCTYPE`) | Texto aceita espaços, BOM, comentários e codificações antes da marca; uma heurística erraria nos dois sentidos, e o seguro é tratá-los como não reconhecidos |
| Um parâmetro `accept` no próprio `put_upload` | Mudaria a assinatura de uma função pública, e a lista vazia ficaria ambígua entre "aceita tudo" e "recusa tudo" |

## Consequências

- Quem espera um tipo recusa o resto com uma linha, antes de gravar, e a chave e o download refletem o tipo real.
- Todo `put_upload` lê os primeiros pedaços (no máximo 12, até somarem 12 bytes) antes de começar a gravar; nenhum pedaço é copiado, só os 12 bytes da conferência.
- O `Upload` ganha o campo `kind` no JSON (`"pdf"`, `"jpeg"`… ou `null`). Ele é `#[non_exhaustive]`, então isso não quebra quem o lê.
- A conferência vale para o arquivo que passa pela aplicação. No envio direto ao bucket ([ADR 0454](0454-envio-direto-no-scaffold.md)), o arquivo não passa por ela, e o `Upload` da confirmação tem `kind: None`.
- O tipo pela assinatura diz que o arquivo começa como um PDF ou uma imagem, não que ele é válido nem inofensivo. Um PDF pode ter JavaScript, uma imagem pode ser malformada, e um arquivo pode ser de dois formatos ao mesmo tempo (`GIF89a<html><script>…` passa como GIF). O ZIP é um contêiner genérico, que cobre também JAR, APK e documentos do Office com macros. A conferência não justifica servir o arquivo inline na origem do app, e processar o conteúdo continua pedindo uma biblioteca do formato.
- Conferir o `kind` depois do `put_upload` deixa o arquivo gravado, com a extensão do nome enviado (`x.html` com conteúdo JPEG dá a chave `.html`): para recusar, use o `put_upload_as`.

## Fora deste incremento

- Conferir o tipo na confirmação do envio direto, lendo os primeiros bytes do pendente no bucket antes da cópia (chegou no [ADR 0457](0457-tipo-do-arquivo-no-envio-direto.md)).
- O tipo aceito no campo `attachment` dos geradores (`foto:attachment{png,jpeg}`) e o uso do `put_upload_as` no `scaffold` (chegou no [ADR 0458](0458-tipos-aceitos-no-attachment.md)).
- Outros tipos com assinatura fixa (MP4, WebM, GZIP, AVIF), quando um caso de uso pedir.
