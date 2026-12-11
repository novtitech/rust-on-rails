# 0182. Negociação de conteúdo (`Accept` e `Negotiate`)

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0015](0015-bridge-servidor.md), [ADR 0170](0170-respostas-rest.md), [docs/08 §8.3](../08-sistema-web.md)

## Contexto

A docs/08 prevê `Negotiate<Page<T>, Json<T>>` como o equivalente do `respond_to { html; json }` do Rails: a mesma rota responde HTML ao navegador e JSON a um cliente de API. No Axum, uma resposta (`IntoResponse`) não enxerga a requisição, então o tipo de retorno sozinho não sabe o que o cliente aceita. Sem apoio do framework, cada action leria o `Accept` à mão, e os erros comuns são:

- ignorar o `q`;
- tratar `*/*` como `application/json`;
- esquecer o `Vary: Accept`, com o que um cache entrega o JSON a um navegador.

## Decisão

1. **O extrator `rors::Accept`** lê o cabeçalho `Accept` (RFC 9110 §12.5.1):
   - para HTML e para JSON, vale a faixa mais específica que cobre o tipo (`text/html`, depois `text/*`, depois `*/*`, e o equivalente para `application/json`), com o seu `q`;
   - um `q` malformado ignora a faixa, e só as 32 primeiras faixas são lidas;
   - no empate, e sem o cabeçalho, vence o HTML, como num navegador;
   - nunca recusa a requisição.
2. **`accept.negotiate(|| html, || json)`** devolve `rors::Negotiate<A, B>`:
   - a variante é `Html(A)`, `Json(B)` ou `NotAcceptable`;
   - só a função escolhida é chamada, então a página não é montada para quem pediu JSON;
   - se o cliente recusa os dois (`q=0` ou nenhuma faixa que os cubra), a resposta é `406` com o código novo `RORS-WEB-406`.
3. **Toda resposta de `Negotiate`, inclusive a `406`, leva `Vary: Accept`.** O `append` preserva outros `Vary`.
4. **`accept.prefers_json()`** serve à action que só precisa da decisão.
5. **No exemplo:** `GET /sobre` (`home.about`) no `hello` responde `Html` ou `Json`.
6. **Fora deste incremento:**
   - outros formatos (CSV, XML);
   - o esquema da variante JSON no OpenAPI. O `#[action]` documenta `200` sem corpo.

## Alternativas consideradas

- **Negociar dentro do `IntoResponse` por uma variável de tarefa preenchida por middleware:** custaria uma camada e uma alocação por requisição para um recurso que poucas rotas usam ([ADR 0062](0062-alocacoes-por-requisicao.md)).
- **JSON no empate:** um navegador que manda `*/*` receberia JSON. Clientes de API costumam enviar `Accept: application/json`.

## Consequências

- **Positivas:** uma forma só de servir HTML e JSON na mesma rota, com o cache correto.
- **Negativas:** a action recebe o `Accept` e chama `negotiate`, em vez de só declarar o tipo de retorno.
