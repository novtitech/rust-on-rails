# 0481. Painel e alerta do cache no `rors g monitoring`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0217](0217-generate-monitoring-prometheus.md), [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0428](0428-painel-e-alerta-dos-webhooks-enviados.md), [ADR 0479](0479-prazo-do-cache.md), [ADR 0480](0480-metricas-do-cache.md)

## Contexto

O ADR 0480 pôs o cache no `/metrics`, mas o `rors g monitoring` não usava essas séries. Sem um painel, a taxa de acerto fica escondida. Sem um alerta, um banco lento que estoura o `cache.timeout` (ADR 0479) passa despercebido: as páginas continuam respondendo, porque o `fetch` calcula o valor, mas o cache deixa de poupar trabalho. O ADR 0480 deixou o painel e o alerta para depois, como o ADR 0428 fez com os webhooks enviados.

## Decisão

1. **Dois painéis no `database.json`**, depois dos de N+1:
   - "Taxa de acerto do cache": `sum(rate(rors_cache_reads_total{..,result="hit"}[$__rate_interval])) / sum(rate(rors_cache_reads_total{..}[$__rate_interval]))`, em fração;
   - "Cache: leituras e gravações por segundo, por resultado": as leituras e as gravações somadas por `result`, com as legendas `leitura: <resultado>` e `gravação: <resultado>`.
2. **Alerta `RorsCacheFailing` (`warning`):**
   - dispara quando mais de 5% das leituras do cache, em 5 minutos, dão `error` ou `timeout`, por 10 minutos;
   - o resumo diz isso, e a descrição lembra que as páginas continuam respondendo e aponta o log e a duração das operações do banco.

   É uma fração, e não uma contagem como no `RorsWebhooksFailing`: o cache é lido em quase toda requisição, e uma contagem fixa dispararia com qualquer oscilação num app com muito tráfego. O alerta sai nas duas cópias das regras, o `rules.yml` e o `PrometheusRule`.
3. **As duas séries entram na lista do que o `/metrics` publica**, que o teste do gerador confere em todos os painéis.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um dashboard `cache.json` próprio | Dois painéis não justificam um arquivo a mais no provisionamento e um `ConfigMap` a mais no Kubernetes. O cache mais compartilhado é o `database`, e o painel fica ao lado do banco. |
| Alerta por contagem (`> 5` em 30 minutos) | Dispararia a cada oscilação do banco num app com muito tráfego, e não dispararia num app com pouco. |
| Alerta de taxa de acerto baixa | O nível bom depende do app (um `fetch` de chave por usuário acerta pouco). Fica no painel, sem um limite inventado. |
| Contar as gravações no alerta | Toda gravação vem depois de uma leitura, e o banco que não responde à leitura já dispara o alerta. |

## Consequências

- Um projeto que gerar de novo o monitoramento ganha os painéis e o alerta. Arquivos existentes não são sobrescritos (ADR 0217): para ganhar os painéis, apague os arquivos antes de gerar de novo.
- Num app sem `.cache()`, os painéis ficam vazios e o alerta nunca dispara, porque as séries não existem.

## Fora deste incremento

- Um histograma da duração das operações do `database`, para um painel de latência do cache (ADR 0480).
