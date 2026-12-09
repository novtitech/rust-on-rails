# 0226. Dashboards do Grafana como `ConfigMap`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0218](0218-generate-monitoring-grafana.md), [ADR 0220](0220-dashboard-de-slos.md), [ADR 0224](0224-deploy-k8s-kustomize.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes)

## Contexto

O `rors g monitoring --grafana` (ADR 0218) gera os dashboards em JSON e o provisionamento por arquivo, que serve a um Grafana numa VM ou num contêiner com volume. No Kubernetes, o Grafana do kube-prometheus-stack carrega dashboards por um sidecar: ele observa os `ConfigMap`s com o rótulo `grafana_dashboard: "1"` e grava o conteúdo na pasta de dashboards. A docs/11 planeja "dashboards Grafana como `ConfigMap`". Copiar os JSON para ConfigMaps à mão cria uma segunda cópia, que se desencontra da primeira.

## Decisão

1. **`--grafana` grava também `deploy/monitoring/grafana/kustomization.yaml`:**
   - um `configMapGenerator` com um `ConfigMap` por dashboard, `<app>-dashboard-<nome>`, gerado a partir dos próprios JSON de `dashboards/`;
   - o `kubectl apply -k deploy/monitoring/grafana -n <namespace>` os aplica no namespace que o sidecar observa.

   Os JSON continuam a única fonte.
2. **Rótulo, pasta e nome estável** (`generatorOptions`):
   - `grafana_dashboard: "1"`, o rótulo padrão do sidecar;
   - a anotação `grafana_folder: <app>`, que o sidecar usa com `sidecar.dashboards.folderAnnotation=grafana_folder`;
   - `disableNameSuffixHash: true`: com o hash do kustomize, cada mudança criaria um `ConfigMap` novo e deixaria o anterior para trás, e o Grafana mostraria o dashboard repetido.
3. **Um `ConfigMap` por dashboard:** cada um fica pequeno, longe do limite de 1 MiB do `ConfigMap` e do de 256 KiB da anotação do `kubectl apply` do lado do cliente. Uma mudança num dashboard troca só o seu.
4. **O dashboard dos SLOs:**
   - `slo.json` entra na lista quando o `--slo` roda junto ou quando o arquivo já existe;
   - se o `--slo` roda depois do `--grafana`, a `kustomization.yaml` não é sobrescrita, e o comando avisa o que acrescentar (`⚠` e o campo `warnings` do `--json`).
5. **Fora deste incremento:**
   - o `GrafanaDashboard` do Grafana Operator;
   - o `ConfigMap` de fonte de dados;
   - a ligação com a `kustomization.yaml` do `rors deploy k8s`: o Grafana costuma morar em outro namespace, o do monitoramento.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar os `ConfigMap`s com o JSON dentro do YAML | Duas cópias de cada dashboard no repositório, que divergem na primeira edição |
| Um `ConfigMap` com todos os dashboards | Cresce com cada dashboard e fica perto do limite do `kubectl apply`; uma mudança troca todos |
| Manter o hash nos nomes | O `kubectl apply` sem `--prune` deixa o `ConfigMap` antigo, e o dashboard aparece duas vezes |
| Recriar a `kustomization.yaml` no `--slo` | Os geradores não sobrescrevem: a pessoa pode ter editado o arquivo |
| `GrafanaDashboard` (Grafana Operator) | Exige um operador a mais; o sidecar já vem no kube-prometheus-stack, a instalação mais comum |

## Consequências

- No Kubernetes, os dashboards gerados chegam ao Grafana com um `kubectl apply -k`, sem cópia manual.
- Os arquivos de `kustomization.yaml` foram conferidos como YAML, e os arquivos citados existem. O `kustomize` e o sidecar não rodaram no desenvolvimento deste incremento.
