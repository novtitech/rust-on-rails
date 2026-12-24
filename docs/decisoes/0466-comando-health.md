# 0466. Comando `health`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0029](0029-readiness.md), [ADR 0030](0030-dockerfile-gerado.md), [docs/11](../11-deploy.md)

## Contexto

A imagem gerada pelo `rors generate dockerfile` é distroless, sem shell nem `curl`, e por isso não tem `HEALTHCHECK` (ADR 0030). Isso basta para os orquestradores que sondam pela rede, como as `readinessProbe` do Kubernetes, o Fly e o `rors deploy onprem`. O Docker Compose é diferente: o `healthcheck` de um serviço é um comando rodado dentro do contêiner, e o Coolify decide por ele se uma versão nova subiu. Sem um comando que faça a requisição, o serviço web no Compose fica sem checagem de saúde, e o Coolify troca o tráfego para uma versão que ainda não respondeu.

## Decisão

1. **`<app> health`.** O próprio binário faz `GET` em `web.ready_path` (padrão `/ready`) na instância da máquina. Sai com `0` só com `200`, e com `1` em qualquer outro caso, dizendo qual:
   - o status recebido;
   - o servidor que não respondeu;
   - o prazo de 3 segundos estourado;
   - a configuração inválida.
2. **Só a configuração.** O `health` é tratado antes do `build`: lê as mesmas camadas de configuração, mas não roda os ganchos de boot, não abre o banco e não toca no storage. Roda a cada poucos segundos, e quem confere o banco e as migrations é o `/ready`, no processo do servidor (ADR 0029).
3. **O endereço de escuta.** Usa `server.host` e `server.port`. Quando o servidor escuta em todos os endereços (`0.0.0.0` ou `::`), a sonda vai ao loopback da mesma família. Um nome de host é resolvido na conexão.
4. **Só HTTP.** Com o TLS do servidor embutido (`server.tls`), o `health` falha e diz que a sonda deve ir por `https`. Atrás de um proxy que termina o TLS, como o Traefik do Coolify, o app fala HTTP e o comando funciona.
5. **Sem `HEALTHCHECK` na imagem.** O mesmo `HEALTHCHECK` valeria para o worker, que não serve HTTP e ficaria sempre doente. O `health` entra só no `healthcheck` do serviço web, no compose.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Pôr `curl` ou `wget` na imagem | Troca a distroless por uma imagem com shell e mais pacotes para auditar, só para a sonda. |
| Um binário de sonda à parte, copiado na imagem | Mais um artefato para construir e manter, e ele teria que repetir a leitura da configuração para achar a porta e o caminho. |
| `health` subindo o app inteiro, como os outros comandos | Rodaria os ganchos de boot a cada sonda: conexões com o banco, a varredura do storage, avisos no log. |
| Sondar `web.health_path` (`/up`) | O `/up` só diz que o processo responde. O `/ready` diz se a instância deve receber tráfego (banco, migrations, desligamento), que é a pergunta do Compose ao trocar de versão. |

## Consequências

- O compose do Coolify e qualquer outro compose podem declarar `healthcheck: test: ["CMD", "/app/<app>", "health"]` no serviço web.
- A sonda segue a configuração do app: mudar `server.port` ou `web.ready_path` não exige mudar o compose.
- Com migrations pendentes, o `health` falha (`503`): uma versão nova só é dada como saudável depois da migração.

## Fora deste incremento

- Sondar por `https` com o TLS do servidor embutido.
- Um `health --live`, que sonde o `web.health_path` em vez do `/ready` (chegou no [ADR 0478](0478-health-live.md)).
