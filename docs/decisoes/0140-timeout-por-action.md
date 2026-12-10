# ADR 0140: `timeout` por action no `#[action]`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/08 §8.2 traz a camada `Timeout` com "timeout global e por rota (`#[action(timeout = "2s")]`)", e o docs/17 cita `#[action(timeout = "60s")]`. Só existia o `web.timeout`, igual para todas as rotas: um relatório legítimo de 40 s obrigava a subir o prazo de todo o app, e uma busca que deveria responder em 1 s esperava o prazo global inteiro.

## Decisão

- `#[action(.., timeout = "60s")]` declara o prazo da action. Unidades: `ms`, `s` e `m`, inteiros, de 1 ms a 10 min. O valor é conferido na compilação: sem unidade, unidade desconhecida, zero ou acima de 10 min é erro do `#[action]`, assim como o atributo repetido.
- O prazo vira `ActionDef::timeout`. A camada de prazo da pilha padrão continua uma só: como o `Router::layer` envolve cada rota já casada, ela lê o `MatchedPath` e o método, procura o prazo da action e, se não houver, usa o `web.timeout`. Assim o prazo da action pode ser **maior ou menor** que o global, e as camadas por fora (segurança, limite) não mudam de lugar.
- Um `HEAD` sem action própria usa o prazo do `GET` do mesmo path, como o roteador.
- Estourado o prazo, a resposta é a mesma do `web.timeout`: `503` em problem+json, com o prazo na mensagem.
- O `rors routes --json` mostra `timeout_ms` das actions que o declaram, e o `rors explain action` mostra o prazo efetivo e de onde ele vem.

## Alternativas consideradas

- **Camada `tokio::time::timeout` dentro da rota:** só consegue encurtar o prazo, porque o `web.timeout` por fora corta antes; o caso mais comum (relatório lento) ficaria sem solução.
- **Override por fatia no `slice.toml` (`[slice.overrides] web.timeout`):** também planejado no docs/17, mas resolve outro problema (a fatia inteira); o prazo de uma action fica melhor junto dela.
- **Sem teto:** requisição de vários minutos segura conexão e memória; acima de 10 min, o trabalho vai para um job.

## Consequências

- O prazo fica junto da action, visível na revisão e no `explain action`.
- O `web.timeout` também limita a leitura do corpo (`with_body_timeout`) e a leitura do token contra CSRF; esses prazos continuam globais.
- O `rate_limit` por action, do mesmo exemplo do docs/17, veio no [ADR 0141](0141-rate-limit-por-action.md).
