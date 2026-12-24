# 0442. Assinatura SigV4 própria para o serviço `s3`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0426](0426-webhooks-enviados.md)

## Contexto

O [ADR 0431](0431-armazenamento-de-arquivos.md) deixou para depois os serviços em nuvem, e o [docs/11](../11-deploy.md) prevê um storage compatível com S3 (AWS S3, Cloudflare R2, Tigris, MinIO). Toda requisição a esses serviços precisa da assinatura AWS Signature Version 4 (SigV4) no cabeçalho `Authorization`.

Havia três caminhos:

- o SDK da AWS;
- o `object_store`;
- assinar com o que o workspace já tem: o `hmac` e o `sha2` (RustCrypto), aprovados para os webhooks ([ADR 0426](0426-webhooks-enviados.md)), e o cliente `hyper` com `rustls` que os webhooks usam.

A pessoa mantenedora escolheu, em 2026-12-23, a assinatura própria.

## Decisão

1. **Módulo `sigv4` interno do `rors-storage`.** Ele monta a requisição canônica e a *string to sign*, deriva a chave de assinatura (`AWS4<segredo>` → data → região → serviço → `aws4_request`) e devolve o valor do `Authorization`.
   - A criptografia é só o HMAC-SHA256 e o SHA-256 do RustCrypto. Nenhuma primitiva é implementada aqui; a regra "nunca implemente primitivas criptográficas" vale.
   - A codificação de URI segue a da SigV4: só `A-Z a-z 0-9 - _ . ~` ficam como estão. A `/` fica no caminho e é codificada na consulta. Cada segmento é codificado uma vez, como o S3 exige.
   - A consulta é ordenada por nome e valor. Os cabeçalhos ficam em minúsculas, com os espaços das pontas removidos e as sequências de espaços reduzidas a um.
2. **Conferida pelos exemplos da AWS.** Os testes usam os quatro exemplos de "Signature Calculations for the Authorization Header" da documentação do Amazon S3, com as credenciais fictícias da própria AWS:
   - `GET` com `Range`;
   - `PUT` com caminho que precisa de codificação e o SHA-256 do corpo;
   - `GET ?lifecycle`, um parâmetro sem valor;
   - `GET ?max-keys=2&prefix=J`, uma consulta fora de ordem.

   As quatro assinaturas batem byte a byte.
3. **Interno.** O módulo é `pub(crate)`, porque só o serviço `s3` o usa ([ADR 0443](0443-servico-s3.md)).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| SDK da AWS (`aws-sdk-s3`) | Traz centenas de crates transitivos e um runtime próprio para uma API de cinco operações (`PUT`, `GET` com `Range`, `HEAD`, `DELETE`, `LIST`). |
| `object_store` | Bom crate, mas traz `reqwest` e as próprias abstrações de armazenamento sobre as do `rors-storage`. A decisão de 2026-12-23 foi não depender dele. |
| Assinar com uma crate de SigV4 dedicada | As disponíveis são pequenas e pouco mantidas. As ~150 linhas de montagem de texto ficam auditáveis aqui, sobre primitivas auditadas. |

## Consequências

- Nenhuma dependência nova no `Cargo.lock`: `hmac` e `sha2` já estavam no workspace.
- Uma mudança na especificação da SigV4 é responsabilidade do projeto. Os exemplos da AWS nos testes pegam regressões.

## Fora deste incremento

- O serviço `storage.service = "s3"`: configuração (`bucket`, `region`, `endpoint`, credenciais por variável de ambiente), cliente HTTPS e as operações do `Storage` (chegou no [ADR 0443](0443-servico-s3.md)).
- URLs pré-assinadas para download direto (chegou no [ADR 0449](0449-urls-pre-assinadas-do-s3.md)).
- Envio em partes (*multipart upload*) para arquivos grandes.
