# 0237. Canary do web com o Argo Rollouts e a análise pelos SLOs

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0219](0219-slos-como-codigo.md), [ADR 0236](0236-escala-do-web-por-rps.md), [docs/11 §11.4](../11-deploy.md#114-suporte-nativo-por-alvo)

## Contexto

A docs/11 planeja a "integração opcional com Argo Rollouts, usando a análise de SLO do RoRs". Os SLOs já são código:
- o `config/slo.toml` declara cada um (ADR 0219);
- o `rors g monitoring --slo` gera as regras de gravação `slo:sli_error:ratio_rate<janela>`, com os rótulos `job` (o app) e `slo` (o nome);
- o mesmo comando gera os alertas de burn rate rápido. Esses alertas disparam quando a fração de erros em 1 h e em 5 min passa de 14,4 vezes o budget (num SLO de 30 dias).

Hoje o `kubectl apply` troca todas as réplicas do web pela versão nova. Uma versão que estoura o SLO só é percebida pelo alerta, depois de afetar todo o tráfego.

## Decisão

1. **`--rollouts --prometheus <url>`** troca o `Deployment` do web por um `Rollout` do Argo Rollouts, com o mesmo pod. A estratégia é canary:
   - 20% das réplicas, pausa de 5 min;
   - 50%, pausa de 5 min;
   - depois 100%.

   A análise roda ao fundo desde o primeiro passo. O HPA, e o `ScaledObject` do `--rps` (ADR 0236), passam a apontar para o `Rollout`.
2. **`analysis.yaml`, um `AnalysisTemplate` com uma métrica por SLO de `config/slo.toml`:**
   - a consulta é `slo:sli_error:ratio_rate5m{job="<app>",slo="<nome>"}`, de minuto em minuto;
   - a métrica passa com `isNaN(result[0]) || result[0] <= <limite>`. O limite é o do alerta de burn rate rápido daquele SLO (`0.0144` para 99,9% em 30 dias), ou `1` se o SLO não tem esse alerta;
   - com `failureLimit: 1`, duas medições acima do limite abortam o `Rollout`, e tudo volta para a versão estável.

   Sem tráfego, a fração é `NaN` e passa. Se a série não existe porque as regras não estão no Prometheus, a medição dá erro, e o Argo Rollouts aborta depois de 4 erros seguidos. A falta das regras nunca aprova um canary.
3. **Exige os SLOs.** Sem `config/slo.toml`, ou com um SLO inválido, o comando falha com o mesmo erro do `rors g monitoring --slo`, antes de gerar qualquer arquivo. O `--prometheus` tem a mesma conferência do ADR 0236. Sozinho, sem `--rps` nem `--rollouts`, ele é recusado.
4. **Ensina o `Rollout` ao kustomize.** O transformador `images:` do kustomize só troca a imagem nos tipos que conhece. O `rollout-transform.yaml` gerado acrescenta os caminhos do `Rollout`, e a `kustomization.yaml` o lista em `configurations:`. A da migração não muda.
5. **Fora deste incremento:**
   - divisão do tráfego pelo Ingress, pelo Gateway API ou por uma malha de serviço (sem ela, o peso é aproximado pelo número de réplicas);
   - análise só das réplicas novas. A fração de erros soma as duas versões, porque o `/metrics` não tem um rótulo de versão;
   - os passos e as pausas configuráveis (chegaram no [ADR 0306](0306-passos-do-canary.md));
   - o blue/green do Argo Rollouts.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Consultar `http_server_request_duration_seconds_count` direto no `AnalysisTemplate` | Repetiria a definição de cada SLO (rotas, método, latência) fora do `config/slo.toml`; as regras gravadas já são a definição única |
| Limite igual ao budget (`0.001`) | Abortaria por qualquer ruído de 5 minutos; o limite do alerta rápido é o que já se considera um incidente |
| `or vector(0)` na consulta, para passar sem a série | Falharia aberto: sem as regras no Prometheus, todo canary seria aprovado |
| Flagger | Outro operador, com outro modelo de recurso; o Argo Rollouts é o que a docs/11 planeja |

## Consequências

- **Positivas:**
  - uma versão que estoura um SLO volta sozinha, antes de chegar a todas as réplicas;
  - a análise usa exatamente os SLOs e as regras que o projeto já declara.
- **Negativas:**
  - depende do Argo Rollouts, do Prometheus e das regras do `rors g monitoring --slo` aplicadas;
  - o deploy do web leva ao menos 10 minutos;
  - a fração de erros inclui a versão estável, o que dilui o efeito de um canary com poucas réplicas.
- **Verificação:**
  - num projeto gerado, os manifestos foram lidos como YAML;
  - a consulta lida bate com a regra `slo:sli_error:ratio_rate5m` do `rors g monitoring --slo` do mesmo projeto (mesmos `job` e `slo`);
  - o Argo Rollouts, o kustomize e o cluster não foram testados.
