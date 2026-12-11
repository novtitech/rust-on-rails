# 0200. Amostragem dos eventos `debug` e `trace`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0198](0198-limite-de-logs-por-callsite.md), [docs/10](../10-observabilidade.md)

## Contexto

Para investigar um problema em produção, liga-se o `debug` de um módulo (`log.level = "info,catalog=debug"`). Num serviço com tráfego, o `debug` gera muitas vezes o volume do `info`: o custo de ingestão sobe e as linhas úteis se perdem. O limite por callsite (ADR 0198) só corta picos acima de um teto por segundo. A docs/10 prevê o `debug` amostrado em produção.

## Decisão

1. **`log.debug_sample = N`** (de 1 a 1000000; padrão `1`, que grava todos): de cada callsite, só 1 de cada N eventos `debug` e `trace` é gravado, o 1º, o N+1º, o 2N+1º e assim por diante.
2. **Determinística, por callsite:** um contador por callsite em vez de um sorteio. Toda linha aparece pelo menos uma vez, a proporção é exata, e o teste não depende de sorte.
3. **Só o que é detalhe:** `info` e acima passam todos, e o alvo `rors.audit` também.
4. **Antes do limite:** a amostra vem antes do `log.callsite_limit`, então um `debug` amostrado não gasta a cota. A amostra é esperada e não entra no resumo de descartes do `rors.log`.
5. **Produção:** o `config/production.toml` gerado pelo `rors new` usa `debug_sample = 10`. O padrão do framework continua `1`, para o `debug` de desenvolvimento e dos testes sair inteiro.
6. **Mesmo lugar do limite:** a camada do ADR 0198 aplica as duas regras, no `event_enabled`, antes da formatação.

## Alternativas consideradas

- **Sorteio com probabilidade:** exige um gerador aleatório por evento, pode esconder uma linha rara inteira e torna o teste estatístico.
- **Amostrar por requisição (o trace inteiro ou nada):** preserva o contexto de uma requisição, mas depende dos spans OpenTelemetry, ainda planejados. O coletor pode fazer o *tail sampling* depois.
- **Amostrar também o `info`:** as linhas de `info` são a base da operação e do log de auditoria; cortá-las por padrão esconderia eventos de negócio.

## Consequências

- Ligar o `debug` em produção custa cerca de um décimo do volume, e cada linha de `debug` do código ainda aparece.
- Uma sequência de `debug` de uma mesma requisição pode sair incompleta; para ver tudo, `debug_sample = 1` naquele ambiente.
- Projetos gerados antes desta versão continuam com `1` até acrescentarem a chave.
