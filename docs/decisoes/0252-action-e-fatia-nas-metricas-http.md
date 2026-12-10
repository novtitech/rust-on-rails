# 0252. Action e fatia nas métricas HTTP

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0028](0028-metricas-prometheus.md), [ADR 0084](0084-contador-de-n-mais-1.md), [ADR 0219](0219-slos-como-codigo.md), [docs/10 §10.3](../10-observabilidade.md#103-métricas)

## Contexto

O `/metrics` mede as requisições por método, rota modelo e status. O RoRs organiza o código em fatias (`features::<fatia>`) e actions com nome (`products.show`), mas as métricas não diziam a que action e a que fatia uma rota pertence. Por isso o ADR 0219 deixou planejado casar um SLO por fatia ou action, e um painel por fatia não tinha como agrupar.

## Decisão

1. **O histograma `http_server_request_duration_seconds` e o contador `rors_db_n_plus_one_total` ganham dois rótulos:**
   - `rors_action`: o nome da action (`products.show`);
   - `rors_slice`: a fatia, o módulo logo depois de `features` no caminho do handler (`hello::features::catalog::actions::show_product` → `catalog`).
2. **Os rótulos saem da tabela de rotas, montada no boot,** pelo método e pela rota modelo da série. A medição de cada requisição não muda, e os rótulos são postos só na hora do scrape.
3. **A cardinalidade não cresce:** cada método e rota modelo têm uma action só, então nenhuma série nova aparece.
4. **Quando um rótulo fica de fora:**
   - sem rota (`404`) ou com outro método na mesma rota (`405`), não há action e os dois rótulos ficam de fora;
   - um handler fora de `features::<fatia>::` fica sem `rors_slice`.
5. **Os nomes têm o prefixo `rors_`,** porque action e fatia são conceitos do RoRs, sem convenção semântica do OpenTelemetry.
6. **Regras e dashboards gerados não mudam:** eles agregam com `sum by (…)` e ignoram os rótulos novos.
7. **Fora deste incremento:**
   - casar um SLO por action ou fatia em `config/slo.toml` (chegou no ADR 0253);
   - os painéis por fatia nos dashboards (chegou no ADR 0254).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma série à parte, `rors_route_info{http_route, rors_action, rors_slice} 1` | Cada consulta por action precisaria de um `group_left` com a série de rotas, e as regras de SLO ficariam mais difíceis de ler |
| Gravar a action em cada requisição, numa extensão | Custo em toda requisição para um valor fixo, que a tabela de rotas já sabe |
| Resolver a action para as rotas na geração das regras | A regra ficaria velha quando a rota mudasse, e a geração precisaria compilar o app |

## Consequências

- **Positivas:**
  - consultas e alertas podem filtrar por action ou fatia, sem listar as rotas;
  - o caminho para os SLOs e os painéis por fatia está aberto.
- **Negativas:**
  - o texto do `/metrics` cresce com os dois rótulos em cada série com rota;
  - renomear uma action ou mover um handler de fatia muda as séries, como renomear uma rota já mudava.

## Verificação

- O teste `requests_are_measured_by_route_template` (`examples/hello/tests/metrics.rs`) confere os rótulos de ponta a ponta e a ausência deles no `404`.
- O teste `the_action_and_slice_label_the_route_series_and_the_n_plus_one_counter` (`rors-web/src/metrics.rs`) confere o histograma, o `405` sem action e o contador de N+1.
- O teste `the_slice_is_the_module_right_after_features` confere a extração da fatia.
- Saída real do `hello`:
  ```text
  http_server_request_duration_seconds_count{http_request_method="GET",http_response_status_code="404"} 1
  http_server_request_duration_seconds_count{http_request_method="GET",http_route="/products/{id}",http_response_status_code="200",rors_action="products.show",rors_slice="catalog"} 2
  ```
