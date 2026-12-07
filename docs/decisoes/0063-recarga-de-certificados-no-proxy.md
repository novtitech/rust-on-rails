# 0063. Recarga dos certificados do `rors-proxy` sem reiniciar

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0041](0041-https-no-proxy.md), [ADR 0040](0040-unidade-systemd-do-proxy.md), [docs/11](../11-deploy.md)

## Contexto

O ADR 0041 trouxe o HTTPS no `rors-proxy`, mas deixou a troca de certificado para um reinício. Isso tem dois problemas:

- num reinício, as conexões em andamento são drenadas, e as novas esperam o proxy subir de novo. Todo app atrás do proxy fica fora do ar por alguns segundos a cada renovação. Com certificados de 90 dias e vários apps, as renovações acontecem várias vezes por mês;
- o ACME, planejado no docs/11, precisa trocar o certificado de um app em execução. Uma recarga sem reinício vem antes dele.

Ferramentas de renovação que já existem, como o `certbot` e o `lego`, gravam os arquivos e chamam um comando de recarga.

## Decisão

1. **`SIGHUP` recarrega os certificados.** O proxy relê o `tls_cert` e o `tls_key` de cada app, dos mesmos caminhos do `proxy.toml`, e troca todos de uma vez.
   - A configuração não é relida: hosts, apps e portas só mudam com um reinício.
   - As conexões abertas continuam com o certificado do handshake, e as novas recebem o recarregado.
2. **Mesmas conferências do início** (`RORS-PROXY-001`): certificado e chave legíveis, chave do certificado, todos os hosts cobertos e chave fechada para outros usuários e para o grupo do socket de controle.
   - Com qualquer erro, nenhum certificado muda: o proxy continua com os que estavam em uso e registra o erro no log, com o app e o arquivo.
   - Um arquivo pela metade, gravado durante a renovação, não derruba o proxy.
3. **Unidade systemd:** `ExecReload=/bin/kill -HUP $MAINPID`. `systemctl reload rors-proxy` recarrega, e um gancho de renovação (`certbot --deploy-hook "systemctl reload rors-proxy"`) basta.
   - O tratador do `SIGHUP` é registrado antes de ler a configuração, e também sem `server.https`, quando só registra que não há o que recarregar. Sem tratador, a ação padrão do `SIGHUP` encerra o processo, e o `Restart=on-failure` do systemd conta esse encerramento como saída limpa: um `systemctl reload` derrubaria o proxy sem volta. A auditoria de segurança deste incremento achou esse caminho, e um teste com o binário de verdade o cobre.
4. **Só por sinal, não pelo socket de controle.** O socket é do grupo do deploy (ADR 0039), e os certificados são de quem administra o host. O sinal exige ser o usuário do proxy ou o root.
5. **API:** `Proxy::cert_reloader()` devolve um `CertReloader` (com `reload()`) quando há `server.https`. Os testes e o `main` usam a mesma recarga.

## Exemplo real

```text
INFO rors_proxy::cli: rors-proxy iniciado addr=127.0.0.1:40521 control=…/control.sock apps=1
INFO rors_proxy::cli: certificados recarregados
ERROR rors_proxy::cli: recarga recusada; os certificados em uso continuam error=[RORS-PROXY-001] HTTPS: app `loja`: não foi possível ler a chave PEM de …/loja.key
INFO rors_proxy::cli: rors-proxy encerrado
```

## Testes

Um teste roda o binário sem HTTPS, manda `SIGHUP` e confere que o processo continua no ar. O teste de integração confere três coisas. Antes da recarga, um certificado novo nos arquivos não é servido. Depois da recarga, um cliente que confia só no certificado novo conecta, e o que confia só no antigo não. Uma chave trocada é recusada na recarga, e o proxy continua servindo o certificado em uso. Os clientes do teste desligam a retomada de sessão TLS, para cada conexão validar o certificado servido naquele momento.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| Vigiar os arquivos (inotify) | Recarregaria no meio da gravação de um arquivo, e a troca do certificado e da chave nunca é atômica entre dois arquivos. O sinal vem depois de a ferramenta terminar |
| Comando `reload` no socket de controle | O socket é do grupo do deploy. Os certificados são de quem administra o host |
| Recarregar também o `proxy.toml` | Hosts e apps novos mexem com os limites, o estado e os sockets. É uma mudança maior, e um reinício drena as conexões corretamente |
| Recarregar só os apps que mudaram | Exigiria comparar arquivos. Reler todos é barato e mantém uma regra só: tudo ou nada |

## Consequências

- **Positivas:**
  - renovar um certificado deixa de tirar os apps do ar;
  - o ACME passa a só gravar os arquivos e recarregar (assim fez o [ADR 0064](0064-acme-no-proxy.md)).
- **Negativas e riscos:**
  - uma sessão TLS retomada do cache do proxy continua com a identidade do handshake original, como nos demais servidores TLS. Uma chave comprometida pede reinício, que esvazia o cache de sessões da memória;
  - uma recarga recusada só aparece no log. O `systemctl reload` não falha, porque o sinal foi entregue.
- **Fora deste incremento:** ACME (chegou no [ADR 0064](0064-acme-no-proxy.md)), recarga do `proxy.toml` e um aviso de certificado perto de vencer.
- **Migração e compatibilidade:** quem já gerou a unidade com `rors-proxy unit` precisa gerá-la de novo para ter o `ExecReload`, ou mandar `kill -HUP` ao processo.
