# 0426. Webhooks enviados: `POST` assinado por job, com proteção contra SSRF

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0361](0361-webhooks-recebidos-assinados.md), [ADR 0362](0362-entregas-de-webhook-repetidas.md), [ADR 0022](0022-jobs-no-banco.md), [ADR 0023](0023-mailer.md), [docs/08 §8.5](../08-sistema-web.md#85-webhooks-entrada-e-saída)

## Contexto

A entrada de webhooks existe desde o [ADR 0361](0361-webhooks-recebidos-assinados.md): o extrator `Webhook<S>` confere `t=<segundos>,v1=<hex>`, o HMAC-SHA256 de `<t>.<corpo>`. A saída estava só no plano do docs/08 §8.5. A aplicação que avisa um parceiro precisava montar à mão o cliente HTTP, a assinatura, as novas tentativas e a defesa contra SSRF.

O SSRF é o risco principal. A URL de destino costuma vir de configuração ou, mais tarde, de um cadastro do cliente. Sem conferência, um `POST` para `http://169.254.169.254/` (metadados de nuvem), `localhost` ou a rede interna sai do servidor com as credenciais dele. Um DNS que responde um IP público na conferência e um privado na conexão (*DNS rebinding*) burla a checagem que resolve duas vezes.

## Decisão

1. **Crate `rors-webhooks`, exposta em `rors::webhook` com `sqlite` ou `postgres`.** A API tem:
   - `OutgoingWebhook::new(destino, evento, &payload)`, que confere o nome do destino, o evento (`[a-z0-9_.-]`, até 64, como `order.paid`) e o corpo JSON (até 32 KiB, `MAX_OUTGOING_BODY_BYTES`, abaixo do limite de dados de um job). O erro é `RORS-HOOK-004`.
   - `.deliver_later(&ctx, exec)`, que recusa um destino ausente da configuração (`RORS-HOOK-001`) e enfileira o job `rors.DeliverWebhook`. Com `&mut tx`, o webhook só sai se a transação fizer commit, como o `deliver_later` do e-mail.
2. **Destinos nomeados em `[outgoing_webhooks.<nome>]`:**
   - `url`, obrigatória e sensível, porque URLs de webhook costumam levar token;
   - `secret`, obrigatório e sensível, com pelo menos 32 bytes;
   - `header`, com padrão `webhook-signature`;
   - `timeout`, com padrão `10s` e faixa de `1s` a `1m`;
   - `allow_private_networks`, com padrão `false`.

   O boot exige `https://`. O `http://` só passa em `development` e `test`. URL com usuário e senha, sem host, com espaços ou acima de 2048 caracteres é recusada. Também é recusado um `header` que a entrega já manda ou que muda o enquadramento da requisição: `host`, `content-length`, `content-type`, `transfer-encoding`, `connection`, `te`, `trailer`, `upgrade`, `keep-alive`, `proxy-connection`, `user-agent`, `webhook-id` e `webhook-event`.

   O `Debug` da seção esconde a URL e o segredo. O `config show`, o painel e a ferramenta MCP `conventions` mostram da URL só `esquema://host/****`.
3. **Job `rors.DeliverWebhook`, na fila `default`, com até 8 tentativas e a espera exponencial do worker.** O `webhook-id` (UUID v7) é fixado no enfileiramento e vale para todas as tentativas, para quem recebe descartar cópias. A entrega é "pelo menos uma vez".
4. **Cada tentativa:**
   - resolve o host uma vez e confere todos os endereços;
   - sem `allow_private_networks`, recusa sem conectar (`RORS-HOOK-002`) se algum endereço não for público. Contam como não públicos: loopback, redes privadas, link-local (com `169.254.169.254`), CGNAT, `0/8`, multicast, faixas reservadas, de documentação e de benchmark, ULA `fc00::/7`, `fe80::/10` e Teredo. O IPv4 mapeado em IPv6, o NAT64 e o 6to4 valem pelo IPv4 que carregam;
   - com `allow_private_networks`, o link-local continua recusado: `169.254.0.0/16`, onde ficam os metadados de nuvem, e `fe80::/10`, também dentro das formas IPv6 que carregam IPv4. Ligar a opção para alcançar um serviço em `10.x` não abre o IMDS;
   - conecta só num dos endereços conferidos. Não há segunda resolução, e por isso o *DNS rebinding* não muda o destino;
   - usa TLS do `rustls` com as raízes públicas do `webpki-roots`;
   - assina o corpo no instante da tentativa, no formato que o `Webhook<S>` confere. Com o mesmo segredo nos dois lados, o app de referência recebe o que envia;
   - manda os cabeçalhos `content-type: application/json`, `webhook-id`, `webhook-event` e o de assinatura;
   - aceita só 2xx e não segue redirecionamentos;
   - respeita o `timeout` do destino, que também limita a task da conexão depois da resposta (quem nunca lê não a prende). Qualquer outra falha é `RORS-HOOK-003`, e o job tenta de novo.
5. **As mensagens não levam a URL nem o segredo, só a etapa que falhou e o status.** Mensagens de erro de dependências (DNS, TLS e HTTP) também ficam de fora.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `reqwest` como cliente | Uma dependência nova e grande. Para se defender de *DNS rebinding*, precisaria de um resolvedor próprio. O `hyper`, o `rustls` e o `webpki-roots` já estão no workspace (o `rors-proxy` os usa no ACME). |
| Conferir o host e deixar o cliente resolver de novo | Abre a janela do *DNS rebinding*: a conferência vê um IP público, e a conexão vai ao privado. |
| Conferir só o primeiro endereço resolvido | Um DNS que responde um IP público e um privado deixaria a conexão cair no privado. Por isso todos são conferidos. |
| Fila própria `webhooks` | O worker serve `jobs.queues` (padrão `default` e `mailers`). Uma fila nova ficaria sem worker em todo app existente até mudar a configuração. Na `default`, funciona sem passo extra. |
| URL passada em cada chamada | Espalha URLs com token pelo código e pelos dados dos jobs. Um nome na configuração deixa o segredo no ambiente e a URL fora do banco. |
| `allow_private_networks` liberando tudo, inclusive link-local | Quem liga a opção para um serviço interno abriria também os metadados de nuvem, alcançáveis por um DNS sequestrado. Uma lista de CIDRs permitidos fica para depois. |
| Seguir redirecionamentos | O destino deixaria de ser só a URL configurada, e um `302` para a rede interna passaria pela conferência. |

## Consequências

- **Positivas:** a aplicação avisa um parceiro com uma linha, numa transação, sem montar cliente, assinatura nem novas tentativas. O SSRF é recusado por padrão. A assinatura é a mesma da entrada, o que o teste do `hello` prova pela ida e volta.
- **Negativas e riscos:**
  - o destino interno conhecido pede `allow_private_networks = true` explícito;
  - um corpo acima de 32 KiB é recusado: o webhook leva ids e estado, e quem recebe busca o resto;
  - a fila `default` divide o worker com os jobs da aplicação;
  - um NAT64 com prefixo próprio do operador, dentro de `2000::/3`, não é reconhecido: o IPv4 embutido nele não é conferido;
  - quando o prazo estoura, a resolução pelo `getaddrinfo` continua numa thread de bloqueio até o resolvedor desistir.
- **Revisão de segurança:** o `auditor-seguranca` leu a primeira versão. Antes do commit, entraram a URL mascarada no `config show`, o prazo na task da conexão, os cabeçalhos reservados, o link-local recusado sempre e os campos do job fechados (só o `deliver_later` o monta).
- **Contratos:**
  - `rors::webhook::{OutgoingWebhook, DeliverWebhook, WebhookError, MAX_OUTGOING_BODY_BYTES}`;
  - a seção `[outgoing_webhooks.<nome>]` com 5 chaves no `KEY_DOCS` (desde 0.6);
  - os códigos `RORS-HOOK-001` a `RORS-HOOK-004`;
  - o job `rors.DeliverWebhook`;
  - os cabeçalhos `webhook-id` e `webhook-event`.

## Fora deste incremento

- Destinos cadastrados por cliente em tabela (endpoints por tenant), com a URL conferida no cadastro.
- Histórico de entregas, painel em `/_rors` e reenvio manual. As métricas por destino chegaram no [ADR 0427](0427-metricas-dos-webhooks-enviados.md).
- Assinatura pós-quântica (ML-DSA) como opção do destino.
- Fila própria configurável para os webhooks.
- Lista de CIDRs permitidos no lugar de `allow_private_networks`, e um aviso no boot quando a opção estiver ligada em produção (o aviso chegou no [ADR 0429](0429-auditoria-de-destino-aberto-a-redes-privadas.md)).
- `#[webhook(provider = ..)]` na entrada.
