# 0064. Certificados por ACME no `rors-proxy`

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0041](0041-https-no-proxy.md), [ADR 0063](0063-recarga-de-certificados-no-proxy.md), [ADR 0040](0040-unidade-systemd-do-proxy.md), [docs/11](../11-deploy.md)

## Contexto

O HTTPS do proxy (ADR 0041) lê o certificado de cada app de arquivos, e a recarga por `SIGHUP` (ADR 0063) troca esses arquivos sem reiniciar. Falta obter e renovar os certificados. Hoje isso exige uma ferramenta à parte, como o `certbot`.

Essa ferramenta tem um problema com o proxy. O desafio HTTP-01 do ACME (RFC 8555) é respondido na porta 80, e a porta 80 é do proxy. O `certbot` precisaria parar o proxy (modo `standalone`) ou gravar numa pasta que alguém sirva (modo `webroot`), e o proxy não serve arquivos.

O docs/11 planeja "TLS automático via ACME" desde o início.

## Decisão

1. **Por app, por opção:** `acme = true` no app, no lugar de `tls_cert` e `tls_key`, que continuam valendo para quem traz o próprio certificado. Os dois juntos são recusados.
   - O certificado cobre todos os `hosts` do app, num pedido só. Cada host precisa ser um nome de domínio com pelo menos dois rótulos e um TLD não numérico. Um rótulo só (`intranet`) ou um IP são recusados na leitura, porque nenhuma autoridade pública os emite.
   - Os arquivos ficam em `<acme.dir>/<app>/cert.pem` e `key.pem`.
2. **Seção `[acme]`**, exigida por um app com `acme = true`:

   | Chave | Padrão | Regra |
   |-------|--------|-------|
   | `directory` | Let's Encrypt (produção) | URL `https://` |
   | `contact` | (obrigatória) | `mailto:` e um e-mail |
   | `terms_of_service_agreed` | `false` | precisa ser `true`: quem configura leu os termos da autoridade |
   | `dir` | `/var/lib/rors-proxy/acme` | absoluto. Fica dentro do `StateDirectory` da unidade; outro caminho precisa de `ReadWritePaths=` por causa do `ProtectSystem=strict` |
   | `renew_before` | `30d` | de `1d` a `60d` |
   | `check_interval` | `12h` | de `60s` a `24h` |
   | `ca_roots` | raízes do `webpki-roots` | PEM absoluto, para uma autoridade interna ou de teste |

   - `[acme]` exige `server.https`.
   - Erros de configuração são `RORS-PROXY-001`, como os demais do `proxy.toml`.
3. **HTTP-01 servido pelo próprio proxy:**
   - `GET /.well-known/acme-challenge/<token>` no HTTP, para um host de um app ACME, responde a autorização de chave só se houver um desafio pendente para aquele host e aquele token. Senão, `404`.
   - Os desafios ficam na memória: no máximo 1024 ao mesmo tempo, tokens só em base64url, e todos saem quando o pedido termina, com sucesso ou não.
   - A resposta vem antes do redirecionamento `308` para o HTTPS. As autoridades fazem a validação HTTP-01 na porta 80.
4. **Emissão e renovação numa tarefa do proxy:**
   - No início, e depois a cada `check_interval`, a tarefa confere cada app ACME. Um app recebe certificado novo nestes casos:
     - falta o certificado ou a chave;
     - o certificado é ilegível;
     - a chave não é a do certificado;
     - o certificado não cobre os `hosts` atuais;
     - o certificado vence em breve. A folga é o menor valor entre `renew_before` e um terço da vida do certificado. Sem o terço, um certificado de 24 h com `renew_before = 1d` seria pedido de novo a cada conferência.
   - Depois de uma falha, o app espera antes de tentar de novo. A espera começa em `check_interval` e dobra a cada falha seguida, até 24 h. Isso protege dos limites de validações falhas da autoridade.
   - A validação e a emissão do certificado esperam até 5 minutos cada.
   - Depois de emitir, a tarefa grava a chave e o certificado e recarrega como no ADR 0063, com as mesmas conferências. Uma recarga que falha é tentada de novo em cada conferência seguinte, até dar certo.
   - O acesso ao disco roda em `spawn_blocking`, fora das threads que atendem o tráfego.
   - A chave do certificado é ECDSA P-384, gerada a cada emissão (não é reaproveitada entre renovações). A chave da conta é ECDSA P-256.
