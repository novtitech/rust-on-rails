# 0028. Métricas HTTP em `/metrics` no formato do Prometheus (M6.1)

- **Status:** Proposta
- **Data:** 2026-12-07
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/10 §10.3](../10-observabilidade.md#103-métricas), [docs/13 §13.3](../13-roadmap.md#133-mvp-versão-0x-8-meses), [ADR 0013](0013-limite-de-requisicoes.md)

## Contexto

O MVP pede observabilidade com "logs estruturados, spans automáticos, `/metrics` e painel `/_rors`" (docs/13 §13.3). Os logs e os spans por requisição já existem. Falta medir o tráfego: quantas requisições cada rota recebe, quanto tempo levam e quantas falham.

O docs/10 pede três coisas para o `/metrics`:
- seguir as convenções semânticas do OpenTelemetry;
- rotular pela rota modelo, nunca pelo caminho real;
- ficar protegido por token ou rede interna.

Métricas abertas revelam rotas, volume de tráfego e taxa de erros, então não podem ficar públicas por padrão.

## Decisão

1. **Endpoint `GET /metrics`** (`metrics.path`), ligado por padrão (`metrics.enabled`), no formato texto do Prometheus 0.0.4. Ele publica:

   | Métrica | Tipo | Rótulos |
   |---------|------|---------|
   | `http_server_request_duration_seconds` | histograma (baldes do OpenTelemetry, de 5 ms a 10 s) | `http_request_method`, `http_route`, `http_response_status_code` |
   | `http_server_active_requests` | gauge | — |
   | `rors_build_info` | gauge (sempre 1) | `version`, `app`, `env` |

   - Os nomes vêm de `http.server.request.duration` e `http.server.active_requests`, convertidos como o OpenTelemetry faz para o Prometheus.
   - `http_route` é o modelo da rota (`/products/{id}`). Uma requisição sem rota (`404`) fica sem o rótulo, e o caminho real nunca aparece.
   - Um método fora do padrão HTTP vira `_OTHER`. Acima de 10 000 séries, as novas vão para `http_route="__other__"`.
   - A medição fica por fora de toda a pilha, então conta também as respostas da segurança e do limite de requisições (`403`, `429`).
2. **Acesso, negado por padrão.** Quem não tem acesso recebe `404`, como uma rota que não existe, inclusive em métodos que não são GET nem HEAD (nada de `405`). Há dois jeitos de ter acesso:
   - **Token:** `metrics.token` (sensível, pelo menos 32 caracteres) em `Authorization: Bearer`, sem diferenciar maiúsculas no esquema. Vale de qualquer origem e é o jeito de ler atrás de um proxy. A comparação é feita entre os SHA-256, em tempo constante, e não revela o tamanho do token.
   - **Rede:** `metrics.allow_networks`, vazia por padrão. Só vale para conexões diretas. Com um cabeçalho de proxy (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`, `Via`, `CF-Connecting-IP` e afins) ou numa conexão vinda de `security.rate_limit.trusted_proxies`, a conexão é de um proxy e não diz quem é o cliente.
   - Uma rede que cobre qualquer endereço (`0.0.0.0/0`, `::/0`, `::ffff:0:0/96`) impede o boot (`RORS-CFG-002`).
   - Sem o IP da conexão, como no `TestApp`, nenhuma rede libera.
   - O loopback não é liberado por padrão. Um proxy na mesma máquina que não manda cabeçalho (`proxy_pass` sem `proxy_set_header`, proxy TCP, túnel) ou um SSRF em outro serviço fariam um cliente externo parecer local. O `examples/hello` libera `127.0.0.1` só em `config/development.toml`.
3. **Sem dependência nova.** O registro, um histograma por série atrás de um `Mutex`, e a saída em texto ficam no `rors-web`.
   - O formato de exposição do Prometheus é simples e estável.
   - O SDK do OpenTelemetry com o exportador Prometheus traria dezenas de crates para três métricas.
4. **Fora deste incremento:**
   - exportação OTLP e o SDK do OpenTelemetry;
   - métricas de banco, jobs, e-mail e runtime;
   - exemplars;
   - `/ready`;
   - o painel `/_rors`;
   - `rors g monitoring`.

## Alternativas consideradas

| Alternativa | Por que não |
|-------------|-------------|
| `opentelemetry` + `opentelemetry-prometheus` | Traz o SDK do OpenTelemetry inteiro para três métricas. Entra quando houver OTLP; os nomes já seguem as convenções, então os painéis não mudam |
| `metrics` + `metrics-exporter-prometheus` | Mais uma API global de métricas e um exportador com servidor HTTP próprio. O registro interno cabe em um arquivo |
| Endpoint aberto por padrão | Revela rotas, volume e taxa de erros a qualquer um |
| Liberar a rede também atrás de proxy | Um proxy na mesma máquina faria todo cliente externo parecer local |
| Loopback liberado por padrão | Seguro só se nenhum proxy local repassa tráfego externo sem cabeçalho, e nenhum SSRF alcança a máquina; o padrão não pode depender disso |
| `401`/`403` para quem não tem acesso | Confirma que o endpoint existe; `404` não diferencia |

## Consequências

- **Positivas:**
  - RED (taxa, erros e duração) por rota sem código do usuário, pronto para o Prometheus e o Grafana;
  - cardinalidade limitada por construção.
- **Negativas e riscos:**
  - o `Mutex` do registro é disputado por todas as requisições. É curto (uma busca e um incremento), mas pode aparecer em perfis com muitas requisições por segundo;
  - as métricas ficam na memória do processo e zeram ao reiniciar, como em todo exportador Prometheus.
- **Migração e compatibilidade:**
  - a seção `[metrics]` e a rota `GET /metrics` são novas. Uma action que já use esse caminho conflita no boot; mude `metrics.path` ou desligue com `metrics.enabled = false`;
  - para o Prometheus em outra máquina ou atrás de um proxy, defina `RORS__METRICS__TOKEN` e configure o `bearer_token` no scrape.
