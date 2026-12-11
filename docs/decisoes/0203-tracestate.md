# 0203. `tracestate` (W3C) no `TraceContext`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0183](0183-traceparent.md), [docs/10](../10-observabilidade.md), [docs/08](../08-sistema-web.md)

## Contexto

O `TraceContext` (ADR 0183) continua o trace recebido nas chamadas de saída, mas só pelo `traceparent`. A W3C Trace Context define também o `tracestate`: uma lista de pares `chave=valor` em que cada sistema do caminho guarda o próprio estado (amostragem, ids do fornecedor de observabilidade). A especificação manda propagar o `tracestate` recebido junto com o `traceparent`. Sem isso, o sistema seguinte perde o estado que os anteriores gravaram. A docs/10 registrava o `tracestate` como planejado.

O cabeçalho vem do cliente: é entrada não confiável, sem limite de tamanho próprio.

## Decisão

1. **`trace.tracestate() -> Option<&str>`** dá o `tracestate` recebido, para a action repassá-lo sem mudança na chamada de saída, ao lado de `trace.traceparent()`.
2. **Só com um `traceparent` válido** (e `web.traceparent` ligado). Num trace aberto aqui, o estado não tem a que se referir, e o resultado é `None`, como manda a especificação.
3. **Normalização:** os cabeçalhos repetidos formam uma lista só, na ordem de chegada. Os espaços em volta de cada membro e os membros vazios saem.
4. **Validação pela gramática da especificação**, com o cabeçalho inteiro descartado em qualquer falha (a especificação permite descartar um `tracestate` inválido). O que é validado:
   - a chave é `simple-key` ou `tenant-id@system-id`, em minúsculas e nos tamanhos da especificação;
   - o valor tem até 256 caracteres ASCII visíveis ou espaços, sem `,` e `=`;
   - não pode haver chave repetida.
5. **Limites:** até 32 membros (o limite da especificação) e 512 bytes depois de normalizado (o mínimo que a especificação manda propagar). Acima disso, o cabeçalho é descartado inteiro, e nada é cortado no meio. A memória por requisição fica limitada.
6. **Sem configuração nova:** o `tracestate` segue o `web.traceparent`. O RoRs não acrescenta um membro próprio, porque não tem estado de fornecedor a guardar.

## Alternativas consideradas

- **Cortar o excedente** (a especificação sugere tirar primeiro os membros com mais de 128 caracteres): preservaria parte do estado, mas mudaria a lista de outros sistemas de forma que eles não esperam. Descartar inteiro é previsível, e cabeçalhos desse tamanho são raros.
- **Repassar o cabeçalho cru, sem validar:** a action propagaria a qualquer serviço um conteúdo arbitrário vindo do cliente, inclusive com quebras que um cliente HTTP de saída recusaria.
- **Pôr o `tracestate` no span de log:** o estado é de outros sistemas e pode conter identificadores; os logs continuam com o `trace_id` apenas.

## Consequências

- Uma chamada de saída pode continuar o trace por inteiro, sem perder o estado dos sistemas anteriores.
- Um cliente que manda um `tracestate` grande ou malformado perde só o próprio estado, sem erro na requisição.
- O Baggage e os spans OpenTelemetry continuam planejados.
