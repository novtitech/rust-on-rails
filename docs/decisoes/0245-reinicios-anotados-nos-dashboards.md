# 0245. Reinícios anotados nos dashboards e espera por conexão no Grafana

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0165](0165-metricas-de-runtime.md), [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0240](0240-espera-por-conexao-do-pool.md), [docs/10 §10.7](../10-observabilidade.md#107-grafana)

## Contexto

A docs/10 planeja "deploys anotados" no dashboard de visão geral: ver no gráfico quando a versão mudou, para ligar uma piora a um deploy. Os dashboards gerados (ADR 0218) não tinham anotações.

O `/metrics` não tinha nada que marcasse um deploy. O `rors_build_info` traz a versão do framework, não a do app, e nenhuma série dizia quando o processo subiu.

O dashboard Banco também não mostrava a espera por conexão. A métrica `db_client_connection_wait_time_seconds` chegou depois do gerador (ADR 0240).

## Decisão

1. **`process_start_time_seconds`** no `/metrics`: o início do processo, em segundos desde a época Unix, com o nome padrão dos clientes Prometheus.
   - É marcado no boot quando o `/metrics` está ligado.
   - Existe em todo sistema, não só no Linux: vem do relógio, não do `/proc`.
2. **Anotação "Reinícios" em todos os dashboards gerados**, inclusive o dos SLOs.
   - Consulta: `process_start_time_seconds{job="<app>"} > time() - 120`, com passo de 60 s e a instância no texto.
   - Ela marca as instâncias que subiram nos dois minutos anteriores a cada ponto do gráfico.
   - A comparação com `time()` vê também uma instância nova (um pod novo no Kubernetes). A `changes()` de uma série não veria, porque a série nova começa sem mudança.
3. **O nome é "Reinícios", não "Deploys".** Todo deploy reinicia o processo, e um reinício por queda ou pelo `systemd` também aparece. O painel não finge saber qual foi qual.
4. **Painel "Espera por conexão, p95 e p99"** no dashboard Banco, sobre `db_client_connection_wait_time_seconds_bucket`.
5. **Fora deste incremento:** distinguir deploy de queda (a versão do app no `rors_build_info`, que chegou no [ADR 0246](0246-versao-do-app-nas-metricas.md)), anotações vindas do próprio `rors deploy` pela API do Grafana e os painéis por fatia.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `changes(process_start_time_seconds[2m]) > 0` | Não vê pods novos, cuja série começa no reinício |
| Anotar pela mudança de `rors_build_info` | O rótulo `version` é a versão do framework; um deploy do app não o muda |
| O `rors deploy` gravar a anotação na API do Grafana | Exige credenciais do Grafana no deploy e só cobre os deploys feitos por ele |
| Ler o início do processo do `/proc/self/stat` | Daria o instante exato só no Linux; a marca no boot fica a poucos milissegundos dele e vale em todo sistema |

## Consequências

- **Positivas:**
  - uma piora de latência ou de erro aparece ao lado do reinício que a precedeu;
  - quedas em série ficam visíveis como reinícios repetidos;
  - a saturação do pool tem painel próprio, separada da latência do banco.
- **Negativas:**
  - a anotação marca uma faixa de até dois minutos depois do reinício, não um instante;
  - um processo que sobe sem o `/metrics` ligado não publica o início.
- **Verificação:**
  - teste da marca do início, que fica com o primeiro valor, e do `/metrics` do `examples/hello`, que a publica;
  - testes do gerador: a anotação em todos os dashboards (com o dos SLOs), sobre uma métrica publicada e com o `job` do app, e o painel da espera com as duas consultas;
  - os testes falham sem a marca no boot, sem a série, sem a anotação, com a `changes()` e com outra métrica no painel;
  - num projeto gerado, os quatro dashboards trouxeram a anotação e o Banco, o painel novo; as consultas não foram executadas num Prometheus nem os dashboards abertos num Grafana nesta mudança.