5. **Arquivos privados:**
   - a conta ACME fica em `<acme.dir>/account.json`, presa à URL do diretório. Um arquivo ilegível, ou de outra autoridade, é erro e nunca é sobrescrito, porque isso perderia a conta. Para trocar de autoridade, mova o arquivo, e o proxy cria outra conta;
   - as pastas são criadas com `0700`, e uma pasta que o grupo ou outros podem abrir é recusada;
   - os arquivos são gravados com `0600`, num arquivo temporário novo (`create_new`), com `fsync` e depois `rename`. Um leitor nunca vê um arquivo pela metade.
6. **Uma falha nunca derruba o proxy** (`RORS-PROXY-006` no log):
   - uma emissão que falha mantém o certificado em uso e tenta de novo no próximo intervalo;
   - um app ACME ainda sem certificado sobe sem HTTPS: o handshake dos hosts dele falha, e os demais apps funcionam;
   - arquivos ACME que não servem, como um certificado que não cobre um host acrescentado ao app ou uma queda entre a gravação da chave e a do certificado, também deixam só aquele app sem HTTPS. Recusar o início pararia também a tarefa que os refaz.

   Isso vale só para os arquivos do ACME. Um `tls_cert` informado à mão que não serve continua impedindo o início (ADR 0041), porque ninguém o conserta sozinho.
7. **Cliente HTTP próprio:** o `instant-acme` recebe um cliente sobre o `hyper` e o `rustls` que o proxy já usa. Ele aceita só `https`, com 30 s por requisição e respostas de até 1 MiB, e confia nas raízes do `webpki-roots` ou no `ca_roots`.

## Exemplo real

`proxy.toml` com `acme = true` e o diretório apontando para uma porta fechada:

```text
$ rors-proxy check --config proxy.toml
✔ proxy.toml válido: 1 app(s), HTTP em 127.0.0.1:8091, HTTPS em 127.0.0.1:8444
  loja → 127.0.0.1:3000 (loja.exemplo.com)
$ rors-proxy run --config proxy.toml
 INFO rors_proxy::tls: certificado ACME ainda não emitido app=loja
 INFO rors_proxy::cli: rors-proxy iniciado addr=127.0.0.1:8091 control=…/control.sock apps=1
 INFO rors_proxy::acme: pedindo certificado por ACME app=loja reason="ainda sem certificado"
ERROR rors_proxy::acme: a emissão ACME falhou; o certificado em uso continua e há nova tentativa depois da espera code="RORS-PROXY-006" app=loja error=criar a conta ACME em https://127.0.0.1:1/directory: Connection refused (os error 111) failures=1 retry_in_secs=43200
```

O `failures` e o `retry_in_secs` do log dizem quantas falhas seguidas houve e quando vem a próxima tentativa.

Sem aceitar os termos:

```text
$ rors-proxy check --config proxy.toml
✗ [RORS-PROXY-001] `acme.terms_of_service_agreed` precisa ser `true`: leia os termos de uso da autoridade certificadora antes de pedir certificados
```

## Auditoria

A auditoria de segurança deste incremento (agente `auditor-seguranca`) não achou nada explorável de fora. Os achados foram de disponibilidade, e todos foram corrigidos antes do commit:

- o laço de reemissão com certificados de vida curta;
- a falta de recuo depois de falhas;
- o par de chave e certificado que não era conferido;
- a recarga que não era tentada de novo;
- o I/O bloqueante no runtime;
- a conta ilegível sobrescrita;
- os hosts que nenhuma autoridade pública emite.

## Testes

- `tests/acme.rs` sobe uma autoridade ACME falsa por HTTPS, com uma raiz de teste passada em `ca_roots`. Ela segue a RFC 8555 nas partes que o proxy usa: diretório, nonce, conta, pedido, autorização, desafio, finalização e certificado. A validação busca o desafio no HTTP do próprio proxy, como uma autoridade de verdade faria.
- O primeiro teste confere que o proxy emite o certificado, passa a servi-lo no HTTPS sem reiniciar e grava os arquivos com `0600`. Confere também que o desafio sai da memória ao fim do pedido e que, num novo início, o certificado válido não é pedido de novo.
- O segundo teste faz a autoridade recusar a validação: nada é gravado, e o proxy continua no ar.
- Os testes de integração do proxy cobrem um app ACME sem certificado, com um certificado que não cobre o host e com a chave de outro certificado. Nos três casos, os demais apps continuam no HTTPS.
- Os testes unitários cobrem:
  - a escolha de quem renova, inclusive um certificado de 24 h e um par trocado;
  - o recuo depois de falhas, com uma autoridade numa porta fechada;
  - a recarga tentada de novo depois de falhar;
  - a conta ilegível, que não é sobrescrita;
  - os desafios por host e token e o limite de pendentes;
  - os modos dos arquivos;
  - as configurações recusadas.

