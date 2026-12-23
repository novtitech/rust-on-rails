# 0432. O boot do `disk` limpa as sobras antigas de `.rors-tmp/`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0038](0038-rors-proxy.md)

## Contexto

O serviço `disk` do `rors-storage` ([ADR 0431](0431-armazenamento-de-arquivos.md)) grava cada arquivo primeiro em `<root>/.rors-tmp/<uuid>` e depois o renomeia para o destino. Quando o `put` falha, o próprio `put` apaga o arquivo temporário. Já um processo que cai no meio da escrita (falta de energia, `kill -9`, OOM) deixa a sobra para trás.

Nenhuma chave alcança `.rors-tmp/`, porque o prefixo `.rors` é reservado. Por isso a sobra não aparece para o app, mas ocupa disco até alguém apagá-la à mão.

A raiz pode ser compartilhada. Na troca blue/green do `rors-proxy` ([ADR 0038](0038-rors-proxy.md)), o processo novo sobe enquanto o antigo ainda atende. Várias instâncias também podem usar o mesmo volume. Assim, um arquivo em `.rors-tmp/` pode ser a gravação em andamento de outro processo.

## Decisão

1. **A limpeza roda no boot.** Ao abrir o `disk`, o `rors-storage` apaga de `.rors-tmp/` os arquivos com modificação de 24 horas atrás ou mais (`STALE_TMP_AFTER`).
   - O limite é largo de propósito: nem o maior arquivo aceito, de 5 GiB, leva um dia para ser escrito.
   - As sobras recentes ficam, para não interromper a gravação de outro processo.
2. **Só arquivos, só nessa pasta e com teto.** Subpastas e qualquer coisa fora de `.rors-tmp/` não são tocadas. Cada boot examina no máximo 10 000 entradas (`MAX_TMP_SWEEP`), para que uma pasta enorme não atrase a subida; o que passar disso fica para o próximo boot.
3. **Melhor esforço.** Uma entrada que não pode ser lida ou apagada fica onde está e não impede o boot. Se algo foi apagado, sai no log um `info` com a contagem, sem caminhos nem nomes.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Apagar tudo de `.rors-tmp/` no boot | Quebraria a gravação em andamento de outro processo com a mesma raiz, como na troca blue/green ou em várias instâncias. |
| Chave de configuração para a idade ou para desligar a limpeza | Os arquivos dessa pasta são internos e não alcançáveis por chave, e 24 horas é seguro em qualquer caso. Uma chave seria superfície sem caso de uso. Pode entrar depois, se aparecer um. |
| Limpeza periódica num job | Exigiria jobs e banco para um serviço que hoje não depende deles. Como a sobra só nasce de queda de processo, o boot seguinte é o momento natural de limpá-la. |
| Comando `rors storage clean` | Depende de alguém lembrar de rodar. O boot cobre o caso sem esforço. |

## Consequências

- O disco não acumula sobras de quedas. Na pior hipótese, uma sobra dura até o primeiro boot depois de completar 24 horas.
- O boot faz uma leitura de diretório a mais, limitada a 10 000 entradas.
- O relógio do sistema entra na conta. Uma data de modificação no futuro (relógio adiantado) mantém o arquivo, ou seja, a dúvida resolve para o lado de não apagar.

## Fora deste incremento

- Idade configurável e comando manual de limpeza, se aparecer um caso de uso.
