# 0196. Cliente tipado `api-client.ts`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0016](0016-contratos-typescript.md), [ADR 0075](0075-documento-openapi.md), [ADR 0073](0073-tokens-de-api.md), [ADR 0018](0018-sessoes-e-token-csrf.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

O `rors contracts` grava o `contracts.ts` (os tipos), o `routes.ts` (a URL e o método de cada action) e o `openapi.json`. Para chamar uma API, o frontend ainda precisa montar a requisição: a URL, os cabeçalhos (`Authorization`, `Idempotency-Key`, o token contra CSRF), o JSON do corpo, a leitura do problem+json e o tipo da resposta. Feito à mão em cada chamada, isso diverge das actions e repete os mesmos erros. A docs/05 e a docs/08 preveem o `web/src/generated/api-client.ts`.

## Decisão

1. **Arquivo:** o `rors contracts` grava o `api-client.ts` junto do `openapi.json`, só quando há actions em `/api`, e o `--check` o confere como confere os demais.
2. **Forma:** `export const api = { v1: { products: { index, create, show, update, destroy } } } as const`, agrupado pelo nome da action (`api.v1.products.show`). Cada função tem a assinatura `(params, body, query?, options?) => Promise<Resposta>`, com cada parte só quando a action a tem:
   - `params`: os parâmetros do caminho (`{ "id": string | number }`; o curinga `{*caminho}` é `string`);
   - `body`: o tipo do `Json<T>`/`Body<T>`;
   - `query`: o tipo do `Query<T>`;
   - a resposta: o tipo da resposta da action, `void` sem corpo.
3. **Tipos:** saem da assinatura da action, pelos mesmos tipos `Contract` do `contracts.ts` (importados com `import type`). Um corpo ou uma resposta sem `Contract` é `unknown`, e uma query sem `Contract` é um objeto de valores simples: o cliente continua compilando, e o tipo fica tão fraco quanto o do `openapi.json`.
4. **Requisição:** o `request` usa o `fetch` do navegador e do Node, sem dependência:
   - `credentials: "same-origin"`: a sessão só vai para a mesma origem; para outra (`options.baseUrl`), vale o `options.token` (`Authorization: Bearer`);
   - o token contra CSRF do cookie `XSRF-TOKEN` vai em `X-XSRF-TOKEN` nos métodos que não são `GET`;
   - `options.idempotencyKey` vira o `Idempotency-Key`, e `options.signal` cancela;
   - cada parâmetro do caminho passa pelo `encodeURIComponent`, e `""`, `.` e `..` são recusados antes da requisição, porque o navegador resolveria `..` para outra rota; o curinga é codificado segmento a segmento;
   - os valores `null` e `undefined` da query ficam de fora.
5. **Erros:** uma resposta fora de `2xx` lança `ApiError`, com o `status`, o `problem` (o problem+json, ou `null`) e o `code` estável (`RORS-VAL-001`). Um `204` ou uma resposta que não é JSON resolve com `undefined`.
6. **TypeScript estrito:** o arquivo passa no `tsc` com `strict`, `noUncheckedIndexedAccess`, `noUnusedLocals` e `noUnusedParameters`, a configuração do projeto gerado; os auxiliares `param` e `rest` só entram quando alguma rota os usa.

## Alternativas consideradas

- **Gerar o cliente com uma ferramenta de OpenAPI** (openapi-typescript, orval): dependência de Node em tempo de geração e tipos duplicados com o `contracts.ts`. O `openapi.json` continua disponível para quem preferir.
- **Usar o `@rors/react`:** prenderia o cliente ao React e ao Bridge; o `api-client.ts` serve qualquer frontend e o Node.
- **Retornar `{ data, error }` em vez de lançar:** o `ApiError` com o `code` mantém o caminho feliz curto, e o `try`/`catch` já é o padrão do `fetch`.

## Consequências

- O frontend chama `await api.v1.products.show({ id })` com o tipo da resposta, e uma mudança na action quebra o `tsc` (etapa `web` do `rors verify`) em vez de quebrar em produção.
- A `Shape` do OpenAPI ganha os tipos TypeScript do corpo, da query e da resposta (`body_ts`, `query_ts` e `response_ts`), preenchidos pelo `#[action]`.
- O `rors g sdk` para outras linguagens continua planejado.
