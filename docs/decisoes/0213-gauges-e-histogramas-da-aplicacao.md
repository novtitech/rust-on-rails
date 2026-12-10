# 0213. Gauges e histogramas da aplicação

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0212](0212-metricas-da-aplicacao.md), [ADR 0111](0111-duracao-das-operacoes-no-banco.md), [docs/10 §10.3](../10-observabilidade.md#103-métricas)

## Contexto

O ADR 0212 trouxe os contadores da aplicação (`rors::metrics::Counter`) e deixou planejados os gauges e os histogramas. Sem eles, um valor que sobe e desce (itens numa fila, carrinhos abertos) ou uma distribuição (duração do checkout, tamanho de um upload) não tem como chegar ao `/metrics` sem uma crate nova e um segundo registro.

## Decisão

1. **`rors::metrics::Gauge<N>`:** valor `i64` com `set`, `add` (aceita negativo), `inc`, `dec` e `get`. A soma satura em vez de estourar.
2. **`rors::metrics::Histogram<N>`:** declarado com os limites dos baldes (`&'static [f64]`), com `observe`, `count` e `sum`. O `/metrics` publica os baldes acumulados (`_bucket{le=..}`, mais `+Inf`), `_sum` e `_count`, como os histogramas do framework. `DURATION_BUCKETS` traz os baldes de duração do OpenTelemetry para HTTP (5 ms a 10 s). Um valor que não é finito (`NaN`, infinito) é ignorado, porque estragaria a soma da série para sempre.
3. **As mesmas regras do contador**, conferidas na compilação (`RORS-OBS-001`):
   - snake_case, fora dos prefixos do framework, ajuda de uma linha e até 5 rótulos;
   - só o contador termina em `_total`: um gauge ou histograma com esse sufixo não compila;
   - os baldes vão de 1 a 20 (`MAX_BUCKETS`), finitos e estritamente crescentes.
4. **Os mesmos limites de cardinalidade:** 1000 séries e valores de até 128 bytes por métrica. O excedente vai para a série `__other__` (`RORS-OBS-003`): num gauge, ela guarda o último valor escrito; num histograma, junta as observações. Nome repetido entre quaisquer tipos: vale a primeira métrica usada (`RORS-OBS-002`).
5. **Uma implementação para os três tipos:** o armazenamento das séries, os limites, o registro e a renderização são comuns; cada tipo só define o valor da série e as linhas que escreve.

O `#[metric]` em eventos de domínio continua planejado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gauge em `f64` | Os casos comuns contam itens; `i64` soma sem erro de arredondamento e satura com segurança |
| Baldes padrão escondidos, sem escolha | Duração e tamanho pedem escalas diferentes; os limites ficam explícitos na declaração, com `DURATION_BUCKETS` pronto |
| Resumo (`summary`) com quantis | Quantis calculados no processo não se somam entre instâncias; o histograma se agrega no Prometheus |
| Aceitar `NaN` e infinito | Uma observação inválida deixaria `_sum` em `NaN` até reiniciar o processo |

## Consequências

- O time mede filas, estoques e durações do próprio domínio no mesmo `/metrics`, com o mesmo acesso e sem dependência nova.
- Cada série de histograma guarda um `u64` por balde; com 20 baldes e 1000 séries, o teto por histograma é de cerca de 160 KiB.
- Um gauge com o excedente em `__other__` mostra só o último valor escrito ali, o que basta para notar o estouro sem crescer a memória.
