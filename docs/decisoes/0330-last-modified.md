# 0330. `Last-Modified` e `If-Modified-Since`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0163](0163-etag.md), [ADR 0062](0062-alocacoes-por-requisicao.md), [ADR 0187](0187-link-e-status-das-tuplas-no-openapi.md), [docs/08 §8.4](../08-sistema-web.md#84-apis-rest)

## Contexto

O [ADR 0163](0163-etag.md) pôs o `ETag` automático e o `304` com `If-None-Match`, e deixou de fora o `Last-Modified` com `If-Modified-Since`. Muitos clientes e caches HTTP só guardam a data. Para um recurso com `updated_at`, a data é a validação mais barata: a action já a tem, e o `304` sai sem ler o corpo.

## Decisão

1. **`rors::LastModified`**, a data da última alteração, devolvida junto do corpo: `(LastModified, Json<T>)`. Os construtores devolvem `Option`, porque uma data HTTP só vai de 1970 a 9999:
   - `from_unix_secs`;
   - `from_unix_micros`, a unidade do `Timestamp` do `rors-record`, descartando a fração;
   - `from_system_time`, para o `modified()` de um arquivo.

   A resposta leva `Last-Modified: Sun, 06 Nov 1994 08:49:37 GMT`.
2. **`304` com `If-Modified-Since`**: em `GET`, quando a resposta é `200` com `Last-Modified` e essa data não passa da que o cliente mandou, a resposta vira `304` sem corpo. Os cabeçalhos ficam, menos os que descrevem o corpo, como no `304` do `ETag`. Vale para um `Last-Modified` posto pela action, com o tipo ou à mão.
3. **Só respostas revalidáveis:** uma resposta com `Cache-Control: no-store` segue inteira, como no `ETag`. A sessão marca `no-store` quando grava um cookie novo (sessão rotacionada ou segredo de CSRF novo). Um `304` ali faria o navegador mostrar a página antiga, com o token do segredo anterior (achado da auditoria de segurança).
4. **Precedência da RFC 9110 §13.1.3:** com `If-None-Match` na requisição, o `If-Modified-Since` é ignorado e vale só a etiqueta. Uma data inválida também é ignorada, e a resposta segue completa.
5. **O `ETag` primeiro:** com `web.etag` ligado, o `304` leva o mesmo `ETag` que o `200` levaria (RFC 9110 §15.4.5). Com `web.etag = false`, o `If-Modified-Since` continua valendo; sem esse cabeçalho, a camada nem olha a resposta.
6. **Leitura das três formas da RFC 9110 §5.6.7** (IMF-fixdate, RFC 850 e asctime), que a RFC obriga quem lê a aceitar. O texto tem no máximo 64 bytes, e o segundo 60 não é aceito. O ano de dois dígitos da RFC 850 vai de 1970 a 2069. A escrita usa só o IMF-fixdate. O módulo `http_date` é próprio, sem dependência nova, e também monta o `Sunset` do [ADR 0164](0164-deprecation-e-sunset.md).
7. **Na mesma camada do `ETag`** (a do prazo), sem camada nova. Em `GET` sem `If-Modified-Since`, o custo não muda ([ADR 0062](0062-alocacoes-por-requisicao.md)).
8. **No OpenAPI,** `(LastModified, Json<T>)` documenta `200` com o esquema de `T`, como `(ETag, Json<T>)` ([ADR 0187](0187-link-e-status-das-tuplas-no-openapi.md)).
9. **No exemplo:** o `categories.show` do `hello` põe o `Last-Modified` do `updated_at`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `Last-Modified` automático a partir do `updated_at` | A camada HTTP não sabe de onde veio o corpo; uma lista ou uma composição não tem um `updated_at` só |
| Ler só o IMF-fixdate | A RFC obriga quem lê a aceitar os três formatos; clientes antigos ainda mandam o asctime |
| A crate `httpdate` | Já vem com o `hyper`, mas seria dependência direta nova; as duas funções são curtas e testadas |
| `If-Modified-Since` só com `web.etag` ligado | São validações independentes; desligar o hash do corpo não deve desligar a data que a action pôs |

## Consequências

- **Positivas:**
  - caches e clientes que guardam só a data recebem `304`, sem ler nem enviar o corpo;
  - o `304` por data não calcula o hash quando o `ETag` está desligado.
- **Negativas e riscos:**
  - a data HTTP tem resolução de segundos: duas alterações no mesmo segundo têm a mesma data. O `ETag` automático continua distinguindo as duas.
- **Migração e compatibilidade:**
  - tipo novo; nenhuma resposta muda sem `Last-Modified`.
- **Fora deste incremento:**
  - o `Last-Modified` no `Download` de arquivos, a partir da data do arquivo (chegou no [ADR 0342](0342-last-modified-no-download.md));
  - o `If-Unmodified-Since` (continua do [ADR 0166](0166-if-match.md); chegou no [ADR 0331](0331-if-unmodified-since.md));
  - o `ETag` fraco calculado pela action sem montar o corpo.
