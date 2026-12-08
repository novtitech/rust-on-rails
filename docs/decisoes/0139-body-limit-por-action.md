# ADR 0139: `body_limit` por action no `#[action]`

- **Status:** Proposta
- **Data:** 2026-12-08
- **Autores:** @edinaldo-novti

## Contexto

O docs/08 §8.2 traz a camada `BodyLimit` ("limite de payload por rota", `#[action(body_limit = "10MB")]`), e o docs/17 cita o mesmo atributo. Os extratores do Axum (`Json`, `Body`, `Form`, `Bytes`) já recusam corpos acima de 2 MiB, mas o limite era o mesmo para todas as actions: um upload legítimo não passava, e um formulário de contato aceitava 2 MiB. Além disso, a recusa saía como `413` com o código `RORS-WEB-400`, que não corresponde ao status.

## Decisão

- `#[action(.., body_limit = "10MB")]` declara o limite do corpo daquela action. Unidades: sem unidade ou `B` (bytes), `KB`, `MB` e `GB` (potências de 1000) e `KiB`, `MiB` e `GiB` (potências de 1024), sempre inteiros. O valor é conferido na compilação: unidade desconhecida, zero, decimal ou mais de 1 GiB é erro do `#[action]`, assim como o atributo repetido.
- O limite vira `ActionDef::body_limit` (em bytes) e é aplicado com o `DefaultBodyLimit` do Axum só no método daquela action, ao montar o roteador: outra action no mesmo path continua com o padrão.
- Sem o atributo, vale o padrão de 2 MiB dos extratores.
- Acima do limite, a resposta é `413` com o código novo `RORS-WEB-413`, em `application/problem+json`. O código `RORS-WEB-400` deixou de ser usado para o `413`.
- O `rors routes --json` mostra `body_limit` das actions que o declaram.

## Alternativas consideradas

- **Chave global `web.body_limit`:** muda o limite de todas as actions para atender uma; o atributo deixa o limite maior só onde ele é preciso, e o padrão continua pequeno.
- **Limite sem teto:** `body_limit` serve para corpos lidos na memória. Acima de 1 GiB, o caminho é streaming, que fica para os uploads (planejados).
- **Só unidades binárias:** o exemplo da documentação é `"10MB"`, e quem escreve MB espera megabytes; as duas famílias são aceitas, com o significado padrão de cada uma.

## Consequências

- Uploads e importações declaram o limite junto da action, e o revisor vê o valor no código.
- Quem conferia `code == "RORS-WEB-400"` numa resposta `413` precisa trocar para `RORS-WEB-413` (mudança incompatível registrada no CHANGELOG).
- A leitura do token contra CSRF de um formulário (`RORS-SEC-008`) mantém o próprio limite de 2 MiB, independente do `body_limit`.
- O `timeout` e o `rate_limit` por action, do mesmo exemplo do docs/17, vieram nos [ADR 0140](0140-timeout-por-action.md) e [ADR 0141](0141-rate-limit-por-action.md).
