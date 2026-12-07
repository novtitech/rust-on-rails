# 0027. HTTPS embutido com troca de chaves híbrida X25519MLKEM768 (M4.12)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/09 §9.9](../09-seguranca.md#99-criptografia-pós-quântica-nist), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0003](0003-fundacao-da-camada-de-dados.md)

## Contexto

O MVP pede **TLS híbrido X25519MLKEM768 no servidor embutido** (docs/13 §13.3). O docs/09 escolhe o `aws-lc-rs` como backend criptográfico principal, por ter ML-KEM e ser o provider do `rustls`.

Hoje o servidor fala só HTTP e conta com um proxy na frente para o TLS. Isso basta em muitos deploys, mas não em todos:
- um binário único exposto direto (VPS, rede interna);
- tráfego entre o proxy e a aplicação que também precisa ser cifrado;
- quem quer o TLS pós-quântico sem depender do proxy.

O tráfego gravado hoje pode ser decifrado amanhã ("colha agora, decifre depois"). A troca de chaves é a parte que o computador quântico quebra, e o X25519MLKEM768 a protege sem abrir mão do X25519.

O `rustls` já usado pelo `sqlx` e pelo `lettre` vem com o provider `ring`, que não tem ML-KEM.

## Decisão

1. **Feature `tls` do `rors`** (e do `rors-web`), desligada por padrão.
   - Ela traz o `rustls` com o provider `aws-lc-rs` e o `tokio-rustls`.
   - Quem serve atrás de um proxy com TLS não compila o `aws-lc-sys` (código C, cerca de 15 s a mais no primeiro build).
   - Com `[server.tls]` definido num binário sem a feature, o boot falha (`RORS-TLS-002`): nunca sobe em HTTP achando que é HTTPS.
2. **Configuração `[server.tls]`:**

   | Chave | Padrão | O que faz |
   |-------|--------|-----------|
   | `cert` | vazio | Cadeia PEM, relativa à raiz do projeto ou absoluta |
   | `key` | vazio | Chave privada PEM (PKCS#8, PKCS#1 ou SEC1) |
   | `min_version` | `"1.2"` | `"1.2"` ou `"1.3"`; o TLS 1.3 é sempre preferido. O X25519MLKEM768 só existe no 1.3: quem negocia o 1.2 fica sem proteção pós-quântica |
   | `max_handshakes` | `1024` | Handshakes simultâneos; acima disso, a conexão é fechada |
   | `max_handshakes_per_ip` | `16` | Handshakes simultâneos por origem |
   | `key_exchange` | `"hybrid"` | `hybrid`: X25519MLKEM768 preferido, com X25519, P-256 e P-384 para clientes antigos. `hybrid_only`: só X25519MLKEM768, exige `min_version = "1.3"` |
   | `handshake_timeout` | `"10s"` | De 1 s a 60 s |

   - Com `cert` e `key`, o servidor só aceita HTTPS, na mesma porta. Um dos dois sem o outro é erro de configuração (`RORS-CFG-002`).
   - Os arquivos são lidos no boot, e um certificado ilegível ou uma chave que não é a do certificado impedem a subida (`RORS-TLS-001`). A mensagem cita o caminho da configuração, nunca o conteúdo.
   - A configuração guarda só caminhos. A chave fica fora do git, como os demais segredos.
3. **O `rustls` recebe o provider explicitamente** (`builder_with_provider`). Os dois providers convivem no mesmo binário, e nenhum código depende do provider padrão do processo. O `sqlx` e o `lettre` também passam o deles.
4. **Handshake fora do `accept`, com limites.**
   - Um `Listener` do Axum aceita a conexão TCP e faz o handshake numa tarefa própria, com prazo. Só as conexões prontas chegam ao servidor.
   - No máximo `server.tls.max_handshakes` handshakes ao mesmo tempo (padrão 1024) e `server.tls.max_handshakes_per_ip` por origem (padrão 16; o IPv6 conta por prefixo `/64`).
   - Acima de um dos limites, a conexão nova é fechada na hora. Esperar por uma vaga deixaria a fila do kernel encher, e um único host com conexões mudas tiraria o HTTPS do ar.
   - Atrás de um balanceador TCP (camada 4), todas as conexões chegam do IP dele: aumente o limite por IP.
   - O `ConnectInfo<SocketAddr>` continua valendo, e o limite de requisições vê o IP real.
   - O desligamento gracioso é o mesmo do HTTP.
   - Em Unix, uma chave legível por grupo ou outros gera um aviso no boot (`RORS-TLS-003`).
   - O `clippy.toml` proíbe `ServerConfig::builder()` e `ClientConfig::builder()`, que entrariam em pânico com os dois providers no binário.
5. **ALPN `http/1.1`.** O HTTP/2 fica para quando o `axum` for compilado com ele.
6. **Fora deste incremento:**
   - HTTP/2;
   - recarregar o certificado sem reiniciar (renovação do ACME);
   - ACME embutido;
   - redirecionar HTTP para HTTPS numa segunda porta;
   - mTLS;
   - os perfis `crypto.profile` (`pq`, `cnsa2`, `fips`);
   - TLS pós-quântico de saída (SMTP, banco);
   - o `rors crypto audit`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Só o proxy faz TLS | Continua sendo o caminho recomendado com o `rors deploy`, mas deixa sem opção quem expõe o binário direto e o trecho proxy → aplicação |
| `ring` com ML-KEM de outra crate (`rustls-post-quantum`, RustCrypto) | O `ring` não tem ML-KEM. As implementações em Rust puro ainda não têm auditoria ampla (docs/09), e o `aws-lc-rs` é o backend que o docs/09 escolheu |
| `axum-server` ou `hyper-util` com o próprio laço | Mais uma dependência, ou reescrever o desligamento gracioso. O `Listener` do Axum 0.8 resolve com o `axum::serve` que já é usado |
| Handshake dentro do `accept` | Um cliente lento travaria todas as conexões novas: DoS trivial |
| TLS ligado por padrão com certificado autoassinado | Navegadores recusam, e um certificado gerado no boot esconde que falta o de verdade |
| Feature `tls` ligada por padrão | Todo projeto compilaria o `aws-lc-sys`, inclusive os que ficam atrás de um proxy |

## Consequências

- **Positivas:**
  - HTTPS pós-quântico no binário único, sem proxy: o `openssl s_client -groups X25519MLKEM768` negocia `X25519MLKEM768` em TLS 1.3;
  - clientes antigos continuam funcionando com X25519 ou curvas NIST;
  - falhas de certificado aparecem no boot, não na primeira conexão.
- **Negativas e riscos:**
  - novas dependências com a feature: `rustls` com `aws-lc-rs` e `aws-lc-sys`, que é código C compilado pelo `cc`, sem precisar de cmake. As licenças (ISC, Apache-2.0, MIT, BSD-3-Clause) já estão no `deny.toml`;
  - nos testes, o `rcgen` gera certificados efêmeros. Nenhuma chave entra no repositório;
  - renovar o certificado exige reiniciar o processo;
  - o `ServerSection` ganhou o campo `tls`. Quem o montava com a sintaxe de struct literal precisa de `..Default::default()`.
- **Migração e compatibilidade:**
  - sem `[server.tls]`, nada muda;
  - para ligar, use `rors = { version = "…", features = ["tls"] }` e defina `server.tls.cert` e `server.tls.key`, por exemplo com `RORS__SERVER__TLS__CERT` e `RORS__SERVER__TLS__KEY` em produção.
