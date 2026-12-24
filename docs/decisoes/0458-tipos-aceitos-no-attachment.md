# 0458. Tipos aceitos no campo `attachment` dos geradores

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0456](0456-tipo-do-arquivo-pelo-conteudo.md), [ADR 0457](0457-tipo-do-arquivo-no-envio-direto.md), [ADR 0440](0440-upload-no-scaffold.md), [ADR 0454](0454-envio-direto-no-scaffold.md), [ADR 0437](0437-tipo-attachment-nos-geradores.md)

## Contexto

Os ADRs [0456](0456-tipo-do-arquivo-pelo-conteudo.md) e [0457](0457-tipo-do-arquivo-no-envio-direto.md) trouxeram a conferência do tipo pelos primeiros bytes nas três entradas de upload:

- `put_upload_as` no multipart;
- `start_direct_upload_as` e `finish_direct_upload_as` no envio direto ao bucket.

O `scaffold` ainda gerava as versões sem lista, e todo campo de arquivo gerado aceitava qualquer conteúdo. Quem quisesse um campo só de imagens precisava trocar as três chamadas à mão e manter as três listas iguais. Bastava esquecer uma para abrir uma porta lateral, que é justamente o que o ADR 0457 fechou.

## Decisão

1. **`foto:attachment{png,jpeg}` declara os tipos aceitos.**
   - Os nomes são os dos tipos que o `rors-storage` reconhece: `pdf`, `png`, `jpeg` (ou `jpg`), `gif`, `webp` e `zip`.
   - Um nome desconhecido, repetido ou vazio é recusado antes de gravar qualquer arquivo, com a lista válida na mensagem.
   - Sem aspas, o bash abre as chaves (`foto:attachmentpng foto:attachmentjpeg`). A CLI reconhece esse formato e pede as aspas, como já faz com o `enum{…}`.
   - `attachment` sem lista continua aceitando qualquer conteúdo.

2. **O `scaffold` usa a lista nas três entradas.**
   - Cada campo com lista ganha uma constante, como `const MEMBERS_PHOTO_KINDS: &[FileKind] = &[FileKind::Png, FileKind::Jpeg];`.
   - As actions geradas passam essa constante ao `put_upload_as`, ao `start_direct_upload_as` e ao `finish_direct_upload_as`.
   - As três leem a mesma constante, então não divergem, e mudar os tipos é editar uma linha.
   - O conteúdo de outro tipo recebe `415` (`RORS-WEB-415`) nas três.

3. **O formulário filtra a escolha no navegador.**
   - O campo de arquivo ganha `accept="image/png,image/jpeg"`, com os media types da lista.
   - É só conforto: a conferência que vale é a do servidor.

4. **O teste gerado envia uma amostra do primeiro tipo e confere a recusa.**
   - Envia uma amostra fictícia do primeiro tipo, com os bytes da assinatura.
   - Confere que a chave e o download têm a extensão desse tipo.
   - Confere que um SVG com a extensão certa recebe `415` no upload.
   - Confere que um nome com outra extensão recebe `415` no pedido de envio direto.
   - A factory gera chaves com a extensão do primeiro tipo.

5. **Fora do `scaffold`, a lista é recusada.**
   - O `model`, o `resource` e o `migration` não geram upload. Neles a lista seria ignorada em silêncio, e quem a escreveu acharia que o campo está protegido.
   - A mensagem indica usar `attachment` e conferir o tipo na própria action com `put_upload_as`.

6. **A CLI não depende do `rors-storage`.**
   - A tabela dos tipos (nome, variante, extensão, media type, nome nas mensagens e amostra) fica no gerador.
   - Um teste a confere com `rors::storage::FileKind`: a variante, a extensão, o media type, o nome, e que o `detect` reconhece cada amostra.
   - Um tipo novo no storage que falte na tabela derruba esse teste.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A lista no changeset, conferindo a extensão da chave | O conteúdo já é conferido no upload, e as três entradas gravam a chave com a extensão do tipo conferido. A conferência no changeset duplicaria a regra e quebraria o `generate api`, que lê o Record e não conhece a lista |
| A lista também no `model` e no `resource` | Eles não geram upload, então a lista não teria efeito. Recusar com uma mensagem diz o que fazer |
| Repetir a lista em cada chamada, sem constante | Três cópias que podem divergir quando alguém mudar uma só |
| Depender do `rors-storage` na CLI para usar o `FileKind` | O binário da CLI levaria o storage e o `axum` só por uma tabela de seis linhas. O teste com o `rors` de desenvolvimento garante a mesma correção |
| `accept` com extensões (`.png,.jpg`) no formulário | Os media types são o que o `FileKind` já expõe e cobrem `jpg` e `jpeg` de uma vez |

## Consequências

- Um campo só de imagens é uma palavra na linha de comando, e as três entradas de upload passam a exigir os mesmos tipos.
- O teste gerado muda de forma: o `upload_form` recebe o nome e os bytes do arquivo, e o conteúdo de cada campo vira uma constante (`PHOTO_FILE`). Projetos já gerados ficam como estão.
- O multipart do teste gerado agora envia `application/octet-stream` em vez de `application/pdf`. O tipo informado pelo cliente nunca decidiu nada.

## Fora deste incremento

- O `scaffold` com dono (`--owner`) continua sem upload ([ADR 0440](0440-upload-no-scaffold.md)) (chegou no [ADR 0459](0459-upload-no-scaffold-com-dono.md)).
- Tipos além dos que o `rors-storage` reconhece pelos primeiros bytes, como texto, CSV ou SVG sanitizado.
- Mudar a lista de um campo já gerado por um comando: hoje basta editar a constante.
