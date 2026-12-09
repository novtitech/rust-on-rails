# 0176. Cabeçalho `Forwarded` (RFC 7239) atrás de proxies confiáveis

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0013](0013-limite-de-requisicoes.md), [ADR 0169](0169-client-ip.md), [docs/09 §9.6](../09-seguranca.md)

## Contexto

O limite de requisições e o extrator `ClientIp` descobrem o cliente pelo `X-Forwarded-For` quando a conexão vem de `security.rate_limit.trusted_proxies`. O [ADR 0169](0169-client-ip.md) deixou o cabeçalho padronizado, `Forwarded` (RFC 7239), para depois. Alguns balanceadores e proxies preenchem só o `Forwarded`.

Ler os dois ao mesmo tempo seria uma falha. Um proxy que acrescenta só ao `X-Forwarded-For` repassa o `Forwarded` como o cliente o escreveu, e esse cliente escolheria o próprio IP.

## Decisão

1. **Chave nova `security.rate_limit.forwarded_header`:**
   - aceita `x-forwarded-for` (o padrão, que mantém o comportamento atual) ou `forwarded`;
   - só o cabeçalho escolhido é lido, e o outro é ignorado;
   - não é recarregável.
2. **Leitura do `Forwarded`:**
   - cada elemento, separado por `,` e somando todos os cabeçalhos, é um salto;
   - vale o parâmetro `for=`, com nome sem distinção de maiúsculas, aspas removidas e porta e colchetes do IPv6 aceitos (`for="[2001:db8::1]:443"`);
   - a regra é a mesma do `X-Forwarded-For`: da direita para a esquerda, até o primeiro endereço fora dos proxies confiáveis.
3. **Um salto que não é IP encerra a leitura no último proxy confiável:** um `for=` oculto (`_nome`), `unknown` ou um elemento sem `for=`. A alternativa seria pular o salto, e o cliente poderia escrever à esquerda dele.
4. **No máximo 64 saltos, contados da direita**, nos dois cabeçalhos. Uma cadeia real é curta, e os saltos da direita são os escritos pelos proxies.
5. **O aviso `RORS-SEC-005`** para cabeçalho de proxy vindo de conexão não declarada cobre também o `Forwarded`.

## Alternativas consideradas

- **Preferir o `Forwarded` quando presente:** falharia aberto atrás de um proxy que só conhece o `X-Forwarded-For`.
- **Ler os dois e exigir que concordem:** o cliente forjaria o mesmo valor nos dois, e um proxy que só escreve um deles faria os dois discordarem sempre.

## Consequências

- **Positivas:** o framework funciona atrás de proxies que seguem a RFC 7239, sem confiar no cabeçalho que o proxy não controla.
- **Negativas:** o operador precisa saber qual cabeçalho o proxy escreve; a escolha errada faz valer o IP do proxy, ou seja, falha fechado.
