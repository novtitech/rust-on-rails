# 0227. Imagem por digest no `rors deploy k8s`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0224](0224-deploy-k8s-kustomize.md), [docs/11 §Kubernetes](../11-deploy.md#kubernetes), [docs/09](../09-seguranca.md)

## Contexto

O `rors deploy k8s --eject kustomize` (ADR 0224) exige no `--image` uma tag fixa e recusa `latest` e o digest. Uma tag fixa ainda é um ponteiro: quem tem acesso de escrita ao registro pode publicar outro conteúdo com a mesma tag. O cluster passa então a rodar uma imagem que ninguém revisou. O digest (`sha256:…`) identifica o conteúdo exato. É a forma que as políticas de cadeia de suprimentos pedem, como as do SLSA e as de admissão que conferem assinaturas. A docs/11 deixava a imagem por digest como planejada.

## Decisão

1. **`--image` aceita `registro/app@sha256:<64 hex>`** e também `registro/app:tag@sha256:<64 hex>`.
   - Com o digest, a `kustomization.yaml` grava `digest: sha256:…` no transformador `images`, sem o `newTag`: a tag não decide nada quando há digest.
   - O comentário de troca da imagem passa a mostrar `kustomize edit set image <app>=<registro/app>@sha256:<digest>`.
2. **O digest é conferido na fronteira:** só `sha256:` seguido de exatamente 64 caracteres hexadecimais em minúsculas. Um digest curto, em maiúsculas, de outro algoritmo, repetido ou com caracteres fora do conjunto seguro é recusado com a mensagem que mostra as duas formas aceitas.
3. **`latest` só passa com digest:** sem digest, a regra da ADR 0224 continua (tag fixa, nunca `latest`); com digest, o conteúdo está fixado e a tag é ignorada.
4. **O padrão não muda:** sem `--image`, a imagem continua `<app>:<versão do Cargo.toml>`. O digest só existe depois do push, e o `rors deploy k8s` não consulta o registro.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Exigir o digest sempre | O digest só existe depois do push; para o primeiro deploy e para o desenvolvimento, a tag fixa basta |
| Consultar o registro para trocar a tag pelo digest | Rede e credenciais do registro num gerador de arquivos; o CI que faz o push já conhece o digest |
| Gravar a tag junto do digest | O kustomize e o kubelet usariam o digest de qualquer forma; a tag no arquivo só sugere um controle que não existe |
| Aceitar outros algoritmos | O OCI usa `sha256` na prática; aceitar outros abre caminho para entradas que ninguém confere |

## Consequências

- O CI que publica a imagem pode gerar os manifests com o digest do push, e o cluster roda exatamente aquele conteúdo.
- A ADR 0224 deixa de recusar o digest; a recusa de `latest` sem digest continua.
- O formato foi conferido como YAML. O `kustomize` não rodou no desenvolvimento deste incremento.
