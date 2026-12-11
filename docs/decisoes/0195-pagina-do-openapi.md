# 0195. Página HTML do OpenAPI em `/api/docs`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [ADR 0012](0012-protecoes-http-padrao.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

A docs/08 prevê o OpenAPI 3.1 em `/api/openapi.json` e uma UI em `/api/docs`. As UIs conhecidas (Swagger UI, Redoc, Scalar) são aplicações JavaScript. Para usá-las, seria preciso:

- carregá-las de uma CDN, que a CSP padrão (`script-src` com nonce, sem `unsafe-inline`) bloqueia e que tira o app do ar quando a CDN cai;
- ou embutir no binário alguns megabytes de JavaScript de terceiros, uma dependência nova que exigiria revisão de supply chain.

## Decisão

1. **`web.openapi_docs_path`** (padrão `/api/docs`; vazio desliga) serve uma página HTML montada no servidor a partir do mesmo documento do `web.openapi_path`, sem JavaScript.
2. **Quando é servida:** só quando o documento é, ou seja, em `development` e `test`, ou com `web.openapi_public`. Desligar o `openapi_path` também desliga a página. Ela não mostra nada que o JSON não mostre.
3. **Conteúdo:**
   - o título, a versão e o link para o JSON;
   - um índice das operações;
   - para cada operação: o método, o caminho, o `summary`, o `operationId`, a marca de depreciada, a tabela de parâmetros (nome, onde, se é obrigatório, tipo e descrição), o corpo e as respostas (status, esquema e cabeçalhos, como o `Link`);
   - os esquemas, com cada campo, o tipo, se é obrigatório e a descrição.

   Um `$ref` vira link para o esquema.
4. **Segurança:**
   - Todo texto do documento passa pelo escape de HTML, inclusive o `///` das actions e dos contratos.
   - O único estilo é um `<style>` com o nonce da CSP da requisição, então a CSP continua sem `unsafe-inline`.
   - A descrição de um tipo para em 8 níveis de aninhamento.
5. **Custo:** o corpo é montado uma vez, no boot; a cada requisição só entra o nonce. Um documento que não é um objeto JSON é erro de boot (`RORS-CONTRACT-001`), o que o gerador do framework nunca produz.

## Alternativas consideradas

- **Swagger UI ou Scalar por CDN:** bloqueados pela CSP padrão e dependentes de terceiros em tempo de execução.
- **Embutir o JavaScript de uma UI:** uma dependência grande, fora do controle do projeto. Fica para quando houver demanda por "experimentar a requisição" na página.

## Consequências

- Quem consome a API lê a documentação no navegador sem ferramenta externa. Para experimentar requisições, o `openapi.json` continua servindo a qualquer cliente OpenAPI.
- `web.openapi_docs_path` entra na lista de caminhos do framework, como o `openapi_path`, e conflita com o painel e com os caminhos de saúde, prontidão e métricas.
