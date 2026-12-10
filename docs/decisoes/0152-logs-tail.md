# ADR 0152: últimas linhas de log no painel e `logs_tail` no MCP

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/14 §14.5 prevê `logs_tail` entre as ferramentas de runtime do MCP, ao lado de `requests_recent` e `n_plus_one_list`, que já leem a API do painel de desenvolvimento (ADR 0035). O app escreve os logs no terminal do `rors server`, que o agente não vê. Ler um arquivo de log exigiria configurar um destino em disco, e o agente teria de descobrir onde fica e lidar com rotação.

## Decisão

- **Captura em memória:** o `init_tracing` acrescenta ao subscriber uma camada que guarda as últimas 500 linhas: instante, nível, alvo, mensagem e até 32 campos. Cada texto é cortado em 2.048 caracteres. A camada só passa a guardar quando o painel está ligado no boot (`development` e `test`); fora disso, custa uma leitura atômica por evento. Ela vê só o que passa no filtro de `log.level`, como o terminal.
- **Painel:** a página mostra as 100 linhas mais recentes na seção "Logs", com tudo escapado. `<panel.path>/api/logs` devolve `{ "max": 500, "logs": [...] }`, da linha mais nova à mais antiga, com as mesmas travas das outras rotas do painel: só conexões diretas do loopback, só `GET`/`HEAD` e `Cache-Control: no-store`.
- **MCP:** `logs_tail` (perfil `read`, sem rodar código) lê essa rota do app em `rors server`, em `127.0.0.1` e na porta de `server.port`, como o `requests_recent`. Os argumentos são:
  - `limit`: padrão 50, até 200;
  - `level`: devolve daquele nível para cima, então `warn` traz `WARN` e `ERROR`; um nível inválido é recusado;
  - `contains`: filtra a mensagem sem diferenciar maiúsculas, com até 200 caracteres.
  A resposta vem marcada como `untrusted_data`, e um programa na porta sem o formato do painel é recusado.

## Alternativas consideradas

- **Arquivo de log com rotação:** exigiria configurar um destino em disco, que muitos projetos não querem em desenvolvimento, e o agente ainda teria de saber o caminho. A memória do processo já é o que o painel usa para as requisições.
- **Guardar os logs em todos os ambientes:** em produção, os logs vão para o coletor, e um buffer local só gastaria memória e manteria dados sem necessidade.
- **Streaming (`tail -f`):** as ferramentas MCP são chamadas pontuais. Repetir a chamada com `limit` cobre o uso de um agente.

## Consequências

- Os logs ficam acessíveis ao agente sem sair do MCP, com os mesmos cuidados do painel: loopback e só em desenvolvimento.
- Eventos emitidos antes do boot do app, ou num processo sem o painel (o worker separado), não aparecem.
- A skill `rors-debug` dos projetos gerados passa a indicar o `logs_tail`.
- O `traces_search` veio no [ADR 0153](0153-traces-search.md), ligando as linhas de log às requisições pelo `request_id`.
