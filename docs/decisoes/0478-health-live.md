# 0478. `health --live`: a sonda de liveness pelo binário

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0029](0029-readiness.md), [ADR 0466](0466-comando-health.md)

## Contexto

O `<app> health` (ADR 0466) sonda o `web.ready_path` (`/ready`): banco acessível, migrations aplicadas e fora do desligamento. É a pergunta certa para trocar o tráfego de versão. Os orquestradores fazem também outra pergunta, a de *liveness*: o processo ainda responde, ou travou e precisa ser reiniciado? Para essa, o `/ready` é a sonda errada. Com o banco fora do ar por um minuto, todas as instâncias respondem `503` no `/ready`, e um orquestrador que reinicia por ele reinicia todas ao mesmo tempo, sem que isso conserte o banco.

O `web.health_path` (`/up`) responde `200` enquanto o processo atende, sem tocar no banco. Numa imagem distroless sem `curl`, a sonda por comando precisava do próprio binário para chegar a ele. O ADR 0466 deixou isso para depois.

## Decisão

1. **`<app> health --live`.** Faz o mesmo que o `health`, com o `GET` em `web.health_path` (padrão `/up`) em vez do `web.ready_path`. Sai com `0` só com `200` e diz `✔ no ar (GET /up → 200)`, ou `✗ não está no ar (..)` com o status recebido.
2. **O resto igual ao ADR 0466.** Lê só a configuração, sem os ganchos de boot, usa o mesmo endereço de escuta (loopback quando o servidor escuta em todos), o mesmo prazo de 3 segundos e a mesma recusa com o TLS embutido.
3. **`--live` só no `health`.** Em outro comando, como `serve --live`, a opção dá erro (`` `--live` só vale em `health` ``), em vez de ser ignorada.
4. **O compose do Coolify não muda.** O `healthcheck` do Compose decide quando o Coolify troca o tráfego, e essa é a pergunta do `/ready`. O `--live` serve a orquestradores com uma sonda de liveness por comando, separada da de prontidão.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um comando separado (`<app> live`) | Mais um nome na lista de comandos, para a mesma sonda com outro caminho. |
| `health --path /qualquer` | Deixaria a sonda apontar para uma action com efeito, e o caminho escrito no compose deixaria de seguir a configuração do app. Os dois caminhos que importam já estão na configuração. |
| Trocar o `healthcheck` do Coolify para o `--live` | O Coolify passaria a trocar o tráfego para uma versão com migrations pendentes. |

## Consequências

- Um orquestrador com sonda por comando pode separar as duas perguntas: `["/app/<app>", "health", "--live"]` para reiniciar e `["/app/<app>", "health"]` para receber tráfego.
- Mudar `web.health_path` não exige mudar a sonda.

## Fora deste incremento

- Sondar por `https` com o TLS do servidor embutido (ADR 0466).
