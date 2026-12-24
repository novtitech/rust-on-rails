# 0453. Envio direto do navegador ao bucket do `s3`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0449](0449-urls-pre-assinadas-do-s3.md), [ADR 0438](0438-upload-multipart.md), [ADR 0448](0448-envio-em-partes-do-s3.md), [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md)

## Contexto

Hoje o upload passa pela aplicação. O `put_upload` recebe o formulário multipart e grava no serviço aos pedaços ([ADR 0438](0438-upload-multipart.md)); no `s3`, vai em partes ([ADR 0448](0448-envio-em-partes-do-s3.md)). Com arquivos grandes, cada upload ocupa uma conexão e banda da aplicação durante toda a transferência, e o `body_limit` da action precisa acompanhar o maior arquivo aceito.

O [ADR 0449](0449-urls-pre-assinadas-do-s3.md) criou as URLs pré-assinadas de download e deixou o envio direto para depois, porque ele pede uma confirmação na aplicação.

Uma URL de `PUT` pré-assinada sem cuidado deixaria o cliente escolher:

- o tamanho, acima de `storage.max_object_bytes`;
- o `Content-Type`, como `text/html` no bucket;
- quantas vezes enviar, sobrescrevendo o arquivo já confirmado até a URL vencer.

## Decisão

1. **`Storage::presigned_upload(prefix, file_name, size, expires) -> Result<Option<DirectUpload>>`.**
   - **Chave:** é nova sob `prefix`, com a extensão de `file_name`, pela mesma regra do `put_upload` ([ADR 0440](0440-upload-no-scaffold.md)).
   - **Tamanho:** acima de `storage.max_object_bytes`, a chamada é recusada antes de assinar (`RORS-STOR-003`).
   - **Prazo:** vai de 1 segundo a 7 dias (`RORS-STOR-007`), como no download.
   - **Serviços sem bucket:** no `disk` e no `memory` a chamada devolve `None`, e o app recebe pela action com `put_upload`, como antes.

2. **A URL aponta para a área dos pendentes, nunca para a chave final.** O `PUT` vai para `.rors-uploads/<chave>` no bucket. O prefixo `.rors` é reservado nas chaves ([ADR 0431](0431-armazenamento-de-arquivos.md)), então nenhuma chave do app chega ali.

3. **O que a URL assina.** Além do `host`, a URL assina três cabeçalhos:
   - `content-length: <size>`: o bucket recusa um corpo de outro tamanho.
   - `content-type: application/octet-stream`: o cliente não escolhe o tipo do objeto. O download sai como anexo pelo `response-content-disposition` ([ADR 0449](0449-urls-pre-assinadas-do-s3.md)).
   - `if-none-match: *`: escrita condicional. Antes da confirmação, a URL não troca o pendente já enviado. A garantia depende do serviço: AWS S3, R2 e MinIO recente a aplicam, e um serviço que ignore o cabeçalho deixa trocar o pendente até a confirmação. Mesmo assim, a URL nunca alcança a chave final.

   A SigV4 pela consulta ganhou os cabeçalhos assinados além do `host` (`Presigned::headers`). Um vetor independente, calculado por uma implementação em Python só com a biblioteca padrão, confere a URL.

4. **`DirectUpload`**, serializável em JSON para o cliente, com os campos `key`, `method` (`PUT`), `url`, `headers` (os dois que o navegador precisa mandar; o `Content-Length` sai do corpo) e `size`. O `Debug` esconde a `url`, para que um log não entregue a assinatura.

5. **`Storage::confirm_upload(&key) -> Result<Option<u64>>`.**
   - Devolve o tamanho do arquivo, ou `None` se o navegador ainda não enviou.
   - No `s3`, confere o pendente (`HEAD`) e o copia no próprio bucket para a chave final (`PUT` com `x-amz-copy-source`). A cópia fica presa à versão conferida (`x-amz-copy-source-if-match` com o `ETag`) e depois o pendente é apagado. A cópia pode responder `200` com um erro no corpo, como a conclusão do envio em partes, e por isso o corpo é conferido.
   - Confirmar de novo devolve o tamanho do que já está na chave final, sem copiar outra vez. Um novo `PUT` com a mesma URL depois disso só cria outro pendente.
   - Um pendente acima do limite, que só chegaria por outro caminho, é apagado e recusado (`RORS-STOR-003`). Uma chave final acima do limite é recusada, mas fica, porque não veio deste envio.
   - No `disk` e no `memory`, só confere o arquivo (`open`).
   - A action confere o prefixo da chave devolvida pelo cliente (`StorageKey::check_in`, [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md)) e confirma antes de gravá-la no Record.
   - Os `x-amz-copy-source*` entram na assinatura, porque o S3 recusa cabeçalhos `x-amz-*` fora dela. O envio assinado do `s3` ganhou cabeçalhos assinados além dos de toda requisição.

