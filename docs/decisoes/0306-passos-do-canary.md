# 0306. Passos do canary configuráveis

- **Status:** Proposta
- **Data:** 2026-12-10
- **Autores:** @edinaldo-novti
- **Relacionados:** [docs/11](../11-deploy.md), [ADR 0237](0237-canary-com-argo-rollouts.md)

## Contexto

Com `--rollouts`, o `rors deploy k8s --eject kustomize` faz do web um `Rollout` do Argo Rollouts em canary: a versão nova recebe 20% das réplicas, depois 50%, com 5 minutos de pausa em cada passo, enquanto a análise dos SLOs roda ao fundo (ADR 0237). Um app com pouco tráfego precisa de pausas mais longas para a análise ver erros. Um app crítico quer começar com 5% ou 10%. Para mudar, era preciso editar o YAML gerado, e o ADR 0237 deixou os passos e as pausas de fora.

## Decisão

1. **`--canary-steps <peso>:<pausa>,…`**, como `10:5m,25:10m,50:10m`, troca os passos do canary: cada par vira um `setWeight` e um `pause`, na ordem. O comentário do `Rollout` diz os pesos. Sem a opção, continua `20:5m,50:5m`.
2. **Só junto do `--rollouts`.** A CLI recusa a opção sem ele (código 2, pelo clap), e o gerador também recusa.
3. **O valor é conferido antes de qualquer arquivo:**
   - de 1 a 10 passos;
   - pesos de 1 a 99, sempre crescentes. O 100% é o fim do `Rollout`, depois do último passo, e um peso que desce ou se repete seria um passo sem efeito ou uma volta parcial que o canary não quer;
   - pausas de 1 minuto a 24 horas, em `s`, `m` ou `h`. Abaixo de 1 minuto, o intervalo da análise, um passo terminaria sem nenhuma medição;
   - só dígitos, sem espaço, fração ou sinal.

   Um valor inválido sai com código 1 e uma mensagem que diz o formato e os limites.
4. **A análise não muda:** começa no primeiro passo (`startingStep: 1`) e roda até o fim.
5. **Fora deste incremento:**
   - a pausa sem prazo (`pause: {}`), que espera a promoção manual (chegou no [ADR 0312](0312-pausa-manual-no-canary.md));
   - a divisão do tráfego pelo Ingress, pelo Gateway API ou por uma malha de serviço;
   - o blue/green do Argo Rollouts.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Duas opções, `--canary-weights` e `--canary-pause` | Uma pausa só para todos os passos; o caso comum é pausar mais nos passos maiores |
| Aceitar a pausa sem prazo | A troca ficaria parada até alguém promover; pede um desenho próprio, com o comando de promoção |
| Aceitar o peso 100 no fim | É o que o `Rollout` já faz depois do último passo; o passo seria uma pausa com a versão velha sem réplicas |

## Consequências

- **Positivas:**
  - o ritmo do canary sai do gerador, sem editar o YAML depois.
- **Negativas:**
  - um canary com muitos passos longos deixa o deploy aberto por horas; o teto de 24 horas por passo limita, mas não impede.

## Verificação

- **Teste unitário** (`rors-cli/src/k8s.rs`): `canary_steps_set_the_weights_and_the_pauses_of_the_rollout` confere:
  - os passos e o comentário com três pesos;
  - um passo só, nos limites (99 e 86400s);
  - o padrão sem a opção;
  - dez passos aceitos;
  - dezenove valores recusados, também o décimo primeiro passo;
  - a recusa sem `--rollouts`.
- **Num projeto gerado** com um `config/slo.toml`, `rors deploy k8s --eject kustomize --rollouts --prometheus http://prometheus.monitoring:9090 --canary-steps 10:5m,25:10m,50:10m` gravou:
  ```yaml
        steps:
          - setWeight: 10
          - pause: {duration: 5m}
          - setWeight: 25
          - pause: {duration: 10m}
          - setWeight: 50
          - pause: {duration: 10m}
  ```
  O comentário dizia "a versão nova recebe 10%, 25% e depois 50%", e os YAML gerados foram lidos sem erro. Sem `--rollouts`, a opção saiu com código 2; com `50:5m,20:5m`, com código 1 e a mensagem, sem criar arquivos.
- **Provas de falha:** o teste quebra com cada defeito injetado:
  - os passos fixos;
  - o peso repetido aceito;
  - a pausa abaixo de 1 minuto aceita;
  - sem o teto de passos;
  - o peso 100 aceito;
  - o comentário fixo;
  - a opção aceita sem `--rollouts`;
  - a hora lida como minuto.
