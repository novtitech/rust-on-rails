# 0467. `rors deploy coolify`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0030](0030-dockerfile-gerado.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0466](0466-comando-health.md), [docs/11](../11-deploy.md)

## Contexto

O critério de saída do MVP pede o e-commerce de referência em produção. Os alvos que o framework gera (VPS por SSH, Kubernetes) não estão ao alcance de quem mantém o projeto agora. O que está disponível é um Coolify, uma plataforma de self-hosting que faz o deploy de um Docker Compose lido do repositório, com domínio, TLS pelo Traefik e variáveis de ambiente pela interface.

O Coolify estende o Compose com variáveis "mágicas". A versão instalada (4.7.13) segue o padrão dos modelos que ela traz:
- `SERVICE_URL_<SERVIÇO>_<PORTA>` dá um domínio ao serviço, e `SERVICE_URL_<SERVIÇO>` o devolve;
- `SERVICE_USER_*` e `SERVICE_PASSWORD_*` geram credenciais;
- `${VAR:?}` marca uma variável como obrigatória.

Escrever esse compose à mão para cada app repetiria decisões que o framework já sabe tomar: o comando de cada papel, a migração antes do resto, a porta e a checagem de saúde.

## Decisão

1. **`rors deploy coolify --eject compose`.** Grava `deploy/coolify/docker-compose.yml`, sem sobrescrever, como o `deploy k8s --eject kustomize` (ADR 0224). Sem `--eject`, o comando recusa e diz que o deploy pela API do Coolify é planejado.
2. **Um compose padrão.** Só chaves do Compose, para o `docker compose config` validar o arquivo fora do Coolify. A migração fica fora do estado do recurso com `restart: "no"`, que o Coolify trata como o `exclude_from_hc` dos modelos dele. A chave `exclude_from_hc` não entra, porque o Docker a recusa.
3. **Os serviços.**
   - `migrate` roda `db migrate` e termina.
   - `web` (`serve`) depende dele com `service_completed_successfully`, recebe `SERVICE_URL_WEB_<porta>` e tem o `healthcheck` `["CMD", "/app/<app>", "health"]` (ADR 0466). O Coolify só troca o tráfego quando o `/ready` responde `200`.
   - `worker` entra quando o app chama `.jobs()`, também depois da migração.

   Os três recebem `RORS_ENV=production`, `RORS__SERVER__HOST=0.0.0.0`, a porta do app e `RORS__APP__URL=${SERVICE_URL_WEB}`.
4. **A origem da imagem.** Por padrão, `build` com `context: ../..` e o `Dockerfile` do projeto, com a tag local `<app>:<versão>`. O `Base Directory` do Coolify fica em `/deploy/coolify`, para a pasta do compose e a do projeto do Compose serem a mesma. Sem `Dockerfile`, o comando recusa e manda rodar o `rors generate dockerfile`. `--image` troca o build por uma imagem pronta, conferida como no `deploy k8s`: tag fixa ou digest, nunca `latest`.
5. **O banco.**
   - Com a feature `postgres`, `RORS__DATABASE__URL=${RORS__DATABASE__URL:?}`: o Coolify pede a URL, de um PostgreSQL criado nele ou de fora.
   - `--with-postgres` sobe um `postgres:17-alpine` no mesmo recurso, com `pg_isready` e credenciais `SERVICE_USER_POSTGRES` e `SERVICE_PASSWORD_POSTGRES`, e monta a URL com elas. A migração e o web esperam o banco ficar saudável. Esse banco não tem TLS e fica fora do loopback, e `production` exige `sslmode=verify-full` nesse caso (`RORS-DB-011`). Por isso o compose leva `RORS__DATABASE__ALLOW_INSECURE_TLS=true`: o tráfego não sai da rede interna do recurso. Com uma URL de fora, quem a escreve escolhe o `sslmode`, e a exceção não entra.
   - No SQLite, a URL padrão aponta para o volume `app-data`, montado em `/data` nos três serviços.
