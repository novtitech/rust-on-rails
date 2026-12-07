# 0041. HTTPS no `rors-proxy`: certificado por app pelo SNI e troca de chaves híbrida (M6.14)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo), [ADR 0027](0027-https-hibrido.md), [ADR 0038](0038-rors-proxy.md), [ADR 0040](0040-unidade-systemd-do-proxy.md)

## Contexto

O `rors-proxy` (ADR 0038) só falava HTTP. O ADR desaconselha um balanceador na frente dele, porque o proxy descarta o `X-Forwarded-For` de quem o chama, e sem TLS ele só servia para rede interna. O servidor embutido do app já tem HTTPS com X25519MLKEM768 (ADR 0027), mas atrás do proxy quem fala com o cliente é o proxy. Como ele atende vários apps, precisa de um certificado por app.

## Decisão

1. **Configuração:**

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `server.https` | vazio (sem TLS) | Endereço HTTPS (`0.0.0.0:443`) |
   | `server.redirect_http` | `true` | Com HTTPS, o HTTP responde `308` para o mesmo caminho em `https://`, só para hosts conhecidos |
   | `server.key_exchange` | `hybrid` | `hybrid` prefere X25519MLKEM768 e aceita X25519, P-256 e P-384; `hybrid_only` aceita só o X25519MLKEM768 |
   | `server.min_tls` | `1.2` | `1.2` ou `1.3` |
   | `server.handshake_timeout` | `10s` | Prazo do handshake (de 1 s a 60 s) |
   | `[[apps]] tls_cert`, `tls_key` | — | Cadeia PEM e chave do app, em caminhos absolutos. Com `server.https`, todo app precisa dos dois |

2. **Certificados validados no início:** cada certificado precisa cobrir todos os `hosts` do app, e a chave precisa ser a do certificado. Senão o proxy não sobe, e `rors-proxy check`, que a unidade systemd roda antes de subir, aponta o app e o arquivo (`RORS-PROXY-001`). A chave também não pode ser lida por outros usuários nem pelo grupo da pasta do socket de controle: o usuário do deploy está nesse grupo (ADR 0039), e a chave SSH do deploy de um app valeria as chaves privadas de todos os apps do proxy. As chaves ficam num grupo só do proxy, `rors-proxy-tls` (`root:rors-proxy-tls`, `0640`), que a unidade dá ao processo por `SupplementaryGroups` (ADR 0040), ou em `0600`. A regra veio da auditoria de segurança deste incremento.
3. **SNI e `Host`:**
   - o certificado é escolhido pelo SNI. Uma conexão sem SNI, ou com um nome que nenhum app tem, falha no handshake;
   - uma requisição cujo `Host` é de outro app que não o do SNI recebe `421 Misdirected Request` (*domain fronting*: o certificado de um app não serve para chegar a outro);
   - por HTTPS, o proxy escreve `X-Forwarded-Proto: https`.
4. **Limites:** o handshake acontece na tarefa da conexão, com `handshake_timeout`, e conta nos limites de conexões totais e por IP do ADR 0038. Um cliente que nunca manda o ClientHello não segura o `accept` e cai no prazo (teste de integração).
5. **Fora deste incremento:**
   - ACME (Let's Encrypt), com renovação automática (chegou no [ADR 0064](0064-acme-no-proxy.md));
   - recarregar certificados sem reiniciar (chegou no [ADR 0063](0063-recarga-de-certificados-no-proxy.md));
   - HTTP/2, WebSocket e certificados por cliente (mTLS).

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Um certificado só para o proxy (SAN com todos os hosts) | Mistura apps de donos diferentes num certificado, e cada app novo obriga a reemitir. Por app, cada um tem o seu e o SNI escolhe |
| TLS só no app (passthrough pelo proxy) | O proxy deixaria de ver o `Host` e o caminho, e o roteamento e o `X-Forwarded-For` acabariam |
| HTTPS opcional por app, com HTTP para os demais | Um app esquecido sem certificado ficaria em texto puro sem ninguém notar. Com `server.https`, todos têm certificado ou o proxy não sobe |
| Seguir para o app quando o SNI e o `Host` divergem | O certificado validado pelo cliente seria o de outro app, e políticas por host (CDN, WAF) seriam contornadas |

## Consequências

- **Positivas:**
  - o proxy pode ficar exposto à internet, com troca de chaves pós-quântica e um certificado por app;
  - quem usa o proxy deixa de precisar de TLS em cada app.
- **Negativas e riscos:**
  - trocar um certificado exigia reiniciar o proxy até a recarga do [ADR 0063](0063-recarga-de-certificados-no-proxy.md). As conexões em andamento são drenadas, mas novas conexões esperam o reinício;
  - a renovação é manual até o ACME ([ADR 0064](0064-acme-no-proxy.md)).
- **Migração e compatibilidade:** sem `server.https`, nada muda. `ProxyConfig` ganhou `https`, e `App` ganhou `tls`.
