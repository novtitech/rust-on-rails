# 0230. Testes de fumaça no `rors deploy onprem`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0033](0033-deploy-onprem.md), [ADR 0039](0039-deploy-sem-janela-pelo-proxy.md), [docs/11 §11.2](../11-deploy.md#112-pipeline-de-release)

## Contexto

O `rors deploy onprem` (ADR 0033) só troca para a release nova depois do `/ready`, que confere o processo, o banco e as migrations. Uma release pode responder `200` no `/ready` e, mesmo assim, quebrar a página principal: um template que falha, uma rota que some, uma configuração que só a action lê. A docs/11 §11.2 planeja os testes de fumaça declarados (`smoke = ["GET /up", "GET /products"]`) na verificação pós-deploy, com volta automática na falha.

## Decisão

1. **`[onprem] smoke = ["GET /caminho", …]`**, em `config/deploy.toml`. Vazio por padrão: sem a lista, o deploy é o mesmo de antes.
2. **Onde rodam:** no próprio host, depois do `/ready` da release nova e na porta dela:
   - um `curl -fsS --max-time 10` por caminho, em ordem;
   - o primeiro que não responde 2xx ou 3xx para o passo `smoke` com `teste de fumaça falhou: GET <caminho>`;
   - com HTTPS, o mesmo `-k` do `/ready`, só no loopback.
3. **Falha é como o `/ready` falhando:**
   - sem o `rors-proxy`, o host volta para a release anterior, e o deploy para antes do host seguinte;
   - com o `rors-proxy` (ADR 0039), os testes rodam antes da troca do upstream, e a release reprovada nunca recebe tráfego.

   A release reprovada não ganha a marca `.rors-ok`, e um `--rollback` nunca a escolhe.
4. **Só na release nova do deploy:** a volta automática e o `--rollback` levam a uma release que já passou nos testes e só esperam o `/ready`. Um teste de fumaça que mudou junto com o código não impede uma volta de emergência.
5. **Só `GET`, e conferido na leitura:** o teste roda em produção e não pode mudar dados.
   - O caminho começa com `/` (e não `//`) e usa só caracteres comuns de URL. Espaço, aspas, `#`, `;` e `$` ficam de fora.
   - Cada caminho tem no máximo 512 bytes, e a lista no máximo 20.
   - Uma entrada inválida é recusada antes de conectar, com o formato esperado.

   No script, a URL ainda vai entre aspas simples.
6. **Fora deste incremento:**
   - outros métodos e corpo;
   - o conteúdo esperado da resposta (o status exato e um texto no corpo chegaram no ADR 0298);
   - a observação do SLO por N minutos;
   - os testes de fumaça nos alvos `k8s` e de nuvem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Rodar os testes da máquina do deploy, pelo domínio público | Passa pelo balanceador e pela release antiga ao mesmo tempo; com o proxy, a nova ainda não recebe tráfego |
| Aceitar `POST` | Um teste que muda dados em produção a cada deploy |
| Rodar também na volta automática | Um teste novo que a release anterior não passa impediria justamente a volta |
| Falha vira aviso | A release quebrada ficaria no ar, que é o que o teste existe para impedir |

## Consequências

- Uma release que quebra uma página declarada não fica no ar: o host volta sozinho, ou, com o proxy, a release nem recebe tráfego.
- Cada teste é uma requisição a mais por host no deploy.
- O script gerado foi conferido num `sh` real contra um servidor HTTP local: saída 0 com todos os caminhos respondendo, e 1, com a mensagem, num `404`. O deploy por SSH foi conferido pelos testes com o remoto simulado.
