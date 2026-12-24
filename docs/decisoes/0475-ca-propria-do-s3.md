# 0475. CA própria no S3 (`storage.s3.ca_file`)

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0443](0443-servico-s3.md), [ADR 0468](0468-s3-http-na-rede-interna.md), [ADR 0474](0474-seaweedfs-no-compose-do-coolify.md), [docs/03](../03-arquitetura-interna.md)

## Contexto

O cliente S3 do `rors-storage` (ADR 0443) confia só nas raízes públicas embutidas (`webpki-roots`). Um S3 na rede interna com `https://` costuma ter um certificado de uma CA própria: a CA da empresa, a de um cluster ou uma gerada para o servidor. O handshake falha com esse certificado.

Até aqui, a saída era o `http://` na rede interna com `allow_insecure_http` (ADR 0468), sem criptografia entre o app e o bucket. O ADR 0468 deixou a CA própria para depois.

## Decisão

1. **`storage.s3.ca_file`:** um arquivo PEM com uma ou mais CAs, relativo à raiz do projeto, como o `[server.tls]`. Vazio (padrão), nada muda: valem as raízes públicas.
2. **Substitui as raízes públicas.** Com o arquivo, o cliente confia só nas CAs dele. Um app tem um endpoint só, e somar as raízes públicas às CAs do arquivo só aumentaria em quem o cliente confia, sem servir para nada.
3. **Conferido no boot.** As recusas têm `RORS-STOR-001`, e a mensagem cita o caminho configurado, nunca o conteúdo do arquivo:
   - arquivo ilegível;
   - PEM sem certificado;
   - certificado que não serve como CA;
   - a chave com um `endpoint` `http://`, em que não há certificado para conferir, e a chave esquecida seria uma falsa garantia.
4. **Um cliente TLS por serviço.** O `S3` guarda o próprio conector, montado no boot. Sem `ca_file`, ele usa o das raízes públicas, montado uma vez para o processo, como antes.

### Testes

- **De ponta a ponta:** um terminador TLS em `localhost` fica na frente do bucket falso, com o certificado assinado por uma CA criada no teste:
  - com `ca_file`, gravar e ler passam pelo TLS até o bucket;
  - sem ele, a leitura falha antes de chegar ao bucket;
  - os quatro erros de boot têm a mensagem esperada.
- **Unitário:** as raízes montadas com um arquivo de duas CAs são exatamente essas duas, sem as públicas.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Somar as CAs do arquivo às raízes públicas | Mais emissores aceitos para o único endpoint do app, sem ganho. Um certificado público para o mesmo nome passaria a valer |
| Ler as raízes do sistema (`rustls-native-certs`) | Dependência nova, e a imagem `distroless` do projeto não tem `update-ca-certificates` para acrescentar uma CA às do sistema. O arquivo explícito diz no repositório em quem o app confia |
| `allow_insecure_tls` que desliga a verificação | Aceitaria qualquer certificado, inclusive o de quem estiver no meio do caminho. O `ca_file` dá a mesma conveniência sem abrir mão da verificação |
| Variável `SSL_CERT_FILE` | Convenção do OpenSSL, que o `rustls` não lê, e valeria para tudo no processo, não só para o S3 |

## Consequências

- **Positivas:**
  - um S3 interno com `https://` e uma CA própria funciona sem desligar a verificação, e sem o `http://` do ADR 0468;
  - o arquivo explícito diz no repositório em quem o app confia para os arquivos.
- **Negativas e riscos:**
  - trocar a CA do servidor exige trocar o arquivo e reiniciar o app, porque o conector é montado no boot;
  - com o arquivo, um endpoint com certificado público deixa de funcionar. É a consequência de substituir as raízes, e a mensagem do handshake recusado aparece no primeiro acesso.
- **Fora deste incremento:**
  - `mailer.smtp.ca_file`, a mesma ideia no SMTP (chegou no [ADR 0476](0476-ca-propria-do-smtp.md));
  - recarregar o arquivo sem reiniciar;
  - certificado do cliente (mTLS).
- **Migração e compatibilidade:** chave nova, vazia por padrão. Nada muda para quem não a define.
