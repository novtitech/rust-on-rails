# 0229. `ExternalSecret` no `rors deploy k8s`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [ADR 0225](0225-keda-no-worker.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes), [docs/09](../09-seguranca.md)

## Contexto

Os manifests do `rors deploy k8s` (ADR 0224) leem a configuração sensível do Secret `<app>-env`, e o KEDA (ADR 0225) lê a conexão do Secret `<app>-keda`. Hoje esses Secrets são criados à mão com `kubectl create secret`. Na prática isso deixa o segredo no histórico do shell, sem rotação e sem trilha de auditoria. A docs/11 planeja o `ExternalSecret` do External Secrets Operator, que copia os segredos de um gerenciador (Vault, AWS Secrets Manager, Azure Key Vault, GCP Secret Manager…) para Secrets do Kubernetes e os mantém atualizados.

## Decisão

1. **`--external-secrets <ClusterSecretStore>`** grava `deploy/k8s/secrets/externalsecret.yaml` e a `kustomization.yaml` dessa pasta, com:
   - o `ExternalSecret` `<app>-env`, que copia todas as propriedades da chave remota `<app>/env` (`dataFrom.extract`) para o Secret `<app>-env`, o mesmo que o `envFrom` dos Deployments e do Job da migração lê;
   - com `--keda`, o `ExternalSecret` `<app>-keda`, que copia a propriedade `connection` de `<app>/keda` para o Secret `<app>-keda` do `TriggerAuthentication`.

   Os dois usam `external-secrets.io/v1`, o `ClusterSecretStore` informado, `refreshInterval: 1h` e `creationPolicy: Owner`: o Secret pertence ao `ExternalSecret` e sai junto com ele.
2. **Numa kustomization à parte, aplicada primeiro:** a migração roda antes da kustomization principal e já lê o `<app>-env`. Com o `ExternalSecret` na principal, o primeiro deploy esperaria por um Secret que ainda não existe. A ordem fica no próximo passo do comando e no comentário da `kustomization.yaml` principal: segredos, migração, app.
3. **Nenhum valor no repositório:** o arquivo diz só onde os segredos ficam, e o comentário lista as chaves remotas que a pessoa grava no gerenciador. O token do `/metrics` (`<app>-metrics`, opcional) fica fora deste incremento.
4. **Entrada conferida antes de qualquer arquivo:** o nome do store é um subdomínio DNS em minúsculas. Um nome inválido é recusado com o formato esperado, mesmo quando os arquivos já existem.
5. **Fora deste incremento:**
   - o `SecretStore` de namespace;
   - o próprio store e suas credenciais;
   - o `PushSecret`;
   - o token do `/metrics`;
   - chaves remotas configuráveis.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Sealed Secrets | O segredo cifrado fica no repositório, e a rotação exige um commit; o gerenciador de nuvem já é a fonte na maioria das empresas |
| `ExternalSecret` na kustomization principal | O Job da migração, aplicado antes, não acharia o Secret no primeiro deploy |
| Uma chave remota por variável (`data`) | Cada `RORS__*` novo exigiria mudar o manifest; o `extract` traz o objeto inteiro |
| `SecretStore` de namespace por padrão | O store de cluster é o que a plataforma costuma oferecer; o de namespace fica para depois |

## Consequências

- O Secret do app passa a vir do gerenciador, com rotação a cada hora e sem `kubectl create secret` com o valor na linha de comando.
- A ordem de aplicação ganha um passo: `deploy/k8s/secrets`, `deploy/k8s/migrate` e `deploy/k8s`.
- O formato foi conferido como YAML. O External Secrets Operator não rodou no desenvolvimento deste incremento.
