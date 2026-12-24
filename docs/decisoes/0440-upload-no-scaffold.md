# 0440. Upload e download de `attachment` no `scaffold`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0437](0437-tipo-attachment-nos-geradores.md), [ADR 0438](0438-upload-multipart.md), [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md), [ADR 0436](0436-pedidos-parciais-no-download-do-storage.md), [ADR 0042](0042-generate-scaffold.md)

## Contexto

O `scaffold` recusava o tipo `attachment` ([ADR 0437](0437-tipo-attachment-nos-geradores.md)), porque o formulário de um arquivo depende de upload, que não existia. Agora existem as peças:

- o extrator `Multipart` e `Storage::put_upload`, que grava a parte numa chave nova sob um prefixo ([ADR 0438](0438-upload-multipart.md));
- a coluna que só aceita chaves do prefixo `<tabela>/<campo>/` ([ADR 0439](0439-chave-do-attachment-presa-ao-campo.md));
- o download com `Range` ([ADR 0436](0436-pedidos-parciais-no-download-do-storage.md)).

As escritas do `scaffold` mandam JSON (`useForm`). O arquivo não cabe nesse corpo sem mudar o contrato de todas as actions geradas.

## Decisão

1. **Upload em dois passos.**
   - Para cada `attachment`, o `scaffold` gera `POST /<recurso>/uploads/<campo>` (`<tabela>.upload_<campo>`). A action recebe o formulário no campo `file`, grava com `put_upload("<tabela>/<campo>", part)` e devolve o `Upload` em JSON.
   - Exige a mesma policy das escritas (`authorize!(manage_<record>…)`, com login quando o projeto tem `accounts`).
   - O `body_limit` é de 26 MiB: o `storage.max_object_bytes` padrão (25 MiB) e folga para o resto do formulário.
   - O formulário React envia o arquivo assim que ele é escolhido e guarda a chave devolvida em `<campo>_key`. O create e o update continuam em JSON e sem mudança.
2. **Download com nome útil.**
   - `GET /<recurso>/{id}/<campo>` (`<tabela>.download_<campo>`) lê como a página de detalhe e responde com `download_range` (`206` a um `Range`).
   - O nome do arquivo baixado é `<campo>-<id>.<extensão>`.
   - Sem arquivo num campo opcional, a resposta é `404`.
   - A página Show ganha o link "Baixar".
3. **A chave do upload guarda a extensão.**
   - `put_upload` acrescenta à chave a extensão do nome enviado quando ela tem de 1 a 10 letras ou dígitos ASCII, em minúsculas: `Contrato.PDF` vira `<prefixo>/<uuid v7>.pdf`. Qualquer outra extensão fica de fora.
   - `StorageKey::extension()` devolve a extensão para o nome do download.
   - O download continua `application/octet-stream` com `Content-Disposition: attachment`, então a extensão não faz o navegador interpretar o arquivo.
4. **`uploadFile` no `@rors/react`.**
   - O arquivo `web/src/rors/upload.ts` envia o `multipart/form-data` com o token contra CSRF, só para a própria origem, e devolve o `Upload` ou as mensagens de erro.
   - Faz parte do `rors new`. O `scaffold` o cria nos projetos gerados antes dele, e o formulário o importa de `@/rors/upload`.
5. **O projeto passa a usar o storage.** O `scaffold` com `attachment`:
   - acrescenta `.storage()` ao `App::builder()`;
   - acrescenta `[storage] service = "memory"` a `config/test.toml`, para os testes não gravarem em disco;
   - acrescenta `/storage` ao `.gitignore`.

   Rodar o gerador de novo não duplica nenhum desses trechos.
6. **Recusas.**
   - O scaffold com dono (`--owner`) ainda não gera o upload de um `attachment`, porque a policy de dono recebe o registro, que não existe no upload.
   - Um campo chamado `edit` também é recusado: o download dele cairia em `/<recurso>/{id}/edit`.
7. **Teste gerado.** O teste envia um formulário multipart e confere a chave no prefixo e com `.pdf`. Depois cria o registro com ela, baixa o arquivo e confere o conteúdo e o nome. Por fim, confere que uma chave de fora do prefixo dá `422`. Com uma referência obrigatória, só o upload é testado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Create e update em `multipart/form-data` com o arquivo junto | Mudaria o contrato JSON de todas as actions geradas, a validação do changeset e o `useForm`. O upload em dois passos mantém o resto do CRUD igual e permite mostrar o erro do arquivo antes de salvar. |
| Upload sem policy, só com o prefixo | Qualquer pessoa poderia encher o storage. O upload é uma escrita e segue a policy das escritas. |
| Nome do download com o nome original do arquivo | Exigiria outra coluna com o nome enviado. O `<campo>-<id>.<extensão>` basta para um CRUD gerado; a coluna pode ser acrescentada à mão. |
| `uploadFile` exportado só por `@rors/react` | Nos projetos gerados antes dele, o `index.ts` não o exporta, e o formulário não compilaria. O caminho `@/rors/upload` existe nos dois casos. |
| Tipo do conteúdo pela extensão no download | Servir `text/html` ou `image/svg+xml` de um arquivo enviado abre XSS. `application/octet-stream` com `attachment` é o padrão seguro do [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md). |

## Consequências

- `rors g scaffold Lease title:string contract:attachment photo:attachment:null` gera um CRUD com upload e download que passa no `rors verify` sem edição. O teste de ponta a ponta (`rors new`, `generate scaffold`, `db migrate`, `cargo test`, `rors verify` e o `npm run typecheck` do `web/`) está no PR.
- `StorageKey::extension` e `uploadFile` entram na API pública.
- Arquivos substituídos ou de registros apagados ficam no storage até haver limpeza (o [ADR 0441](0441-arquivo-unico-e-descartado.md) passa a descartá-los).
- O `/storage` do `.gitignore` corresponde ao `storage.root` padrão. Ao trocar a raiz, ajuste o `.gitignore`, ou os arquivos enviados podem ir para o Git.

## Fora deste incremento

- Upload no scaffold com dono (`--owner`) (chegou no [ADR 0459](0459-upload-no-scaffold-com-dono.md)).
- Apagar do storage o arquivo antigo quando o registro é alterado ou apagado (chegou no [ADR 0441](0441-arquivo-unico-e-descartado.md)).
- Coluna com o nome original e o tipo informado do arquivo.
- Conferir o tipo do arquivo pelos primeiros bytes (a API chegou no [ADR 0456](0456-tipo-do-arquivo-pelo-conteudo.md), e o uso no `scaffold`, com `attachment{png,jpeg}`, no [ADR 0458](0458-tipos-aceitos-no-attachment.md)).
