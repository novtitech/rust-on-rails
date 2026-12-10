# 0326. Túneis WebSocket no `status` do `rors-proxy`

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0038](0038-rors-proxy.md), [ADR 0325](0325-websocket-no-rors-proxy.md)

## Contexto

O `rors-proxy` repassa WebSocket por túneis (ADR 0325). O `rors-proxy status` mostrava, por app:
- o upstream ativo;
- as requisições esperando o upstream (`in_flight`);
- as atendidas (`requests`).

Um túnel aberto não aparecia em nenhum deles. Depois de um `switch`, quem operava o deploy não sabia quantos clientes continuavam presos ao upstream antigo nem quando era seguro desligá-lo. Um túnel que não fechava também não aparecia. O ADR 0325 deixou esse número de fora.

## Decisão

1. **Cada app conta os túneis abertos agora,** em qualquer upstream:
   - o túnel entra na conta quando as duas conexões já trocaram de protocolo;
   - ele sai quando o túnel termina, por qualquer motivo: uma ponta fecha, o `idle_timeout` vence ou o proxy desliga.

   Uma guarda faz o desconto, também quando a tarefa é abortada.
2. **O `status` mostra o número:**
   - na coluna `TÚNEIS` do texto;
   - no campo `tunnels` do `--json`.

   Depois de um `switch`, os túneis do upstream antigo continuam contando até fecharem.
3. **Compatível nos dois sentidos:**
   - o campo é novo no JSON;
   - uma CLI nova lendo a resposta de um proxy anterior, sem o campo, mostra `0` (`#[serde(default)]`).
4. **Fora deste incremento:**
   - o número por upstream;
   - um tempo de vida máximo do túnel.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Somar os túneis ao `in_flight` | O `in_flight` mede requisições esperando o upstream; um túnel aberto por horas o deixaria sem sentido |
| Contar por upstream | Pediria um mapa por endereço que muda a cada `switch`; o total por app já diz se ainda há clientes presos ao antigo, porque os novos vão para o novo |

## Consequências

- **Positivas:**
  - o `status` diz quantos WebSockets seguem abertos e se o upstream antigo ainda tem clientes depois do `switch`.
- **Negativas:**
  - o número não separa os túneis do upstream antigo dos do novo.

## Verificação

- **Testes:**
  - `a_websocket_is_tunneled_and_stays_on_its_upstream_after_the_switch` (`rors-proxy/tests/proxy.rs`) passa a conferir o `tunnels`:
    - 1 com o túnel aberto;
    - 1 depois do `switch`;
    - 2 com um novo no upstream novo;
    - 0 depois que os dois fecham;
  - `the_status_of_an_older_proxy_reads_with_no_tunnels` (`rors-proxy/src/control.rs`) lê a resposta sem o campo como `0`.
- **Com o binário,** um cliente `WebSocket` do Node 24 manteve um túnel aberto por 3 s até um servidor WebSocket mínimo em Node:

  ```text
  APP                  UPSTREAM               ANDAMENTO  ATENDIDAS  TÚNEIS  HOSTS
  loja                 127.0.0.1:38521                0          1       1  localhost
  ```

  O `--json` trouxe `"tunnels": 1`. Depois que o cliente saiu, o `status` mostrou `0` na coluna.
- **O que a contagem mostrou:** na primeira execução, o túnel continuou contado depois da saída do cliente. O servidor de teste mantinha a conexão meio aberta: o `http.Server` do Node usa `allowHalfOpen`, e o servidor recebia o fim do cliente sem fechar o seu lado. O proxy repassa o meio fechamento do TCP e espera o upstream fechar, ou o `idle_timeout`. Com o servidor de teste fechando o seu lado ao receber o fim, a conta voltou a `0`. Um upstream que deixa conexões meio abertas segura o túnel até o `idle_timeout`, e agora isso aparece no `status`.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - sem contar;
  - sem descontar;
  - o número fora da resposta do controle;
  - sem o `serde(default)`.
