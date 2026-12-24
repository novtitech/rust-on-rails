# 0457. Tipo do arquivo no envio direto ao bucket

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0456](0456-tipo-do-arquivo-pelo-conteudo.md), [ADR 0453](0453-envio-direto-ao-bucket.md), [ADR 0454](0454-envio-direto-no-scaffold.md), [ADR 0444](0444-leitura-do-s3-em-streaming.md)

## Contexto

O [ADR 0456](0456-tipo-do-arquivo-pelo-conteudo.md) trouxe a conferência do tipo pelos primeiros bytes no upload multipart (`put_upload_as`). No envio direto ao bucket ([ADR 0453](0453-envio-direto-ao-bucket.md)), o arquivo não passa pela aplicação. Por isso a confirmação gravava qualquer conteúdo, e o `Upload` dela vinha com `kind: None`.

Sem conferir também o envio direto, um campo que só aceita imagens teria uma porta lateral. O `scaffold` gera os dois caminhos ([ADR 0454](0454-envio-direto-no-scaffold.md)): quem quisesse mandar um SVG ou um HTML usaria o envio direto, e o tipo nunca seria conferido.

No envio direto há duas dificuldades:

- **A chave nasce antes do arquivo.** O `start_direct_upload` escolhe a chave, com a extensão do nome, antes de o arquivo existir. O `put_upload_as` escolhe a extensão pelo conteúdo, mas aqui ela já está decidida.
- **Ler o arquivo custa rede.** A conferência precisa ler o pendente no bucket sem baixá-lo inteiro, e antes da cópia para a chave final.

## Decisão

1. **A confirmação lê os primeiros bytes do serviço.**
   - **No `s3`:** antes da cópia, o pendente é lido com `Range: bytes=0-11` e com `If-Match` no `ETag` do `HEAD`, então só os primeiros bytes atravessam a rede. Sem `ETag` no `HEAD`, nada é lido nem copiado. A cópia continua presa ao mesmo `ETag` (`x-amz-copy-source-if-match`), e o que vai para a chave final é a versão que foi conferida, mesmo que outro `PUT` chegue no meio.
   - **Depois da cópia, com lista:** os primeiros bytes da chave final são lidos de novo. Se o tipo mudou, a chave final e o pendente são apagados e a resposta é `415`. Isso cobre um serviço compatível que ignore as pré-condições (o `If-None-Match: *` da URL e o `x-amz-copy-source-if-match`), em que um segundo envio entre a leitura e a cópia trocaria o conteúdo. O tamanho já era garantido pela assinatura, mas o tipo dependeria só das pré-condições. A chave final acabou de ser criada por esta cópia, então apagá-la é seguro.
   - **No `disk` e no `memory`:** os primeiros bytes vêm do arquivo da chave, que já é o final.
   - **O `Upload` da confirmação:** passa a trazer o `kind`, também no `finish_direct_upload` sem lista. Um objeto vazio não tem tipo.

2. **`start_direct_upload_as(prefixo, &pedido, prazo, &[FileKind])` confere o pedido pela extensão.** O arquivo ainda não existe, então o pedido é conferido pela extensão do nome. Sem uma extensão de um tipo aceito, a resposta é `415` antes de assinar, com uma mensagem que fala da extensão ("O nome do arquivo precisa terminar com .png ou .jpg.") e não repete o nome enviado. A chave leva a extensão do tipo (`Foto.JPEG` dá `.jpg`), pela nova `FileKind::from_extension`, que aceita `jpeg` e `jpg` e não diferencia maiúsculas de minúsculas.

3. **`finish_direct_upload_as(prefixo, &confirmação, &[FileKind])` confere o conteúdo.**
   - O conteúdo precisa ser do tipo da extensão da chave, e esse tipo precisa estar na lista. Assim a extensão da chave sempre bate com o conteúdo, como no `put_upload_as`.
   - **No `s3`:** o pendente recusado é apagado antes da cópia, e a chave final nunca recebe o arquivo.
   - **No `disk` e no `memory`:** o arquivo é recusado e fica, como a chave final no `s3`, porque a confirmação não apaga arquivos finais ([ADR 0454](0454-envio-direto-no-scaffold.md)).
   - **Chave sem tipo aceito:** uma chave com a extensão de um tipo fora da lista é recusada sem consultar o serviço.
   - **Resposta:** `415` (`RORS-WEB-415`), com os tipos aceitos na mensagem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Copiar para a chave final e conferir só depois | O arquivo de outro tipo chegaria à chave final, ainda que por instantes, e seria preciso apagá-lo de lá; a conferência antes da cópia não deixa nada fora da área dos pendentes nos serviços que respeitam as pré-condições, e a de depois fica só como segunda defesa |
| Comparar o `ETag` da resposta da cópia com o do pendente, em vez de ler de novo | Com SSE-KMS o `ETag` não é o MD5 do conteúdo e pode divergir legitimamente; a leitura de 12 bytes não depende disso |
| Baixar o pendente inteiro para conferir | O arquivo pode ter até `storage.max_object_bytes`; o `Range` traz 12 bytes |
| Mudar a chave na confirmação para a extensão do conteúdo | O cliente já recebeu a chave no começo, e a confirmação repetida precisaria descobrir qual chave final foi escolhida; recusar a divergência é mais simples e dá o mesmo resultado |
| Aceitar qualquer tipo da lista na confirmação, sem olhar a extensão da chave | Um JPEG ficaria numa chave `.png`, e o download sairia com a extensão errada |
| Chave sem extensão no envio direto com lista | O download sairia sem extensão; a extensão do nome, conferida contra o conteúdo, dá o nome certo |

## Consequências

- Os dois caminhos de upload podem exigir os mesmos tipos, com a mesma resposta (`415`).
- A confirmação faz uma leitura a mais no bucket, de até 12 bytes, também sem lista, para informar o `kind`. Com lista, faz duas: a do pendente e a da chave final depois da cópia.
- O `206` da leitura não tem o `Content-Range` conferido, e o corpo é limitado a 64 KiB (como as respostas XML), não a 12 bytes: o bucket é infraestrutura confiável, e um corpo maior só é cortado. Um serviço que responda `200` a um `Range` que cobre o objeto inteiro (objetos de até 12 bytes) faz a confirmação falhar com `500`, fechada.
- Um arquivo sem extensão, ou com uma extensão que não é a do conteúdo (uma foto JPEG chamada `foto.png`), é recusado no envio direto com lista. No multipart, o `put_upload_as` aceita e corrige a extensão. A mensagem diz os tipos aceitos.
- O `start_direct_upload_as` e o `finish_direct_upload_as` entram na API pública, com o mesmo papel do `put_upload_as`.

## Fora deste incremento

- O tipo aceito no campo `attachment` dos geradores (`foto:attachment{png,jpeg}`), com o `scaffold` usando as três funções com lista (chegou no [ADR 0458](0458-tipos-aceitos-no-attachment.md)).
- O `accept` do campo de arquivo no formulário gerado, para o navegador já filtrar os tipos (chegou no [ADR 0458](0458-tipos-aceitos-no-attachment.md)).
- Prender a chave ao usuário que pediu a URL (por exemplo, um token assinado no `DirectUpload`), quando houver o módulo de autenticação: hoje qualquer chave existente sob o prefixo pode ser confirmada, o que, com lista, também responde se o arquivo de outra pessoa é de um tipo aceito, para quem conhecer a chave (UUID v7, 74 bits aleatórios).
