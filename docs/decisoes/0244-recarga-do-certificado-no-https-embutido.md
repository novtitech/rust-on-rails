# 0244. Recarga do certificado no HTTPS embutido

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0027](0027-https-hibrido.md), [ADR 0063](0063-recarga-de-certificados-no-proxy.md), [docs/09 §9.9](../09-seguranca.md)

## Contexto

O HTTPS embutido (ADR 0027, `[server.tls]`) lê o certificado e a chave só no boot. Renovar um certificado, o que acontece a cada 90 dias com o Let's Encrypt, exige reiniciar a aplicação, e o reinício derruba as conexões abertas. A docs/09 lista a troca do certificado sem reiniciar como planejada.

O `rors-proxy` já resolve o mesmo problema com `SIGHUP` (ADR 0063): relê os arquivos com as conferências do início e, com erro, mantém o certificado em uso.

## Decisão

1. **`SIGHUP` relê o certificado e a chave** dos mesmos caminhos de `server.tls.cert` e `server.tls.key`, em Unix, enquanto o servidor HTTPS está no ar.
   - As conferências são as do boot: cadeia PEM não vazia, chave suportada e do certificado.
   - O par novo vale para as conexões novas; as abertas continuam com o certificado do handshake delas.
2. **Uma recarga com erro não muda nada.** O certificado em uso continua, e o log `rors.tls` registra `RORS-TLS-004` com o motivo, sem o conteúdo dos arquivos. Uma recarga certa registra `certificado TLS recarregado`.
3. **O tratador só existe com HTTPS.** Sem `[server.tls]`, o `SIGHUP` mantém a ação padrão do sistema (encerrar o processo), como antes. O tratador é instalado quando o listener HTTPS sobe.
4. **Os caminhos não mudam na recarga:** trocar `server.tls.cert` ou `server.tls.key` para outro arquivo continua exigindo reiniciar. Os demais parâmetros de `[server.tls]` (grupos, versão mínima e limites) também.
5. **Fora deste incremento:**
   - observar os arquivos (útil quando o cert-manager atualiza um Secret montado no Kubernetes);
   - o `ExecReload` nas unidades systemd geradas (o app costuma ficar atrás do `rors-proxy`, que já recarrega);
   - o Windows, que não tem `SIGHUP`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Observar os arquivos e recarregar sozinho | Pegaria o certificado no meio da escrita (o novo certificado com a chave antiga) e precisaria de uma janela de espera; o sinal deixa a pessoa decidir quando o par está completo |
| Reler os arquivos a cada handshake | Custo de disco e de parse em toda conexão, e o mesmo problema da escrita pela metade |
| Recarregar também os caminhos e os parâmetros da configuração | A configuração é carregada no boot e validada inteira; trocar só uma parte dela em tempo de execução abriria estados que o boot não confere |

## Consequências

- **Positivas:**
  - renovar o certificado não derruba conexões: grava os arquivos e envia o `SIGHUP` (`systemctl kill --signal=HUP <unidade>` ou `kill -HUP <pid>`);
  - o comportamento é o mesmo do `rors-proxy`.
- **Negativas:**
  - no Kubernetes, sem um sinal, a renovação ainda pede um novo rollout;
  - com HTTPS, o `SIGHUP` deixa de encerrar a aplicação.
- **Verificação:**
  - testes do listener HTTPS com certificados gerados: a recarga troca o certificado das conexões novas; uma chave de outro certificado ou uma cadeia vazia são recusadas com `RORS-TLS-004`, sem o conteúdo da chave na mensagem, e o certificado em uso continua; um `SIGHUP` real ao processo dos testes troca o certificado;
  - os testes falham sem a troca, sem o tratador do sinal (o `SIGHUP` encerra o processo dos testes), com outro código e sem conferir a chave;
  - o `examples/hello` com `[server.tls]` serviu `CN=localhost-a`, continuou com ele depois de os arquivos mudarem, passou a `CN=localhost-b` depois do `kill -HUP`, e com uma chave errada recusou a recarga com `RORS-TLS-004` no log e seguiu no ar com `CN=localhost-b`.
