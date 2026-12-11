# 0219. SLOs como código: `rors generate monitoring --slo`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0217](0217-generate-monitoring-prometheus.md), [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0028](0028-metricas-prometheus.md), [docs/10 §10.8](../10-observabilidade.md#108-slos-como-código)

## Contexto

As regras do ADR 0217 alertam por limites fixos (mais de 5% de `5xx`, p99 acima de 1 s), que não dizem quanto da meta do time já foi gasto. A docs/10 §10.8 planeja SLOs declarados em `config/slo.toml` e, a partir deles, alertas de burn rate em múltiplas janelas, como no SRE Workbook do Google. O `/metrics` publica a duração das requisições por rota modelo, método e status. Ele ainda não publica a fatia nem a action, que o exemplo da docs/10 usa para casar as requisições.

## Decisão

1. **`config/slo.toml`** declara os SLOs:

   ```toml
   [[slo]]
   name = "checkout-disponibilidade"
   match = { routes = ["/orders", "/orders/{id}"], method = "POST" }
   objective = 99.9          # % de requisições sem 5xx
   window = "30d"

   [[slo]]
   name = "catalogo-latencia"
   match = { routes = ["/products"] }
   latency = { threshold = "250ms", objective = 99.0 }
   ```

   - `objective` mede a disponibilidade (requisições sem `5xx`); `latency` mede as requisições abaixo do limite. Um SLO declara um dos dois.
   - `match.routes` são rotas modelo, como em `rors routes`; sem `routes`, vale o app inteiro. `match.method` é opcional.
   - `window` é um número inteiro de dias entre 7 e 90; o padrão é 30.
   - O limite de latência precisa ser um dos limites do histograma do `/metrics` (5 ms a 10 s), porque a conta usa o `le` publicado. Outro valor é recusado com a lista dos aceitos.
   - O arquivo é conferido inteiro e recusado na primeira falha, com uma mensagem que diz como corrigir. As conferências cobrem: campos desconhecidos, nome em minúsculas e `-` sem repetir, objetivo entre 0 e 100 sem incluir 100, rotas com caracteres seguros (a rota entra numa consulta PromQL), método conhecido, até 50 SLOs e 50 rotas por SLO, arquivo de até 256 KiB e sem link simbólico.
   - `match.slice`, `match.kind` e `match.action` são recusados com uma mensagem que diz que são planejados.
2. **`rors generate monitoring --slo`** cria, sem sobrescrever, `deploy/monitoring/prometheus/slo-rules.yml` e `deploy/monitoring/kubernetes/slo-prometheus-rule.yaml` (`<app>-slo`), com as mesmas regras. Pode vir com `--prometheus` e `--grafana`.
3. **Regras por SLO**, num grupo próprio, com os rótulos fixos `job` (o do app) e `slo`. As somas perdem o `job` do alvo, e sem ele SLOs de mesmo nome em dois apps do mesmo Prometheus se misturariam:
   - `slo:sli_error:ratio_rate<janela>{slo="<nome>"}`, a fração de requisições ruins em 5m, 30m, 1h, 2h, 6h, 1d, 3d e na janela do SLO;
   - `slo:error_budget:remaining{slo="<nome>"}`, a fração do error budget que resta na janela (negativa quando estourou).
4. **Alertas de burn rate em múltiplas janelas** (SRE Workbook, cap. 5). O fator de cada par é `fração do budget × janela do SLO / janela longa`, e o alerta dispara quando as duas janelas do par passam de `fator × budget`:

   | Alerta | Pares (longa e curta) | Fração do budget | Fatores em 30 dias | Severidade |
   |---|---|---|---|---|
   | `RorsSloBurnRateFast` | 1h e 5m; 6h e 30m | 2% e 5% | 14,4 e 6 | `critical` |
   | `RorsSloBurnRateSlow` | 1d e 2h; 3d e 6h | 10% e 10% | 3 e 1 | `warning` |

   Um par com fator abaixo de 1 ou com limite de erro de 100% ou mais nunca dispararia e fica de fora. Um SLO sem nenhum par válido é recusado.
5. **Fora deste incremento:**
   - casar por fatia, tipo ou action (dependem de rótulos que o `/metrics` ainda não tem; chegou nos ADRs 0252 e 0253);
   - os painéis de error budget no Grafana;
   - o bloqueio de deploy por error budget (`deploy.guard = "slo"`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Aceitar qualquer limite de latência | Um limite fora dos limites do histograma exigiria interpolar entre buckets, e o alerta mediria outra coisa |
| Um alerta por janela | Uma janela só dispara tarde (longa) ou com ruído (curta); a janela curta do par faz o alerta parar logo depois que o erro some |
| Regenerar e sobrescrever as regras | Os geradores nunca sobrescrevem; o cabeçalho diz para apagar os dois arquivos e gerar de novo |
| Ler as rotas de `rors routes` e recusar as desconhecidas | Exigiria compilar o app; a rota desconhecida gera uma série vazia, e o `promtool` e o painel mostram isso |

## Consequências

- Um projeto declara o que importa em `config/slo.toml` e ganha os alertas de burn rate sem escrever PromQL.
- As regras são derivadas: quem muda um SLO apaga e gera de novo os dois arquivos.
- Mudar os limites do histograma no `rors-web` exige mudar a lista do gerador; um teste confere as duas.
- As regras foram conferidas como YAML válido, com as duas cópias iguais. O `promtool` não rodou no ambiente desta mudança.
