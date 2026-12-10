# 0060. Rotas das actions com o tipo apagado, para o reinício não crescer com o número de actions

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0059](0059-medicao-do-fluxo-de-desenvolvimento.md), [ADR 0051](0051-rors-server-com-reinicio.md), [ADR 0056](0056-benchmark-de-overhead.md), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses)

## Contexto

O `rors-bench dx` (ADR 0059) mostrou o reinício após uma rota nova com mediana de 6,2 s num projeto de 30 Records (cerca de 5 100 linhas e 210 actions), fora do critério de 5 s do MVP. Quase todo o tempo era o `cargo build` incremental do crate da aplicação: cerca de 4,5 s na biblioteca e 0,6 s no binário.

Medido com `-Z time-passes` no próprio projeto:

- a geração de código (`codegen_crate`, 5,4 s, quase todo nos passes do LLVM) dominava a compilação incremental;
- a análise de tipos e a expansão de macros ficavam abaixo de 1 s.

Uma action nova invalidava código gerado para muitas outras. A causa está em como o `#[action]` montava a rota: `axum::routing::get(minha_action)`. Cada action instanciava o maquinário genérico do Axum (`MethodRouter::on`, o encaixe do handler em `Route`) com o tipo da própria função.

O compilador agrupa essas instâncias por onde o genérico foi definido, e não pela action que o usa. Assim, as instâncias de todas as actions caíam nas mesmas unidades de compilação, e uma action nova obrigava o LLVM a refazer o código de todas.

## Decisão

1. **O `#[action]` gera, por action, uma função local sem genéricos** com a assinatura comum `fn(Request, Ctx) -> ActionFuture`. Ela chama o `Handler` do Axum para a função da action, e essa instância fica no módulo da própria action.
2. **`rors_web::action::erased_route(método, função)`** monta a rota a partir desse ponteiro de função. O maquinário do Axum é instanciado uma vez só, para o ponteiro, e não uma vez por action.
3. **Nada muda para quem escreve actions:**
   - a assinatura aceita é a mesma, com os mesmos extratores e o mesmo `HEAD` automático nas rotas `GET`;
   - o erro de compilação de uma assinatura inválida continua apontando para a action, com a mesma mensagem do `Handler` do Axum;
   - `ActionDef` e `ActionRoute` continuam iguais. `ActionFuture` e `erased_route` entram em `rors::__private`, que é detalhe das macros.

## Medições

Mesma máquina do ADR 0059 (Intel Core i5-9400F, 6 núcleos, Linux, `rustc 1.100.1`). Com a pasta de compilação reaproveitada:

| Caso | Antes | Depois |
|------|-------|--------|
| `cargo build` após uma action nova, 30 Records, medido à parte | 4,7 a 4,9 s | 3,1 a 3,6 s |
| Reinício após uma rota nova, 30 Records (mediana do `rors-bench dx`) | 6,17 s | 3,72 s |
| Reinício após uma rota nova, 10 Records | 3,07 s | 2,26 s |
| `db setup` (primeira compilação do projeto), 30 Records | 22,79 s | 10,67 s |

Saída do `rors-bench dx --records 30` depois da mudança:

```text
rors-bench dx 0.4.0 · 30 Records (5100 linhas de Rust em src/) · pasta de compilação reaproveitada

ETAPA                          SEGUNDOS
new                                0.00
scaffold ×30                       0.58
db setup                          10.67
contracts                          2.00
server até o primeiro 200          0.21
CRUD (soma)                       13.46

reinício após uma rota nova: mediana 3.72s (3.69, 3.72, 3.72)
```

Custo por requisição: a rota com o tipo apagado põe mais um futuro em caixa por requisição. No `rors-bench` (ADR 0056), o overhead da pilha padrão foi de 5,23 para 5,29 a 5,33 µs em `/ping` e de 5,30 para 5,47 a 5,72 µs em `/json`. A diferença é da ordem do ruído entre execuções.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `[profile.dev] debug = "line-tables-only"` no projeto gerado | Medido no ADR 0059: cerca de 16% a menos no build, mas tira do depurador a inspeção de variáveis. Pode vir depois, somado a esta mudança |
| Mais unidades de compilação (`codegen-units = 1024` ou `4096`) | Medido: o build ficou igual ou mais lento (4,9 a 9 s), porque as instâncias continuavam agrupadas pelo genérico |
| Um `tower::Service` próprio no lugar do `Handler` do Axum, sem a caixa a mais | O serviço não recebe o estado (`Ctx`) do roteador. Exigiria outro caminho para o `Ctx` só para economizar uma alocação |
| Hot-patch de funções (docs/03 §3.7) | Continua planejado. É bem maior e não substitui deixar o build incremental proporcional à mudança |

## Consequências

- **Positivas:**
  - o critério de reinício abaixo de 5 s passa a valer também num projeto de 30 Records;
  - a primeira compilação do crate da aplicação fica mais curta, porque o maquinário do Axum é gerado uma vez.
- **Negativas e riscos:**
  - uma alocação a mais por requisição;
  - o código gerado pelo `#[action]` depende de `Handler::call` e `MethodRouter::on` do Axum, como antes dependia de `routing::get`.
- **Migração e compatibilidade:** nenhuma mudança para quem usa o framework; basta recompilar.
