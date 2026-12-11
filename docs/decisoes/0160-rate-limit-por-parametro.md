# ADR 0160: chave `query:<nome>` no limite de requisições

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti

## Contexto

A docs/09 deixava planejadas as chaves do limite de requisições "por usuário, tenant e parâmetro". As chaves existentes são `ip`, `path`, `header:<nome>` (ADR 0013) e `token` (ADR 0151). Ações como reenviar um código para um e-mail ou consultar um documento precisam de uma cota por valor do parâmetro: de vários IPs, o mesmo e-mail não pode receber cem códigos por minuto.

## Decisão

- **`query:<nome>`** em `key`: a parte da chave são os valores do parâmetro `nome` da query string.
- **Decodificados:** pela mesma regra de formulário que o extrator `Query` usa (`%40` e `+`). Assim, codificar o mesmo valor de outro jeito não abre uma cota nova.
- **Todos os valores:** com o parâmetro repetido, todos entram na chave, na ordem. Uma aplicação que lê o último valor não deixa o primeiro variar livremente.
- **Só como hash:** SHA-256 truncado, como no `token`. Os valores costumam ser dados pessoais (e-mail, documento), e a tabela do limitador não os guarda.
- **Ausente:** sem o parâmetro, a parte vale `-`, como no `header:`. Omitir o parâmetro não escapa da regra.
- **Nome conferido no boot:** letras, dígitos e `_-.[]`, até 64 caracteres; outro nome dá `RORS-SEC-004`.

## Alternativas consideradas

- **Parâmetros do corpo (JSON ou formulário):** o limitador roda antes da leitura do corpo, e lê-lo ali exigiria guardá-lo para a action, com o limite de tamanho valendo duas vezes. Fica para o limite dentro da action.
- **Chave por usuário da sessão:** precisa da sessão carregada antes do limitador. Continua planejada, com a de tenant.
- **Valor em texto puro, como no `header:` comum:** deixaria e-mails na memória do processo e em qualquer diagnóstico da tabela.

## Consequências

- Cotas por e-mail, documento ou código ficam na configuração, sem código na action.
- O valor vem do cliente: trocar de valor a cada requisição gera chaves novas. Por isso a regra deve ficar ao lado de uma por IP, nunca no lugar dela, como a `token`.
- Sem chave de configuração nova: uma opção a mais em `key`, descrita em `KEY_DOCS`.
