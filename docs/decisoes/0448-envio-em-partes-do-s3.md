# 0448. Envio em partes no serviço `s3`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0443](0443-servico-s3.md), [ADR 0444](0444-leitura-do-s3-em-streaming.md), [ADR 0442](0442-assinatura-sigv4-propria.md), [ADR 0433](0433-gravacao-em-streaming-no-storage.md), [ADR 0438](0438-upload-multipart.md)

## Contexto

O `put_stream` e o `put_upload` do serviço `s3` juntavam o arquivo inteiro na memória antes do `PUT`, até `storage.max_object_bytes` ([ADR 0443](0443-servico-s3.md)). O motivo era que o `PUT` assinado precisa do tamanho e do SHA-256 antes de enviar. Com um limite alto, poucos uploads simultâneos bastavam para esgotar a memória do processo.

O S3 e os compatíveis (R2, MinIO, Tigris) oferecem o envio em partes (*multipart upload*):

1. abrir o envio (`POST ?uploads`);
2. mandar cada parte (`PUT ?partNumber=N&uploadId=…`), com pelo menos 5 MiB cada, menos a última;
3. juntar as partes (`POST ?uploadId=…`), ou cancelar o envio (`DELETE ?uploadId=…`).

Cada parte tem tamanho e SHA-256 conhecidos, então continua sendo assinada como um `PUT` comum.

## Decisão

1. **O `put_stream` do `s3` grava em partes de `storage.s3.part_size` bytes**, com padrão de 8 MiB, faixa de 5 MiB (o mínimo do S3) a 512 MiB e conferência no boot (`RORS-STOR-001`).
   - Só uma parte fica na memória de cada vez. O acúmulo cresce em dobro, mas com a capacidade presa ao tamanho da parte, sem a sobra do crescimento (que chegaria a quase 2× a parte), e o resto do pedaço que cruza a fronteira passa para a parte seguinte sem cópia.
   - O prazo de cada parte é o maior entre `storage.s3.timeout` e o tempo de enviá-la a 1 MiB/s: uma parte de 512 MiB tem 512 s, e a padrão fica nos 30 s.
   - Um arquivo menor que uma parte vai num `PUT` só, como antes, sem as três requisições do envio em partes.
   - O `put_upload` usa o `put_stream` e ganha o mesmo comportamento.
2. **O objeto só aparece quando as partes são juntadas.** Até lá, o que existia em `key` continua intacto, como no `put` atômico do `disk`.
3. **Uma falha antes de juntar as partes cancela o envio** (`DELETE ?uploadId`), e o bucket apaga as partes já enviadas. Contam como falha:
   - a origem que falha no meio;
   - o limite de `storage.max_object_bytes`;
   - uma parte recusada;
   - o bucket que recusa juntar as partes.

   Se o próprio cancelamento falhar, isso vai para o log (`warn`): a gravação já falhou.
4. **Juntar as partes é o ponto sem volta.** Ao mandar o `POST ?uploadId`, o envio deixa de ser cancelável, porque o bucket pode já estar juntando, e um cancelamento poderia chegar depois de o objeto novo existir.
   - Só uma recusa explícita cancela: um status de erro, ou o `200` com um erro no corpo.
   - Sem resposta clara (prazo, conexão caída, corpo cortado), o erro é `RORS-STOR-004` com a ação "confirmar se gravou", e o envio não é cancelado. Quem chama sabe que o objeto pode ter sido gravado.
   - O prazo de juntar é de 15 minutos, porque com muitas partes o S3 pode levar minutos.
