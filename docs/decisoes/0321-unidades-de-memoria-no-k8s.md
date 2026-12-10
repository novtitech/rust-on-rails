# 0321. Unidades de memória do Kubernetes nos recursos

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0302](0302-recursos-dos-conteineres-no-k8s.md), [ADR 0304](0304-recursos-do-job-da-migracao.md), [ADR 0311](0311-recursos-proprios-da-migracao.md)

## Contexto

O `--web-resources`, o `--worker-resources` e o `--migrate-resources` do `rors deploy k8s --eject kustomize` aceitavam a memória só em `Mi` e `Gi` (ADR 0302). O Kubernetes aceita também:
- os outros sufixos binários (`Ki`, `Ti`);
- os decimais (`k`, `M`, `G`, `T`), comuns em manifestos copiados de outras fontes e nas cotas de muitos provedores.

Quem tinha um `memory: 2G` no manifesto anterior não conseguia passar o mesmo valor ao `rors`, e trocá-lo por `2Gi` muda a memória em 7%. O ADR 0302 deixou essas unidades de fora.

## Decisão

1. **A memória aceita os oito sufixos do Kubernetes:**
   - binários: `Ki`, `Mi`, `Gi` e `Ti`;
   - decimais: `k`, `M`, `G` e `T`.

   O valor vai ao manifesto como foi escrito (`memory: 500M`).
2. **A conta é em bytes.** Os limites continuam de 1Mi a 1024Gi, agora medidos em bytes:
   - `1000k` fica abaixo de 1Mi e é recusado;
   - `1099G` cabe em 1Ti;
   - `1100G` passa e é recusado.

   O pedido acima do limite continua recusado: `memory=1Gi,memory-limit=1G` sai com código 1, porque 1Gi é maior que 1G.
3. **O número sem sufixo continua recusado,** embora o Kubernetes o leia em bytes: um `memory=128` é quase sempre um `128Mi` esquecido, e 128 bytes não sobem um processo. Também ficam de fora:
   - `m` na memória;
   - as potências `e` (`1e9`);
   - os sufixos em minúsculas (`1g`) e os de outras ferramentas (`1Mb`).
4. **O número continua de 1 a 6 dígitos,** sem fração e diferente de zero, e a CPU não muda.
5. **Fora deste incremento:** o limite de CPU. O ADR 0302 o deixou de fora de propósito: ele estrangula o processo mesmo com o nó ocioso, e só um caso medido justificaria a opção.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Converter para `Mi` no manifesto | O valor do manifesto deixaria de ser o que a pessoa escreveu, e o arredondamento mudaria a memória |
| Aceitar o número sem sufixo, em bytes, como o Kubernetes | O erro comum (`128` no lugar de `128Mi`) passaria a gerar um manifesto que não sobe |
| Uma crate de quantidades do Kubernetes | Uma dependência para oito sufixos e uma multiplicação |

## Consequências

- **Positivas:**
  - um valor decimal de outro manifesto passa ao `rors` sem conversão.
- **Negativas:**
  - os dois sistemas convivem, e `1G` é menor que `1Gi`. A recusa do pedido acima do limite pega a troca no lugar em que ela quebraria o `apply`.

## Verificação

- **Testes unitários** (`rors-cli/src/k8s.rs`):
  - `memory_takes_the_binary_and_decimal_units_of_kubernetes` confere:
    - `500M` e `1G` no manifesto;
    - `1024Ki`, `2000k`, `1G` com limite `1Gi`, `1Ti` e `1099G` aceitos;
    - `1Gi` acima de `1G` recusado;
  - `resources_set_the_requests_and_the_memory_limit_of_the_web_and_of_every_worker` passa a recusar `1g`, `1Mb`, `2Ti`, `1100G`, `1023Ki` e `999k`.
- **Num projeto gerado:**
  - `rors deploy k8s --eject kustomize --web-resources memory=500M,memory-limit=1G` escreveu no `deployment-web.yaml`:
    ```yaml
              resources:
                requests:
                  cpu: 100m
                  memory: 500M
                limits:
                  memory: 1G
    ```
  - `--web-resources memory=1Gi,memory-limit=1G` saiu com código 1: `✗ --web-resources \`memory=1Gi,memory-limit=1G\`: o pedido de memória (1Gi) passa do limite (1G); suba também o memory-limit`;
  - `--web-resources memory=128` saiu com código 1 e a mensagem com as unidades. Nos dois casos, nenhum arquivo foi escrito.
- **Provas de falha:** os testes quebram com cada defeito injetado:
  - só `Mi` e `Gi`, como antes;
  - sem o mínimo de 1Mi;
  - `G` contado como `Gi`;
  - o número sem sufixo aceito.
