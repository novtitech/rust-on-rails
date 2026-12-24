# 0471. Proxies confiáveis no compose do Coolify

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0467](0467-deploy-coolify.md), [ADR 0012](0012-protecoes-http-padrao.md), [docs/09](../09-seguranca.md)

## Contexto

No Coolify, o Traefik termina o TLS e repassa a requisição ao app pela rede do Docker. Para o app, toda conexão vem do IP do proxy. O limite de requisições e o extrator `ClientIp` só leem o `X-Forwarded-For` de um endereço em `security.rate_limit.trusted_proxies`, que vem vazio por padrão.

O compose do `rors deploy coolify` (ADR 0467) só deixava um comentário pedindo para listar a rede do proxy. Sem a lista:
- **o limite fica coletivo:** todos os usuários dividem a mesma cota. O e-commerce limita o login a 10 por minuto por IP, o que vira 10 por minuto para o site inteiro, e um único cliente esgota a cota de todos;
- **o log enche:** a cada requisição sai o aviso de `X-Forwarded-For` recebido de uma conexão fora da lista.

A rede do proxy muda de instalação para instalação. Neste Coolify é `10.0.1.0/24`, e o padrão do Docker usa `172.17.0.0/16` em diante.

## Decisão

1. **O `web` confia nas redes privadas.** O compose dá ao serviço `web`:
   ```
   RORS__SECURITY__RATE_LIMIT__TRUSTED_PROXIES=["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"]
   ```
   São as faixas em que o Docker põe as redes de contêineres, então o Traefik de qualquer instalação fica dentro delas. O `migrate` e o `worker` não atendem requisições e não recebem a variável.
2. **Por que é seguro aqui.** O compose gerado não publica a porta do app, então só chegam ao `web` o proxy e os contêineres das redes do recurso. Confiar nessas redes é confiar no proxy e nos serviços do próprio app. O cabeçalho do compose avisa para não publicar a porta.
3. **A lista do projeto vale.** Se a configuração versionada (`config/production.toml`, `config/default.toml` ou `rors.toml`) já define `trusted_proxies` com uma lista não vazia, a variável fica de fora, porque ela substituiria a lista do arquivo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter só o comentário | O limite fica coletivo, e a falha só aparece com usuários de verdade, como bloqueio de login. |
| Descobrir a rede do proxy no Coolify | Exige a API ou o `docker network inspect` no servidor, fora do alcance de um arquivo gerado. Um recurso pode ainda ficar em mais de uma rede. |
| A rede `10.0.1.0/24` do Coolify padrão | Cobriria só uma instalação. Em outra, o limite ficaria coletivo sem nenhum aviso de erro. |
| Confiar em qualquer endereço (`0.0.0.0/0`) | O framework recusa: todo cliente poderia escolher o próprio IP pelo `X-Forwarded-For`. |

## Consequências

- Atrás do Traefik do Coolify, cada cliente tem a própria cota de requisições, e o `ClientIp` mostra o endereço real.
- Quem publicar a porta do app (`ports:`) numa rede privada deixa os clientes dessa rede escolherem o próprio IP pelo `X-Forwarded-For`. Nesse caso, liste só a rede do proxy em `trusted_proxies`.

## Fora deste incremento

- Descobrir a rede do proxy no deploy pela API do Coolify (`rors deploy coolify` sem `--eject`).