5. **Uma gravação abandonada antes de juntar também cancela.** É o caso do *future* descartado pelo timeout da requisição ou pelo cliente que desistiu. O envio aberto é um valor (`MultipartUpload`) cujo `Drop` agenda o cancelamento no runtime. Uma parte já em trânsito pode chegar depois do cancelamento, e a AWS avisa que às vezes é preciso cancelar mais de uma vez. Por isso, e para o caso de o processo morrer no meio, a documentação recomenda a regra de ciclo de vida `AbortIncompleteMultipartUpload` no bucket.
6. **O que vem do bucket não é confiado:**
   - o corpo das respostas do envio em partes é lido até 64 KiB;
   - o id do envio e o `ETag` de cada parte só são aceitos com caracteres ASCII visíveis, sem `<`, `>` e `&`, então vão para a consulta e para o XML sem escape;
   - um `200` com um erro no corpo ao juntar as partes, que o S3 pode responder, é falha;
   - um envio que passaria de 10 000 partes, o teto do S3, é recusado com os tamanhos em bytes. Com as faixas atuais (até 5 GiB por arquivo, partes desde 5 MiB), isso não acontece: são no máximo 1 024 partes.
7. **A consulta entra na assinatura SigV4.** A mesma função (`canonical_query`) monta a consulta assinada e a da URL, para as duas baterem sempre.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `UNSIGNED-PAYLOAD` com corpo em *streaming* num `PUT` só | O `PUT` simples exige `Content-Length`, que o *stream* não sabe antes do fim. |
| *Chunked signing* (`STREAMING-AWS4-HMAC-SHA256-PAYLOAD`) | Também exige o tamanho total antes, e nem todos os compatíveis o aceitam. |
| Partes em paralelo | Mais memória (uma parte por envio em andamento) e mais complexidade, para ganhar só em links muito rápidos. Fica para quando um caso real pedir. |
| Sempre em partes, mesmo para arquivos pequenos | Três requisições no lugar de uma para o caso mais comum, o de arquivos de poucos KiB. |
| Cancelar também quando juntar as partes não tem resposta clara | O bucket pode já ter juntado, e o cancelamento chegaria depois de o objeto novo existir: quem chama ouviria "nada foi gravado" com o objeto trocado. A revisão de segurança deste incremento apontou o caso. |
| Deixar só a regra de ciclo de vida limpar as partes | As partes ficam guardadas e cobradas até a regra rodar, que pode levar dias. O cancelamento imediato é o padrão seguro, e a regra fica como segunda proteção. |

## Consequências

- Gravar um arquivo de 1 GiB no `s3` ocupa a memória de uma parte (8 MiB por padrão), não a do arquivo.
- Um timeout ao juntar as partes deixa o resultado indeterminado: o erro diz "confirmar se gravou", e a aplicação que precisa de certeza consulta o objeto (`exists`, `open`) antes de reverter o registro.
- O aviso de memória do boot, para `storage.max_object_bytes` acima de 100 MiB, passa a falar só do `get`. Os downloads ([ADR 0444](0444-leitura-do-s3-em-streaming.md)) e as gravações não juntam o arquivo.
- A chave `storage.s3.part_size` entra em `KEY_DOCS`.
- O bucket falso dos testes passa a atender o envio em partes e a conferir a assinatura com a consulta. Os testes cobrem:
  - um arquivo de três partes;
  - uma parte exata;
  - um arquivo pequeno num `PUT` só;
  - a origem que falha, com a versão antiga preservada;
  - o `200` com erro ao juntar, que cancela;
  - a resposta cortada ao juntar, incerta e não cancelada;
  - a gravação abandonada antes de juntar, cancelada pelo `Drop`, e durante a junção, não cancelada;
  - a capacidade do acúmulo, que não passa de uma parte;
  - o prazo de cada parte;
  - a faixa de `part_size`;
  - a leitura do XML.

## Fora deste incremento

- URLs pré-assinadas para download (chegou no [ADR 0449](0449-urls-pre-assinadas-do-s3.md)) e envio direto do navegador ao bucket (chegou no [ADR 0453](0453-envio-direto-ao-bucket.md)).
- Reaproveitar conexões entre as operações (e entre as partes).
- Partes em paralelo.
- Ler o `get` aos pedaços.
