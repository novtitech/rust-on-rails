# 0472. Endpoint público das URLs assinadas do S3

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0449](0449-urls-pre-assinadas-do-s3.md), [ADR 0453](0453-envio-direto-ao-bucket.md), [ADR 0468](0468-s3-http-na-rede-interna.md)

## Contexto

Com o bucket na rede interna (`storage.s3.allow_insecure_http`, ADR 0468), as URLs assinadas foram desligadas: `presigned_download` e `presigned_upload` devolvem `None`. Elas levariam o navegador a `http://seaweedfs:8333`, que ele não alcança. Além disso, mostrariam a topologia interna e mandariam o arquivo sem criptografia.

O resultado é que todo download e todo envio passam pelo app. Num self-hosting como o Coolify, o mesmo bucket costuma ter também um domínio público. O proxy (Traefik) termina o TLS em `https://arquivos.loja.com` e repassa ao bucket mantendo o `Host`. O navegador poderia usar esse domínio.

A SigV4 assina o `Host`. Uma URL assinada para `seaweedfs:8333` não vale quando chega ao bucket com `Host: arquivos.loja.com`, e o contrário também é verdade.

## Decisão

1. **A chave `storage.s3.public_endpoint`**, vazia por padrão. Ela é o endereço que o navegador usa nas URLs assinadas. Vazia, as URLs usam o `storage.s3.endpoint`, como antes.
2. **As URLs são assinadas para o host público.** Com a chave definida, `presigned_get` e `presigned_put` montam a URL e a assinatura com o esquema e o host do endereço público:
   - com `path_style`, `https://arquivos.loja.com/<bucket>/<chave>`;
   - sem `path_style`, o bucket no host: `https://<bucket>.arquivos.loja.com/<chave>`.

   As operações do app (`put`, `get`, cópia, envio em partes) continuam pelo endpoint interno.
3. **O bucket interno volta a ter URLs assinadas.** Com `allow_insecure_http` e um endereço público, `presigned_download`, `presigned_upload` e `start_direct_upload` voltam a devolver a URL.
4. **Mesmas regras de forma do endpoint.** O endereço público precisa ser `https://` fora de `development` e `test`, porque o arquivo vai pela internet. Não pode ter usuário, senha, caminho, consulta nem fragmento. As mensagens não repetem a URL.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Trocar o host da URL depois de assinar | A assinatura cobre o `Host`. O bucket recusaria a URL com `403`. |
| O proxy reescrever o `Host` para o interno | Funciona, mas exige configurar o proxy de um jeito específico. Assinar para o host que o bucket vai receber dispensa isso. |
| Manter os downloads sempre pelo app com bucket interno | É o que o ADR 0468 faz quando não há domínio. Quando há, o app gasta banda e memória sem necessidade. |
| Uma chave por operação (download e envio) | Os dois chegam ao bucket pelo mesmo proxy. Uma chave basta. |

## Consequências

- No Coolify, um SeaweedFS no recurso com um domínio para a porta S3 serve os downloads e os envios diretos do navegador. O app só assina as URLs.
- O proxy precisa repassar o `Host` como veio, que é o padrão do Traefik. Um proxy que o troque faz o bucket recusar as URLs com `403`.
- O teste usa o bucket falso, que confere a assinatura pelo `Host`. A URL chega pelo endereço interno com o `Host` público e é aceita; com o `Host` interno, é recusada. Um proxy de verdade na frente de um SeaweedFS fica para o deploy no Coolify.

## Fora deste incremento

- O SeaweedFS no compose do `rors deploy coolify`, com o domínio público (`--with-seaweedfs`) (chegou no [ADR 0474](0474-seaweedfs-no-compose-do-coolify.md)).
- CORS do bucket para o envio direto pelo domínio público: continua sendo configuração do bucket (ADR 0453).
