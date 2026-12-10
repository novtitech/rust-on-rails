# 0205. Baggage (W3C) no `TraceContext`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0183](0183-traceparent.md), [ADR 0203](0203-tracestate.md), [docs/10](../10-observabilidade.md)

## Contexto

A docs/10 prevê a propagação do W3C Trace Context **e do Baggage**. O Baggage é o cabeçalho `baggage`: pares `chave=valor` com propriedades opcionais (`chave=valor;prop;outra=1`), que um sistema acrescenta e os seguintes leem, como o inquilino, a região ou a variante de um experimento. O `TraceContext` já repassa o `traceparent` (ADR 0183) e o `tracestate` (ADR 0203). O `baggage`, que é outra especificação, ainda era descartado.

O cabeçalho vem do cliente, pode ter até 8192 bytes e costuma levar identificadores.

## Decisão

1. **`trace.baggage() -> Option<&str>`** dá o `baggage` recebido, para a action repassá-lo na chamada de saída. Os valores continuam em percent-encoding, como chegaram.
2. **Independe do `traceparent`:** as especificações são separadas, e um `baggage` sem `traceparent` vale. Ele segue o `web.traceparent`: com `false`, é ignorado como os cabeçalhos do trace. Não há configuração nova.
3. **Normalização:** os cabeçalhos repetidos formam uma lista só, na ordem de chegada. Os espaços em volta de `=`, `;` e `,` e os membros vazios saem.
4. **Validação pela gramática da especificação**, com o cabeçalho inteiro descartado em qualquer falha:
   - a chave de cada par é um `token` (RFC 9110);
   - o valor só tem `baggage-octet` (ASCII visível sem `"`, `,`, `;` e `\`);
   - uma propriedade é `chave` ou `chave=valor`.
5. **Limites da especificação:** até 64 membros e 8192 bytes depois de normalizado. Acima disso, o cabeçalho é descartado inteiro.
6. **Fora dos logs:** o `baggage` não entra no span da requisição. Ele é dado do cliente e pode levar identificadores pessoais.

## Alternativas consideradas

- **Decodificar os valores e dar um mapa (`trace.baggage_get("tenant")`):** é útil para ler, mas a regra de propagação é repassar sem mudança, e decodificar e recodificar arrisca alterar o que outro sistema gravou. Fica para quando uma action precisar ler o baggage.
- **Exigir um `traceparent` válido:** juntaria duas especificações independentes e perderia o baggage de clientes que não fazem trace.
- **Uma chave própria (`web.baggage`):** daria controle fino, mas o `baggage` só é repassado quando a action o pede explicitamente. Desligar o `web.traceparent` já o ignora por inteiro.

## Consequências

- Uma chamada de saída leva adiante o contexto de negócio que os sistemas anteriores gravaram.
- Como o conteúdo é do cliente, a documentação do método avisa: não serve para autorização, e repassá-lo a terceiros exige saber o que ele leva.
- Os spans OpenTelemetry continuam planejados.
