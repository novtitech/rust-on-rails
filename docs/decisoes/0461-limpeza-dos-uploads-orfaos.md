# 0461. Limpeza dos uploads órfãos no scaffold

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0440](0440-upload-no-scaffold.md), [ADR 0441](0441-arquivo-unico-e-descartado.md), [ADR 0046](0046-jobs-agendados-cron.md), [ADR 0459](0459-upload-no-scaffold-com-dono.md), [ADR 0460](0460-listagem-por-prefixo-no-storage.md)

## Contexto

Com um campo `attachment`, o `scaffold` grava o arquivo antes do registro: a action de upload devolve a chave, e o formulário a manda junto com os outros campos ([ADR 0440](0440-upload-no-scaffold.md)). Sobram no storage, sem ninguém que os aponte:

- os arquivos enviados e nunca gravados num registro (o formulário abandonado, o envio repetido);
- os que o descarte depois de uma alteração ou exclusão não conseguiu apagar ([ADR 0441](0441-arquivo-unico-e-descartado.md)).

Esses arquivos não são servidos, porque o download lê a chave do registro. Mas ocupam espaço sem limite: qualquer um que pode enviar consegue encher o disco ou o bucket aos poucos. A listagem por prefixo ([ADR 0460](0460-listagem-por-prefixo-no-storage.md)) permite achá-los.

## Decisão

1. **O `scaffold` com `attachment` gera a limpeza em `<fatia>/jobs.rs`.**
   - `discard_orphan_<tabela>_files(ctx, now)` percorre o prefixo de cada campo (`storage.list`, 500 por página).
   - Os arquivos mais velhos que `<TABELA>_ORPHAN_AGE` (um dia) vão ao banco numa consulta `IN` sobre a coluna `<campo>_key`, com `with_deleted()`: com `soft_delete`, o registro apagado ainda pode voltar com o arquivo dele.
   - O que nenhum registro aponta sai com `storage.delete`. A função devolve quantos saíram de fato. Um arquivo que não sai não para os outros: o erro volta no fim, e o job tenta de novo.
   - Há uma função por campo (`discard_orphan_<tabela>_<campo>_files`), para nenhuma passar do limite de linhas do `rors verify`.
   - O job agendado `DiscardOrphan<Record>Files` (`#[job(cron = "17 4 * * *")]`, todo dia às 04:17 UTC) chama a função.
   - Com dono ([ADR 0459](0459-upload-no-scaffold-com-dono.md)), o prefixo do campo cobre a pasta de cada usuário.

2. **A idade, não só a ausência de registro, decide.** Um upload recente ainda pode estar a caminho do formulário. Um dia de prazo cobre o formulário deixado aberto. Um arquivo sem data (o serviço não informou) fica.

3. **Uma trava contra o storage de outro ambiente.**
   - A limpeza apaga o que o banco *dela* não conhece. Um banco vazio, restaurado de backup ou de outro ambiente (staging apontando para o bucket de produção, ou um desenvolvedor com o `s3` de produção e o worker no `serve`) veria todos os arquivos como órfãos.
   - Por isso, passados `<TABELA>_ORPHAN_GUARD` (100) arquivos antigos sem registro, se mais da metade dos arquivos antigos vistos não tem registro, a limpeza para com erro antes de apagar a página. A mensagem pede para conferir o ambiente. No pior caso, saem uns 100 arquivos antes da trava.
   - Quando os órfãos são esperados (um ataque que encheu o storage), aumente a constante.
   - A regra continua: cada ambiente precisa da própria pasta (`storage.root`) ou do próprio bucket.

4. **A fila de jobs é ligada quando falta.** `.jobs()` no `src/lib.rs` e a migration `create_rors_jobs`, como o `rors generate job` ([ADR 0050](0050-generate-job.md)). Um projeto que já tem a fila (com `generate auth`, por exemplo) não ganha outra. A CLI avisa que é preciso rodar `rors db migrate` e, em produção, o worker, e lembra a pasta de cada ambiente.

5. **O teste gerado prova as quatro partes:**
   - um arquivo sem registro em cada prefixo (na pasta de um usuário, com dono) fica enquanto é recente e sai depois do prazo;
   - o arquivo de um registro fica, por mais velho que seja;
   - o job roda da fila sem erro;
   - com mais de `<TABELA>_ORPHAN_GUARD` arquivos e nenhum registro, a limpeza para sem apagar nada.

6. **Controle total.** O prazo é uma constante no código da fatia, e o horário é o atributo `cron`. Para desligar a limpeza, apague o job, ou mude o `cron` para quando quiser.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um job do framework, no `rors-storage` | O framework não sabe que colunas apontam para cada prefixo. O gerador sabe, e o código gerado fica legível e editável na fatia |
| Apagar na hora o upload que não virou registro | Não há momento certo: o formulário pode ser enviado minutos depois, ou nunca |
| Guardar os uploads numa tabela (como o `active_storage_blobs` do Rails) | Uma tabela e uma escrita a mais em cada upload, só para saber o que a listagem já diz |
| Prazo configurável em `[storage]` | Cada recurso pode ter um prazo diferente. A constante na fatia é mais simples e está ao lado do código que a usa |
| `storage.delete` com `?` a cada arquivo | Um arquivo que não sai pararia a limpeza dos outros. O erro é guardado e volta no fim |
| `storage.discard`, que nunca falha | Contaria como apagado o que não saiu, e a falha ficaria só num `warn` por arquivo por dia, sem aparecer em `jobs failed` |
| Sem trava, só a documentação de um bucket por ambiente | Um erro de configuração apagaria todos os arquivos com mais de um dia, todo dia, sem aviso |
| Um limite fixo de arquivos apagados por execução | Só espalha a perda por vários dias. A proporção de órfãos distingue melhor o banco errado dos uploads abandonados |

## Consequências

- Todo projeto com `attachment` gerado passa a ter a fila de jobs. Em produção, o worker (`<app> worker`) precisa rodar, ou `jobs.worker_in_server` precisa estar ligado.
- Há uma corrida pequena. Um arquivo enviado há mais de um dia, gravado num registro entre a consulta e o descarte, sai mesmo assim. O registro fica apontando para um arquivo que não existe, e o download responde `404`. O prazo de um dia torna isso raro.
- A consulta `IN` tem no máximo 500 chaves por página, dentro do limite de parâmetros dos dois bancos.
- No `disk`, sem dono, os arquivos de um campo ficam numa pasta só, e cada página relê a pasta inteira ([ADR 0460](0460-listagem-por-prefixo-no-storage.md)). Com centenas de milhares de arquivos, a varredura pode passar do `jobs.timeout`, e cada nova tentativa recomeça do zero. Acima de 1 milhão, a listagem é recusada (`RORS-STOR-004`) e a limpeza deixa de rodar. Nenhum arquivo bom se perde por isso.

## Fora deste incremento

- Cota de arquivos por usuário.
- A mesma limpeza para os arquivos enviados pelo `generate api` (que ainda não gera upload).
- Métricas da limpeza (quantos descartados por execução) no painel dos jobs.
- Guardar o cursor entre execuções (ou continuar num job com `after`), e chaves em subpastas, para a limpeza escalar no `disk` com milhões de arquivos.
- Um `storage.prefix` por ambiente, como namespace dentro do mesmo bucket.
