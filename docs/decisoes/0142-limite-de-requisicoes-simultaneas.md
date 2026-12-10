# ADR 0142: `web.max_concurrent_requests`, recusar o excesso sob sobrecarga

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/08 §8.2 traz a camada `LoadShed` + `ConcurrencyLimit`: "rejeita com 503 sob sobrecarga em vez de degradar tudo". Sem ela, um pico acima da capacidade enfileira requisições no runtime: todas ficam lentas, o pool do banco esgota, os prazos estouram juntos e a recuperação demora mais que o pico. O limite por IP (ADR 0013) não resolve, porque a sobrecarga pode vir de muitos clientes legítimos.

## Decisão

- Chave `web.max_concurrent_requests` (padrão `1024`, por processo). Acima disso, a requisição recebe na hora `503` (`RORS-WEB-503`) com `Retry-After: 1`, sem esperar vaga, e o evento sai no log `rors.overload`. A vaga volta quando a resposta termina.
- `0` desliga o limite. Acima de `1000000`, o boot falha com `RORS-CFG-002` (o semáforo não aceita qualquer valor, e nenhum processo atende tanto ao mesmo tempo).
- O health check (`web.health_path`) não conta: sob sobrecarga, o processo continua vivo para o orquestrador, que não o reinicia. O readiness conta: ficar fora do balanceador durante o pico é desejável.
- O limite fica na camada do prazo, depois da segurança e do limite por IP, como na ordem da tabela do docs/08 (`Timeout` e então `LoadShed`). Uma camada própria custaria duas alocações a mais em toda requisição e passaria do teto do ADR 0062; a recusa por CSRF ou por IP continua barata e acontece antes.
- O `rors explain action` mostra a camada `concurrency` com o limite.

## Alternativas consideradas

- **Esperar vaga numa fila com prazo (`ConcurrencyLimit` sem `LoadShed`):** mantém a latência alta para todos durante o pico, que é o problema a evitar. O cliente com `Retry-After` tenta de novo.
- **`tower::limit` e `tower::load_shed`:** exigiriam ligar features do `tower` e uma camada a mais; o semáforo do `tokio`, que já é dependência, faz o mesmo.
- **Desligado por padrão:** um padrão seguro deve proteger o app sem configuração; 1024 requisições em atendimento por processo ficam bem acima do uso comum e abaixo do ponto em que o runtime degrada.

## Consequências

- `WebSection` ganhou o campo `max_concurrent_requests` (mudança incompatível para quem monta a seção campo a campo).
- Conexões longas (streaming, SSE, WebSocket) ocupam uma vaga enquanto duram; quando existirem, o limite delas precisa de uma decisão própria.
- Com vários processos atrás de um balanceador, o limite total é a soma dos processos.
