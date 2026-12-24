# 0474. SeaweedFS no compose do Coolify (`rors deploy coolify --with-seaweedfs`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0467](0467-deploy-coolify.md), [ADR 0468](0468-s3-http-na-rede-interna.md), [ADR 0470](0470-email-no-compose-do-coolify.md), [ADR 0472](0472-endpoint-publico-das-urls-assinadas.md), [docs/11 §Coolify](../11-deploy.md#coolify)

## Contexto

O compose do `rors deploy coolify` (ADR 0467) sobe o app, o banco e, com `--with-mailpit`, um servidor de e-mail. Os arquivos do `.storage()` ainda dependiam de um S3 de fora, ou de um SeaweedFS montado à mão no Coolify.

Montar à mão tem armadilhas que o framework conhece e o usuário não precisa conhecer:

- o modelo de SeaweedFS do Coolify libera leitura anônima dos buckets;
- o SeaweedFS não cria o bucket sozinho: um `PutObject` num bucket que não existe falha;
- o app precisa de cinco chaves do `[storage.s3]` coerentes entre si: o endpoint interno com `allow_insecure_http` (ADR 0468), o `path_style` e o `public_endpoint` com o domínio do serviço, para as URLs assinadas (ADR 0472).

## Decisão

1. **`--with-seaweedfs`** acrescenta ao compose um SeaweedFS (`chrislusf/seaweedfs:4.59`, tag fixa) no mesmo recurso, com o volume `seaweedfs-data`. O app precisa chamar `.storage()` em `App::builder()`; sem isso, o comando recusa com uma mensagem que diz o porquê.
2. **Sem acesso anônimo.** A configuração do S3 é montada na subida do contêiner, com uma identidade só: a chave é o usuário e o segredo é a senha que o Coolify gera (`SERVICE_USER_SEAWEEDFS` e `SERVICE_PASSWORD_SEAWEEDFS`). Os valores nunca entram no arquivo. Sem a chave, leitura e escrita respondem `403`.
3. **O bucket é criado por um serviço que termina.** O `seaweedfs-init` espera o SeaweedFS saudável (`/healthz` do S3) e roda `s3.bucket.create` pelo `weed shell`, com até 30 tentativas. Ele confere a saída, porque o `weed shell` sai com `0` mesmo em erro, e aceita `already exists`: nas versões seguintes, nada muda. O nome do bucket é o do app, com `-arquivos` quando ele tem menos de 3 caracteres, o mínimo do S3. Como o `migrate`, ele tem `restart: "no"` e fica fora do estado do recurso.
4. **O app aponta para ele.** Os serviços do app recebem o `[storage.s3]` completo:
   - `service = s3`, o bucket e o endpoint `http://seaweedfs:8333`;
   - `allow_insecure_http = true`, porque o host é interno (ADR 0468);
   - `path_style = true`;
   - `public_endpoint = ${SERVICE_URL_SEAWEEDFS}`, o domínio que o Coolify dá ao serviço, para as URLs assinadas (ADR 0472);
   - as credenciais pelas mesmas variáveis do Coolify.

   O `web` e o `worker` só sobem depois do bucket criado.

Antes de gerar o código, os comandos foram validados no host:

- o compose gerado passou no `docker compose config`, e os serviços `seaweedfs` e `seaweedfs-init` subiram com credenciais fictícias;
- o init criou o bucket e saiu com `0`, e rodado de novo saiu com `0` ao achar o bucket;
- o acesso anônimo recebeu `403`;
- os testes `real_bucket` do `rors-storage` (ADR 0465) passaram contra esse SeaweedFS.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| O modelo de SeaweedFS do Coolify | Libera leitura anônima dos buckets: qualquer arquivo do app ficaria público para quem souber a chave |
| Criar o bucket pelo `rors-storage` no boot | Uma permissão a mais para o app (criar buckets) em toda subida, para um passo que só existe no primeiro deploy |
| Criar o bucket pela API do filer (`POST /buckets/<nome>/?op=mkdir`) | Depende de um detalhe interno do SeaweedFS (os buckets como pastas do filer). O `s3.bucket.create` é o comando documentado |
| MinIO | Funcionaria do mesmo jeito pelo S3; o SeaweedFS é o que o ambiente de teste do projeto usa no Coolify, e só um dos dois é testado |
| Gerar a chave no compose | O Coolify já gera e guarda usuário e senha por serviço (`SERVICE_USER_*`, `SERVICE_PASSWORD_*`), como no PostgreSQL e no Mailpit |

## Consequências

- **Positivas:**
  - um app com `.storage()` vai para o Coolify com os arquivos num bucket privado do mesmo recurso, sem configuração manual;
  - as URLs assinadas funcionam pelo domínio do serviço, e os downloads e envios não passam pelo app.
- **Negativas e riscos:**
  - o segredo é passado ao `printf` que monta o JSON da configuração. As senhas do Coolify são alfanuméricas; uma senha trocada à mão com `"` ou `\` quebraria o JSON, e o SeaweedFS não subiria;
  - o SeaweedFS roda num processo só (`weed server`), com master, volume, filer e S3. Isso serve para um servidor, sem replicação. Para mais, use um S3 de fora;
  - o domínio do serviço expõe o S3 na internet. A identidade única protege os dados, mas o endpoint aceita tentativas de autenticação.
- **Fora deste incremento:**
  - o CORS do bucket para o envio direto pelo navegador, que continua sendo configuração do bucket (ADR 0453);
  - o limite de tamanho do volume e a cota por bucket;
  - o deploy pela API do Coolify.
- **Migração e compatibilidade:** opção nova. O compose sem `--with-seaweedfs` não muda.
