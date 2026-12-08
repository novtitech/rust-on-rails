# ADR 0153: `traces_search` em desenvolvimento, pelo `request_id`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 prevê `traces_search` ao lado de `logs_tail` (ADR 0152), e a skill `rors-debug` manda o agente olhar traces e logs antes de formar uma hipótese. Ainda não há exportação OTLP nem um coletor local. O painel já guarda, por requisição, o método, o caminho, a rota, o status, a duração, o `request_id` e as consultas ao banco (ADRs 0035 e 0036). Faltava ligar as linhas de log à requisição que as emitiu.

## Decisão

- **Logs com a requisição:** a camada de captura do ADR 0152 guarda o `request_id` do span `request` (criado pela pilha HTTP com o mesmo id do cabeçalho `x-request-id`) nas extensões do span. Toda linha emitida dentro dele, inclusive em spans filhos, sai com `request_id` em `/api/logs`. Fora de uma requisição, ou com o id `-`, o campo não aparece.
- **`traces_search` no MCP** (perfil `read`, sem rodar código) lê `<panel.path>/api/requests` e `<panel.path>/api/logs` do app em `rors server` e devolve as requisições que passam nos filtros, da mais nova à mais antiga. Cada uma vem com as consultas ao banco e com `logs`, as linhas do mesmo `request_id` na ordem em que aconteceram.
- **Filtros**, combinados com E:
  - `request_id` exato;
  - `path`, um trecho do caminho, sem diferenciar maiúsculas, até 200 caracteres;
  - `status_min`, por exemplo 500;
  - `min_duration_ms`;
  - `limit`: padrão 10, até 100.
- A resposta vem marcada como `untrusted_data`, com as mesmas travas do `requests_recent`: só `127.0.0.1`, na porta de `server.port`, e um programa sem o formato do painel é recusado.

## Alternativas consideradas

- **Esperar o OTLP e um coletor local (Jaeger, Tempo):** seria o trace completo, mas exige infraestrutura que o projeto ainda não tem, e o agente precisaria de outra ferramenta para consultá-la. Esta versão usa o que o painel já guarda e continua valendo depois do OTLP.
- **Guardar os spans com tempos (árvore do trace):** daria a decomposição do tempo da requisição, mas duplicaria o que as consultas por requisição já mostram e custaria memória a cada span. Fica para quando houver o exportador.

## Consequências

- O agente vai de um erro `500` aos logs e às consultas da requisição numa chamada só: `traces_search {"status_min": 500}`.
- O `request_id` que o cliente vê no cabeçalho `x-request-id` também serve de chave de busca.
- A janela é a do painel: as últimas `panel.max_requests` requisições e as últimas 500 linhas de log.
