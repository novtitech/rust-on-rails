# 0449. URLs pré-assinadas para download do serviço `s3`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0442](0442-assinatura-sigv4-propria.md), [ADR 0443](0443-servico-s3.md), [ADR 0444](0444-leitura-do-s3-em-streaming.md), [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md), [ADR 0448](0448-envio-em-partes-do-s3.md)

## Contexto

Com o serviço `s3`, todo download passa pela aplicação: o `download_range` lê do bucket aos pedaços e repassa ao navegador ([ADR 0444](0444-leitura-do-s3-em-streaming.md)). Isso funciona e não junta o arquivo na memória, mas cada download de vídeo ou relatório grande ocupa uma conexão com o bucket, uma com o cliente e banda da aplicação durante toda a transferência.

O S3 e os compatíveis (R2, MinIO, Tigris) aceitam a assinatura SigV4 na consulta da URL em vez do cabeçalho `Authorization`. A aplicação confere o acesso, assina um `GET` válido por alguns minutos e redireciona o navegador, que baixa direto do bucket. Os parâmetros `response-content-disposition` e `response-cache-control`, assinados junto, fazem o bucket responder com o nome do arquivo e sem cache.

A assinatura já é própria ([ADR 0442](0442-assinatura-sigv4-propria.md)); falta a variante pela consulta.

## Decisão

1. **`sigv4::presign`.** Monta o caminho e a consulta de uma URL pré-assinada:
   - os parâmetros `X-Amz-Algorithm`, `X-Amz-Credential`, `X-Amz-Date`, `X-Amz-Expires` e `X-Amz-SignedHeaders=host`;
   - os parâmetros extras, assinados também;
   - o corpo `UNSIGNED-PAYLOAD`;
   - a `X-Amz-Signature` no fim.

   O cálculo da chave e da assinatura é o mesmo do cabeçalho, separado numa função comum. O teste usa o exemplo da documentação do S3 ("Authenticating Requests: Using Query Parameters"): a URL sai idêntica, com a assinatura `aeeed9bb…f604d404`.

2. **`Storage::presigned_download(&key, filename, expires) -> Result<Option<String>>`.**
   - No `s3`, devolve a URL completa (`https://…`, ou `http://` no endpoint de desenvolvimento) para um `GET` da chave.
   - A URL leva `response-content-disposition` com o `attachment` do nome limpo, igual ao de um `Download`, e `response-cache-control=no-store`.
   - No `disk` e no `memory` devolve `None`: não há um endereço próprio, e a action serve com `download_range`. Assim a mesma action funciona em desenvolvimento (`memory`) e em produção (`s3`):

     ```rust
     match storage.presigned_download(&key, &nome, Duration::from_secs(300))? {
         Some(url) => Ok(Redirect::to(&url).into_response()),
         None => Ok(storage.download_range(&key, &nome, range.as_ref()).await?.into_response()),
     }
     ```

   - A função não faz rede: só assina. Se a chave não existe, o bucket responde `404` ao navegador.

3. **Prazo de 1 segundo a 7 dias.** Fora disso, a resposta é `RORS-STOR-007`, código novo. Sete dias é o máximo que a SigV4 pela consulta aceita. A faixa vale em todo serviço, para que o erro apareça em desenvolvimento, e não só em produção. O prazo é obrigatório e não tem padrão: quem chama escolhe, e a documentação recomenda minutos.

4. **O nome vai limpo.**
   - `rors_web::Download::content_disposition(nome)` passa a ser público. Ele aplica a mesma limpeza do `Download`: tira diretórios e caracteres de controle e manda o nome não ASCII também no `filename*` da RFC 8187.
   - Um nome enviado pelo usuário não injeta parâmetros nem cabeçalhos na resposta do bucket, e o teste prova isso com `../../x"; filename=y.exe\r\nSet-Cookie: a=b`.

5. **O segredo não sai.** A URL leva o id da chave de acesso (`X-Amz-Credential`), a região e o bucket, como toda URL pré-assinada, mas nunca o segredo. O teste confere que o segredo fictício não aparece na URL.

6. **Assinatura conferida por fora.** Além do exemplo da AWS, que não tem parâmetros `response-*`, um segundo vetor tem `response-cache-control` e um `response-content-disposition` com `filename*`, aspas, `;` e `%`. Ele foi calculado uma vez por uma implementação independente da SigV4 em Python, só com a biblioteca padrão (`hmac`, `hashlib`, `urllib.parse.quote`). O bucket falso dos testes confere a URL com o próprio `presign`, então sozinho não provaria a codificação.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Continuar servindo todo download pela aplicação | Funciona, mas gasta conexão e banda da aplicação com arquivos grandes. O caminho continua disponível (`download_range`) e é o do `disk` e do `memory`. |
| Devolver `Result<String>` e falhar no `disk`/`memory` | Obrigaria a action a saber em qual serviço está rodando. Com `Option`, a mesma action funciona nos três serviços. |
| Um padrão de prazo (por exemplo, 15 minutos) | O prazo decide por quanto tempo um link vazado funciona. Deixar explícito na chamada evita um padrão longo esquecido. |
| Aceitar qualquer prazo e deixar o bucket recusar | O erro só apareceria em produção, no navegador do usuário. Recusar na chamada mostra o erro no teste. |
| Um `Download::redirect` que já decide entre redirecionar e servir | Esconde o redirecionamento de quem lê a action; fica para depois, se o padrão se repetir nos geradores. |
| Usar o SDK da AWS ou o `object_store` para assinar | Contraria o [ADR 0442](0442-assinatura-sigv4-propria.md): a variante pela consulta reaproveita o código existente com poucas linhas. |

## Consequências

- Downloads grandes do `s3` podem ir direto do bucket ao navegador, sem passar pela aplicação.
- Quem tem a URL baixa o arquivo até ela vencer, sem login, e não há como revogar uma URL antes do prazo, só trocando as credenciais. Ela continua valendo se o acesso for retirado depois e fica no histórico do navegador. Por isso:
  - o acesso precisa ser conferido na action antes de gerar a URL;
  - use o menor prazo que funciona;
  - não guarde a URL nem a registre em log.

  Os Rustdocs e o docs/03 dizem isso.
- O relógio do servidor entra na assinatura: um relógio muito adiantado ou atrasado gera URLs que o bucket recusa (o mesmo vale para as outras requisições do `s3`).
- O `Range` passa a ser atendido pelo próprio bucket; o `Last-Modified` e o `ETag` da resposta são os do bucket.
- Código de erro novo: `RORS-STOR-007`.

## Fora deste incremento

- URLs pré-assinadas para envio direto do navegador ao bucket (`PUT` ou `POST` com política), que pedem a confirmação do envio na aplicação (chegou no [ADR 0453](0453-envio-direto-ao-bucket.md)).
- Um atalho que redireciona ou serve conforme o serviço, e o uso no `scaffold` dos campos `attachment` (o uso no `scaffold` chegou no [ADR 0450](0450-download-pre-assinado-no-scaffold.md), sem atalho).
- Outros parâmetros `response-*` (`response-content-type`).
- Credenciais temporárias (STS): quando chegarem, o `presign` precisa levar o `X-Amz-Security-Token`, e o prazo efetivo passa a ser o menor entre o pedido e a validade da credencial.
