# 0476. CA própria no SMTP (`mailer.smtp.ca_file`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0469](0469-smtp-sem-tls-na-rede-interna.md), [ADR 0475](0475-ca-propria-do-s3.md)

## Contexto

O mailer usa o `lettre` com `rustls` e confia nas raízes públicas embutidas. Um servidor SMTP interno costuma ter o certificado de uma CA própria: o relay da empresa, o Postfix de um cluster ou um servidor com certificado gerado para ele. O `starttls` e o `tls` falham no handshake com esse certificado.

Até aqui, a saída era o SMTP sem TLS na rede interna com `allow_insecure_plaintext` (ADR 0469). Ele só aceita um servidor sem autenticação, e o tráfego vai aberto. O ADR 0469 deixou a CA própria para depois. O ADR 0475 resolveu o mesmo problema no S3.

## Decisão

1. **`mailer.smtp.ca_file`:** um arquivo PEM com uma ou mais CAs, relativo à raiz do projeto, como no `storage.s3.ca_file` (ADR 0475). Vazio (padrão), nada muda.
2. **Substitui as raízes públicas.** Com o arquivo, o mailer monta o TLS com `CertificateStore::None` mais as CAs do arquivo, e confia só nelas.
3. **Vale para os dois modos.** As regras do `starttls` (`Tls::Required`, sem cair para texto aberto) e do `tls` (`Tls::Wrapper`, TLS desde a conexão) não mudam: só as raízes mudam.
4. **Conferido no boot.** As recusas têm o código de configuração do mailer, e a mensagem cita o caminho configurado, nunca o conteúdo do arquivo:
   - arquivo ilegível;
   - PEM sem certificado válido;
   - certificado que não serve como CA;
   - a chave com `tls = "none"`.

### Testes

- Um servidor SMTP falso com TLS desde a conexão em `localhost`, com o certificado de uma CA criada no teste. Com `ca_file`, o e-mail sai com `AUTH` e `MAIL FROM`. Sem ele, a entrega falha com `RORS-MAIL-003`, e o servidor não recebe nada: nem a senha nem os endereços saem antes do handshake.
- Os quatro erros de boot têm a mensagem esperada.
- **Lacuna:** o teste não confere que as raízes públicas saem quando há `ca_file`. Um teste assim precisaria de um servidor com certificado público, e o `lettre` não expõe as raízes de um `TlsParameters`. A troca de `CertificateStore::None` por `Default` passaria nos testes. A linha fica comentada no código e registrada aqui.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Somar as CAs do arquivo às raízes públicas (`CertificateStore::Default` mais as do arquivo) | Mais emissores aceitos para o único servidor do mailer, sem ganho, como no ADR 0475 |
| `accept_invalid_certs` do `lettre` | Aceita qualquer certificado, inclusive o de quem estiver no meio do caminho. Entregaria a senha do SMTP a ele |
| Ler as raízes do sistema (feature `rustls-native-certs` do `lettre`) | Valeria para todo servidor, e a imagem `distroless` do projeto não tem `update-ca-certificates` para acrescentar uma CA às do sistema |

## Consequências

- **Positivas:**
  - um SMTP interno com uma CA própria funciona com TLS e autenticação, sem o texto aberto do ADR 0469;
  - o S3 e o SMTP têm a mesma chave, com o mesmo comportamento.
- **Negativas e riscos:**
  - trocar a CA do servidor exige trocar o arquivo e reiniciar o app;
  - a lacuna de teste descrita acima.
- **Fora deste incremento:**
  - certificado do cliente (mTLS) no SMTP;
  - recarregar o arquivo sem reiniciar.
- **Migração e compatibilidade:** chave nova, vazia por padrão. Nada muda para quem não a define.
