# 0464. `fetch` com cálculo único

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0462](0462-cache-em-memoria.md), [ADR 0463](0463-cache-no-banco.md), [docs/03](../03-arquitetura-interna.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O `fetch` do `rors-cache` devolve o valor guardado ou calcula, guarda e devolve. Quando o valor vence numa página muito acessada, todas as requisições que chegam antes do novo valor ser guardado acham a chave vazia e calculam ao mesmo tempo. É a "debandada" do cache: a consulta cara que o cache evitava roda dezenas de vezes de uma vez, bem no momento de mais carga. O [ADR 0462](0462-cache-em-memoria.md) registrou isso como limitação ("duas chamadas ao mesmo tempo com a mesma chave vazia calculam as duas").

## Decisão

1. **Uma trava por chave em cálculo.** O `Cache` guarda um mapa das chaves que estão sendo calculadas pelo `fetch`, cada uma com uma trava assíncrona (`tokio::sync::Mutex`). Quem acha a chave vazia e consegue a trava calcula e guarda segurando a trava. Quem chega durante o cálculo espera a trava ser solta e lê o cache de novo.
2. **Sem fila depois da primeira.** Quem esperou não segura a trava enquanto calcula. Se a leitura depois da espera ainda não acha o valor (a primeira falhou, o valor passou de `cache.max_value_bytes`, o prazo era zero, o banco estava fora do ar, ou a primeira foi cancelada), cada uma das outras calcula ao mesmo tempo, como antes deste ADR. Um valor que não pode ser guardado nunca faz as chamadas calcularem uma depois da outra.
3. **Cancelamento solta a trava.** A trava é um guarda local do `fetch`. Se o future da primeira chamada é descartado (o prazo da action venceu, o cliente desconectou), o guarda cai, e as outras seguem.
4. **O mapa só guarda o que está em andamento.** Cada chamada que entra numa chave conta uma cópia da trava. Ao sair, a cópia é solta com o mapa travado, e a última tira a chave do mapa. O mapa nunca tem mais chaves que as chamadas do `fetch` em andamento.
5. **Dentro do processo.** A espera vale entre as chamadas da mesma instância. No `database`, cada instância calcula no máximo uma vez por chave vazia, em vez de uma vez por requisição. Uma trava entre instâncias (no banco) ficou de fora.
6. **`cache.single_flight`, com padrão `true`.** Com `false`, toda chamada sem valor calcula, como antes. No `null` o recurso não vale, porque nada é guardado para as outras lerem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Entregar o valor calculado direto às que esperam | Exige `T: Clone` (ou passar o JSON por um canal) e uma segunda forma de ler o resultado além do cache. Ler o cache depois da espera reaproveita o caminho que já existe, e o custo é uma leitura a mais. |
| As que esperam calcularem uma de cada vez, segurando a trava | Um valor que não pode ser guardado (grande demais, prazo zero, banco fora do ar) faria N chamadas levarem N vezes o tempo do cálculo. |
| Trava entre instâncias no banco (`SELECT ... FOR UPDATE` ou uma linha de reserva) | Mais uma consulta por falta, e uma reserva que precisa vencer quando a instância cai. A trava no processo já reduz o cálculo de "uma vez por requisição" para "uma vez por instância". |
| Renovar o valor antes de vencer, com prazo antecipado aleatório | Resolve a debandada por outro caminho, mas muda o que o prazo significa e ainda calcula em paralelo na primeira falta. Pode vir depois, junto com a trava. |
| Uma crate de *single flight* | Dependência nova, que pede aprovação. Com a trava do `tokio`, que o crate já usa, a implementação ficou em menos de 50 linhas. |

## Consequências

- Uma página popular cujo valor venceu calcula uma vez por instância, e as outras requisições esperam o tempo de um cálculo em vez de fazer o próprio.
- Quem espera fica preso ao tempo da primeira chamada. Um cálculo que trava prende também as que esperam, até o prazo da action cancelar a primeira. Sem a trava, cada uma travaria no próprio cálculo do mesmo jeito.
- O `fetch` ganha um custo pequeno por falta: travar o mapa duas vezes e, para quem esperou, ler o cache de novo. Um acerto não passa pela trava.
- `get`, `put` e `delete` não mudam. Um `put` durante o cálculo é sobrescrito pelo valor calculado, como antes.

## Fora deste incremento

- A trava entre instâncias no serviço `database`.
- Renovar o valor antes de vencer (prazo antecipado).
- Métricas de espera e de cálculos evitados no `/metrics`.