Nenhum teste usa a rede externa.

## Dependências

| Crate | Por quê | Observação |
|-------|---------|------------|
| `instant-acme` 0.8 | Cliente ACME (RFC 8555): contas, pedidos, JWS e CSR. Implementar o protocolo e as assinaturas JWS à mão seria criptografia própria | Apache-2.0, sem as features padrão: só `aws-lc-rs` (o mesmo provedor do `rustls` do proxy) e `rcgen`, para gerar a chave e o CSR. O cliente HTTP é o do proxy |
| `x509-parser` 0.18 | Ler o `notAfter` e os nomes do certificado para decidir a renovação | MIT/Apache-2.0, sem as features padrão |
| `webpki-roots` 1 | Raízes públicas para falar com a autoridade, sem depender das raízes do sistema dentro da unidade com `ProtectSystem=strict` | CDLA-Permissive-2.0, já aceita no `deny.toml` |
| `base64` 0.22 (só testes) | A autoridade falsa decodifica o JWS | Já estava no grafo, pelo `sqlx` |

O `cargo deny check` passa. Os avisos de duplicatas sobem de 8 para 11:

- `nom` 7, pelo `x509-parser`, ao lado do 8 do `lettre`;
- `synstructure`, pelas macros do `asn1-rs`;
- `untrusted` 0.7, que o `instant-acme` ativa no `aws-lc-rs`, ao lado do 0.9 do `rustls-webpki`.

Os três ficam só no binário do proxy, que é opcional.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `certbot` ou `lego` ao lado do proxy | Precisam da porta 80, que é do proxy, ou de uma pasta servida por alguém. Continuam possíveis com `tls_cert`, `tls_key` e o `SIGHUP` |
| TLS-ALPN-01 na porta 443 | Exigiria um resolvedor de certificados para o ALPN `acme-tls/1` no handshake. O HTTP-01 usa a porta 80, que o proxy já abre para o redirecionamento |
| DNS-01 | Depende da API de cada provedor de DNS. É o único caminho para curingas, e fica para depois |
| Escrever o cliente ACME | JWS, nonces, estados do pedido e CSR à mão: muito código de protocolo e de criptografia para manter |
| Reaproveitar a chave entre renovações | Uma chave vazada valeria por todas as renovações. Uma chave nova a cada 60 dias limita o estrago |
| Recusar o início com arquivos ACME ruins | A tarefa que os refaz é do próprio proxy: um erro nos arquivos o deixaria fora do ar para sempre |

## Consequências

- **Positivas:**
  - um app novo atrás do proxy ganha HTTPS com `acme = true` e um reinício, sem ferramenta à parte;
  - a renovação acontece sozinha, 30 dias antes do vencimento, sem tirar nenhum app do ar.
- **Negativas e riscos:**
  - depois de uma falha, a próxima tentativa vem só depois da espera: 12 h por padrão, e 24 h a partir da segunda falha. Na primeira emissão, por exemplo com o DNS ainda propagando, um `systemctl restart rors-proxy` tenta de novo na hora. A espera longa protege dos limites de pedidos da Let's Encrypt;
  - os limites da Let's Encrypt valem por conta e por domínio. Para testar, use o diretório de *staging* (`acme.directory = "https://acme-staging-v02.api.letsencrypt.org/directory"`), cujo certificado os navegadores não aceitam;
  - um host acrescentado a um app ACME fica sem HTTPS até a nova emissão, que começa no início do proxy;
  - o certificado novo de um app só entra junto com os de todos os apps (a recarga do ADR 0063 é tudo ou nada). Um `tls_cert` informado à mão e quebrado no disco segura também o certificado ACME novo, até ser consertado, e o log diz qual.
- **Fora deste incremento:** DNS-01 e certificados curinga, renovação guiada pela autoridade (ARI), revogação, métricas de vencimento e uma tentativa mais cedo depois de falhas.
- **Migração e compatibilidade:** nada muda para quem usa `tls_cert` e `tls_key`. Quem já tem a unidade gerada não precisa gerá-la de novo: o `acme.dir` padrão fica dentro do `StateDirectory`.