6. **Duas formas de receber arquivos, com papéis diferentes.** O `put_upload` continua sendo o padrão e o único caminho no `disk` e no `memory`. O envio direto é a otimização do `s3` para arquivos grandes e pede uma action a mais (a confirmação) e CORS no bucket.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `POST` com política (*POST policy*), que limita o tamanho por faixa | Pede um formulário multipart e uma política em JSON assinada à parte. O `PUT` com `content-length` assinado limita ao tamanho exato com o mesmo código da SigV4. |
| Não assinar o `Content-Type` | O cliente gravaria `text/html` no bucket. Com o tipo fixo, o objeto só serve como anexo. |
| A URL na chave final, protegida só pelo `If-None-Match` | A escrita única dependeria do serviço: onde o cabeçalho é ignorado, a URL sobrescreveria o arquivo já confirmado até vencer. E uma regra de ciclo de vida por prefixo apagaria também os confirmados, que ficam sob a mesma chave. |
| Marcar os pendentes com uma tag (`x-amz-tagging`) e limpar pela tag | Remover a tag na confirmação é uma chamada a mais, e o R2 não aceita tag em regra de ciclo de vida. |
| Confirmar pelo `ETag` ou por um hash declarado | O tamanho assinado e a escrita única já garantem que o objeto é o enviado por esta URL. Um hash exigiria ler o arquivo no navegador antes de enviar. |
| Envio em partes direto do navegador | Precisa de várias URLs e da conclusão pela aplicação; fica para quando um caso de uso pedir arquivos acima de 5 GiB. |

## Consequências

- Arquivos grandes no `s3` vão direto do navegador ao bucket, e a aplicação só assina e confirma.
- O bucket precisa de uma regra de CORS que aceite `PUT` da origem do app com `Content-Type` e `If-None-Match`.
- Envios nunca confirmados ficam em `.rors-uploads/` até a regra de ciclo de vida desse prefixo (o docs/11 recomenda 1 dia), que não alcança os confirmados.
- A confirmação custa uma cópia no bucket, sem passar pela aplicação.
- Quem tem a URL envia até ela vencer, sem como revogá-la, e ela mostra o id da chave de acesso, a região e o bucket. A action confere o acesso antes de gerá-la, usa prazos de minutos e limita quantas URLs cada usuário pede, porque cada pendente ocupa até `storage.max_object_bytes` até a limpeza.
- O cliente pode mandar cabeçalhos padrão não assinados (`Content-Encoding`, `Content-Language`), que o bucket guarda como metadados. O download pré-assinado sobrescreve o `Content-Disposition` e o `Cache-Control`. Um bucket servido em público, sem as URLs assinadas, serviria esses metadados.
- A chave devolvida pelo cliente é conferida pelo prefixo, não por quem a recebeu. Quem conhecesse a chave pendente de outro usuário no mesmo campo poderia confirmá-la no próprio registro, como já vale para o `put_upload`; o UUID v7 tem 74 bits aleatórios.

## Fora deste incremento

- O envio direto no `uploadFile` do `@rors/react` e no `scaffold`: pedir a URL, enviar e confirmar, com o `put_upload` como alternativa quando a resposta for `None` (chegou no [ADR 0454](0454-envio-direto-no-scaffold.md)).
- Envio em partes direto do navegador.
- Limpeza dos envios não confirmados pela própria aplicação.
- Prender a chave a quem a recebeu (chave assinada ou guardada na sessão), junto com o upload no scaffold com dono (chegou no [ADR 0459](0459-upload-no-scaffold-com-dono.md), pela pasta do usuário no caminho da chave).
