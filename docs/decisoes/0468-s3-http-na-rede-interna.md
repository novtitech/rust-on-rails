# 0468. O serviço `s3` por HTTP na rede interna

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0443](0443-servico-s3.md), [ADR 0465](0465-teste-do-s3-num-bucket-real.md), [ADR 0467](0467-deploy-coolify.md), [docs/09](../09-seguranca.md)

## Contexto

O serviço `s3` do `.storage()` (ADR 0443) só aceita um `storage.s3.endpoint` `http://` em `development` e `test`. Em produção, exige `https://`. Para um bucket na internet (AWS S3, R2, Tigris) é o certo: sem TLS, os arquivos e as requisições assinadas passariam abertos pelo caminho.

Num self-hosting como o Coolify (ADR 0467), o bucket costuma ser um contêiner ao lado do app: um SeaweedFS ou MinIO no mesmo Docker Compose, alcançado pelo nome do serviço (`http://seaweedfs:8333`) numa rede que só os dois enxergam. Esses servidores falam HTTP por padrão, e dar a eles um certificado que o app aceite exige uma CA própria. Hoje, quem está nesse cenário não tem como usar o `s3` em `production`.

## Decisão

1. **A chave `storage.s3.allow_insecure_http`**, padrão `false`. O nome diz o que ela faz, como pede o docs/17 para todo recurso inseguro, e segue o `database.allow_insecure_tls`, que faz o mesmo para o PostgreSQL.
2. **Só para um host da rede interna.** Com a chave ligada, `http://` passa em qualquer ambiente quando o host do endpoint é:
   - um nome sem ponto (o serviço de um Compose, resolvido pelo DNS interno do Docker); desde o [ADR 0469](0469-smtp-sem-tls-na-rede-interna.md), começando por letra;
   - `localhost`;
   - um IP privado (`10/8`, `172.16/12`, `192.168/16`), de loopback ou local único do IPv6 (`fc00::/7`).

   Um nome com ponto ou um IP público é recusado no boot, com `RORS-STOR-001` e uma mensagem que manda usar `https://`. Também são recusados o link-local (`169.254/16`) e o `fd00:ec2::/32`, onde as nuvens servem as credenciais da máquina. A checagem olha o host já normalizado pelo crate `url`: `http://2130706433` e `http://0x7f.1` chegam como `127.0.0.1`, e um IPv4 mapeado no IPv6 é recusado. É uma barreira contra um endpoint copiado errado; ela não confere o DNS.
3. **Sem URLs assinadas.** O endereço do bucket só existe para o app, então `presigned_download` e `presigned_upload` (e o `start_direct_upload`) devolvem `None`, como no `disk`. O download e o envio passam pelo app, e o código gerado pelo scaffold já trata esse caso. Assim o navegador nunca recebe o host interno, a porta e o bucket, nem tenta baixar por HTTP. Em `development` e `test`, o MinIO local continua com URLs assinadas.
4. **O boot avisa.** Com o HTTP aceito fora de `development` e `test`, sai um `warn` no log com o ambiente e o host, e nenhum segredo.
5. **A mensagem ensina.** Sem a chave, o erro de `http://` em produção cita `storage.s3.allow_insecure_http = true` para um bucket na rede interna.
6. **Nada muda com `https://`.** A chave só afrouxa o esquema; usuário e senha na URL, caminho e consulta continuam recusados. Um endpoint sem esquema (`seaweedfs:8333`) é recusado com "precisa ser `https://`", antes das demais checagens.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar `http://` em produção sem chave | Um endpoint copiado com `http://` mandaria arquivos sem criptografia pela internet sem ninguém perceber. Isso falharia aberto. |
| Chave sem restrição de host | Seria uma porta aberta para o mesmo erro, agora com um "sim" escrito na configuração. A restrição cobre o caso que motivou a chave e nada além. |
| Um motivo em `[security.allow_insecure]`, como o CSRF e a CSP | Aquela seção desliga proteções da aplicação HTTP e exige o motivo num arquivo versionado. Aqui é o transporte até um serviço, e o precedente é o `database.allow_insecure_tls`, um booleano que aceita variável de ambiente, para o mesmo caso no PostgreSQL. A chave nova segue o banco e vai além dele ao restringir o host. |
| Resolver o nome no boot e conferir se o IP é privado | O DNS pode mudar depois do boot, e um nome com ponto pode apontar para fora. Conferir só o que está escrito na URL é previsível e não depende da rede. |
| Exigir TLS com uma CA própria (`storage.s3.ca_file`) | É o caminho certo quando o bucket está noutra máquina, mas é configuração a mais para dois contêineres na mesma rede. Fica para depois. |

## Consequências

- Um app no Coolify com um SeaweedFS no mesmo recurso usa o `s3` em produção com `RORS__STORAGE__S3__ALLOW_INSECURE_HTTP=true`.
- Entre o app e o bucket, os arquivos trafegam sem criptografia. A SigV4 continua impedindo que alguém na rede altere uma requisição ou reaproveite a assinatura noutra, mas não esconde o conteúdo. Quem liga a chave assume que a rede do Compose é só do app e do bucket.
- Um nome sem ponto pode ser completado pelo `search` do `resolv.conf` e sair da máquina, e alguns domínios de topo respondem no próprio nome (`http://ai`). Num contêiner do Docker, o DNS interno responde primeiro pelo serviço do Compose, mas repassa o que não conhece. A checagem pega um endpoint copiado errado, não um nome escolhido mal.
- Com o bucket interno, todo download e todo envio passam pelo app: mais banda e memória no app, nenhuma URL que leve ao bucket.

## Fora deste incremento

- Um endpoint público para as URLs assinadas (`storage.s3.public_endpoint`), separado do endpoint interno (chegou no [ADR 0472](0472-endpoint-publico-das-urls-assinadas.md)).
- TLS com uma CA própria (`storage.s3.ca_file`) (chegou no [ADR 0475](0475-ca-propria-do-s3.md)).
- O SeaweedFS no compose do `rors deploy coolify` (`--with-seaweedfs`).
