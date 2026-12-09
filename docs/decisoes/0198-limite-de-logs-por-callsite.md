# 0198. Limite de eventos de log por callsite

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0136](0136-log-de-auditoria.md), [ADR 0152](0152-logs-tail.md), [ADR 0197](0197-redacao-dos-campos-dos-logs.md), [docs/10](../10-observabilidade.md)

## Contexto

Um erro dentro de um laço, ou uma dependência fora do ar chamada a cada requisição, gera milhares de linhas iguais por segundo: uma tempestade de logs. Ela enche o disco e o coletor, encarece a ingestão, esconde as outras linhas e, como a escrita no terminal é serializada, deixa o próprio app mais lento. A docs/10 prevê um limite de taxa por callsite.

## Decisão

1. **`log.callsite_limit`** (padrão `200`; `0` desliga; no máximo `1000000`) é o máximo de eventos por segundo de cada callsite, isto é, de cada `tracing::info!(..)`, `warn!(..)` etc. do código.
2. **Uma camada por fora de todas** aplica o limite no `event_enabled`. O evento recusado é descartado antes de ser formatado, e não chega ao terminal nem ao buffer do painel e do `logs_tail`.
3. **Um contador por callsite**, numa janela de um segundo, num mapa indexado pelo callsite:
   - uma fonte em laço não cala as outras;
   - um contador compartilhado por hash poderia calar uma linha importante que colidisse com a barulhenta.

   O mapa cresce só com os callsites que emitem, que são finitos e conhecidos na compilação. O caminho comum é uma leitura no `RwLock` e uma operação atômica.
4. **O alvo `rors.audit` nunca é descartado:** o log de auditoria precisa ser completo.
5. **O resumo:** uma thread acorda a cada segundo e, se algo foi descartado, emite um `warn` no alvo `rors.log` com o total (`suppressed`), quantos callsites descartaram (`callsites`) e os cinco que mais descartaram, com alvo, arquivo e linha (`top`).
   - O resumo sai de uma thread porque o `tracing` ignora um evento emitido durante o despacho de outro.
   - O próprio resumo é um callsite sujeito ao limite, e sai no máximo uma vez por segundo.
6. **Um limite por processo**, fixado pelo primeiro boot, como o subscriber. O `init_tracing` público usa o padrão; o servidor, o worker e o agendador usam a configuração.

## Alternativas consideradas

- **Amostragem (1 de cada N):** mantém uma parte de toda fonte, mas não limita o volume de uma tempestade. A amostragem do `debug` em produção continua planejada.
- **Limite global, para todos os callsites:** uma fonte barulhenta consumiria a cota de todas.
- **Contadores num vetor fixo, por hash do callsite:** sem lock, mas com colisões que calariam linhas de outras fontes.
- **Resumir no próximo evento aceito do callsite:** o `tracing` não permite acrescentar campos a um evento, e a linha extra emitida no despacho seria ignorada.

## Consequências

- Uma tempestade custa no máximo `callsite_limit` linhas por segundo por fonte, mais um aviso por segundo dizendo o que foi descartado e de onde.
- Um callsite que legitimamente emite mais de 200 eventos por segundo (um log por item num lote grande) perde linhas; a saída é subir o limite, desligá-lo ou registrar o lote de forma agregada.
- O limite não depende do nível: um `error!` em laço também é limitado, e o resumo diz que houve descarte.