6. **Segredos fora do arquivo.** O cabeçalho do compose ensina a acrescentar `- RORS__SECAO__CHAVE=${RORS__SECAO__CHAVE:?}`. O valor fica no Coolify, e o deploy não sai enquanto faltar.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Fazer o deploy pela API do Coolify agora | Exige um token com poder sobre o servidor e decisões de projeto e ambiente que variam por instalação. O compose versionado é o passo que não depende disso, e a API pode usá-lo depois. |
| Build pack "Dockerfile" do Coolify, sem compose | Um recurso só roda um papel. A migração antes do tráfego e o worker exigiriam recursos à parte, sincronizados à mão. |
| Manter `exclude_from_hc` na migração | O Docker recusa a chave, e o arquivo deixaria de ser validável fora do Coolify. `restart: "no"` tem o mesmo efeito no Coolify. |
| O PostgreSQL sempre no compose | Quem já tem um banco gerenciado (ou um recurso PostgreSQL do Coolify, com backup) não quer outro. Fica opcional, em `--with-postgres`. |
| A migração no `command` do web (`db migrate && serve`) | A imagem não tem shell, e duas réplicas do web migrariam ao mesmo tempo. |

## Consequências

- Um app com `Dockerfile` vai ao ar no Coolify com um arquivo gerado e as variáveis obrigatórias preenchidas na interface.
- A versão nova só recebe tráfego depois da migração e do `/ready`. Uma migração que falha impede o web e o worker de subirem, e o Coolify mostra o log dela.
- O build roda uma vez por serviço do app, com o cache do Docker: o primeiro build é o caro.
- O SQLite no volume prende o app a um servidor e a uma réplica do web, como em qualquer SQLite.
- O e-commerce de referência pode cumprir o critério "em produção" no Coolify. O deploy de verdade é o passo seguinte, e o que ele mostrar entra neste ADR.
- **Primeiro deploy real (2026-12-24, Coolify 4.7.13 local, pelo repositório `novtitech/rors-ecommerce-teste`):** a imagem foi construída, e o `migrate` parou o deploy com `RORS-CFG-002`: o Coolify gerou o domínio `http://web-….sslip.io`, porque o servidor não tinha um Wildcard Domain `https`, e `production` recusa um `app.url` `http`. A recusa é a esperada: com `http`, os cookies `Secure` não funcionariam, e o app ficaria no ar pela metade. O cabeçalho do compose gerado passou a dizer que o domínio do web precisa começar com `https://`. Com o domínio trocado na interface, o Coolify não achou a porta interna do web (o `SERVICE_URL_WEB_<porta>` não bastou), e o web passou a declarar `expose: ["<porta>"]`, que abre a porta só na rede do recurso.
- **No ar (2026-12-24, deploy 26):** com o domínio `https` e a porta interna, o `migrate` terminou com 0, e o web e o worker subiram. Pelo domínio público, com o certificado do Let's Encrypt válido: `/up` e `/ready` respondem 200 (banco e migrations `ok`); `/`, `/products`, `/categories`, `/session/new`, `/registration/new` e `/password/reset/new` respondem 200; `/cart`, `/orders` e `/me` respondem 401 sem login, e uma rota que não existe, 404. A página sai com CSP por nonce, HSTS e cookies `__Host-`, `Secure` e `HttpOnly`. Com uma conta fictícia, o cadastro respondeu 201 (sem o hash da senha), a sessão abriu `/me` e `/cart`, e o pedido de redefinição de senha (202) virou o job `accounts.SendPasswordReset`, que o worker concluiu na primeira tentativa: o job só termina com o e-mail aceito pelo Mailpit.

## Fora deste incremento

- O deploy pela API do Coolify (`rors deploy coolify` sem `--eject`).
- Um SeaweedFS (S3) no mesmo recurso, com o `rors-storage` falando HTTP com ele pela rede interna (o HTTP pela rede interna chegou no [ADR 0468](0468-s3-http-na-rede-interna.md); o serviço no compose, no [ADR 0474](0474-seaweedfs-no-compose-do-coolify.md)).
- Grupos de worker (`--worker`, como no `deploy k8s`) e réplicas do web.
- A rede do proxy do Coolify em `security.rate_limit.trusted_proxies` automaticamente (chegou no [ADR 0471](0471-proxies-confiaveis-no-compose-do-coolify.md), com as redes privadas).
