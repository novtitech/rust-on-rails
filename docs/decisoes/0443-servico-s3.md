# 0443. Serviço `s3` no `rors-storage`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0442](0442-assinatura-sigv4-propria.md), [ADR 0426](0426-webhooks-enviados.md), [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md)

## Contexto

O `rors-storage` tinha o `disk` e o `memory` ([ADR 0431](0431-armazenamento-de-arquivos.md)). Em produção, várias instâncias e plataformas sem disco persistente (Fly.io com Tigris, contêineres) precisam de um bucket. O [docs/11](../11-deploy.md) prevê um storage compatível com S3, e a assinatura SigV4 própria já existe ([ADR 0442](0442-assinatura-sigv4-propria.md)).

## Decisão

1. **`storage.service = "s3"` com a seção `[storage.s3]`:**
   - `bucket`: obrigatório, nas regras de nome do S3.
   - `region`: padrão `us-east-1`; o R2 usa `auto`.
   - `endpoint`: vazio usa `https://s3.<region>.amazonaws.com`.
   - `path_style`: padrão `false`.
   - `access_key_id` e `secret_access_key`: sensíveis, por `RORS__STORAGE__S3__…`.
   - `timeout`: padrão `30s`, de `1s` a `10m`.
2. **Conferido no boot (`RORS-STOR-001`).**
   - São recusados: bucket fora das regras, região fora do formato, credenciais vazias e prazo fora da faixa.
   - O endpoint precisa ser `https://`. O `http://` só passa em `development` e `test`, como um MinIO local. Usuário e senha, caminho, consulta e fragmento também são recusados.
   - Um endpoint IP exige `path_style`, porque o bucket não cabe num host IP.
   - Nenhuma mensagem repete as credenciais nem o endpoint, que pode tê-las no userinfo por engano.
   - Com `storage.max_object_bytes` acima de 100 MiB, o boot avisa no log que cada leitura e cada `put_stream` ocupam até esse tanto de memória.
3. **O cliente é o dos webhooks** ([ADR 0426](0426-webhooks-enviados.md)): `hyper` HTTP/1.1 sobre `rustls` com `aws-lc-rs` e as raízes do `webpki-roots`.
   - Cada operação é uma requisição assinada com `host`, `x-amz-content-sha256` e `x-amz-date`.
   - O bucket vai no host (`<bucket>.<host>`) ou, com `path_style`, no caminho.
   - Redirecionamentos não são seguidos. O prazo vale para a operação inteira, da conexão ao fim do corpo.
4. **As operações do `Storage`:**
   - `put` faz um `PUT` com o SHA-256 do corpo.
   - `get` e `open` fazem um `GET` e leem a data do `Last-Modified`. Um 404 é `None`.
   - `exists` faz um `HEAD`.
   - `delete` faz `HEAD` e depois `DELETE`, porque o S3 responde `204` mesmo sem o objeto e o `Storage` devolve se ele existia.
   - `put_stream` junta o arquivo na memória antes do `PUT`, até `storage.max_object_bytes`, porque o `PUT` assinado precisa do tamanho e do SHA-256 antes de enviar.
   - Nesta primeira versão, `open` também lê o objeto inteiro, até o limite. Um objeto com `Content-Length` acima do limite é recusado sem ser lido (`RORS-STOR-003`).
5. **Erros.**
   - As falhas viram `RORS-STOR-004` com o tipo: `TimedOut`, `ConnectionRefused`, `PermissionDenied` para `403`, `Other` para os demais status.
   - O status vai para o log (`warn`) com a chave e a ação. O corpo da resposta do bucket não vai nem para o log nem para a mensagem.
6. **`LastModified::parse` e `LastModified::to_system_time`** no `rors-web`, para ler o `Last-Modified` do bucket com o mesmo leitor de datas HTTP do `If-Modified-Since`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `aws-sdk-s3` ou `object_store` | Descartados no [ADR 0442](0442-assinatura-sigv4-propria.md): muitas dependências para cinco operações. |
| `UNSIGNED-PAYLOAD` com corpo em *streaming* no `put_stream` | O `PUT` simples do S3 exige `Content-Length`, que o *stream* não sabe antes do fim. O caminho certo é o envio em partes (*multipart upload*), que fica para depois. |
| Aceitar `http://` em qualquer ambiente | TLS opcional em produção é um padrão inseguro proibido pela regra de segurança. |
| Repetir o corpo de erro do bucket na mensagem | O XML do S3 pode trazer o id da requisição, o host e detalhes da conta; vira só o tipo e o status. |

## Consequências

- Uma aplicação sobe com `storage.service = "s3"` e as credenciais por variável de ambiente, sem mudar o código: `ctx.storage()` e o upload, o download e o descarte gerados pelo `scaffold` funcionam igual.
- Os testes do `rors-storage` sobem um bucket falso em `127.0.0.1` que recalcula a assinatura de cada requisição com o segredo e recusa com `403` a que não bate. Eles cobrem a ida e volta (`PUT`, `GET`, `HEAD`, `DELETE`), `403`, objeto acima do limite, prazo estourado, conexão recusada e cada recusa da configuração.
- Nenhum crate novo no `Cargo.lock`: `hyper`, `rustls`, `tokio-rustls`, `webpki-roots` e `url` já vinham dos webhooks.
- A leitura de um objeto do S3 ocupa memória até `storage.max_object_bytes` (25 MiB por padrão).

## Fora deste incremento

- Leitura em *streaming* do `GET`, com o `Range` pedido ao bucket (chegou no [ADR 0444](0444-leitura-do-s3-em-streaming.md)).
- Envio em partes (*multipart upload*) para arquivos grandes, sem juntar na memória (chegou no [ADR 0448](0448-envio-em-partes-do-s3.md)).
- URLs pré-assinadas para download direto do bucket (chegou no [ADR 0449](0449-urls-pre-assinadas-do-s3.md)).
- Reaproveitar conexões entre operações.
