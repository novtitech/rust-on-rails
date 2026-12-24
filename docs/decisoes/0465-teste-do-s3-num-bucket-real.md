# 0465. Teste do `s3` num bucket real

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0442](0442-assinatura-sigv4-propria.md), [ADR 0443](0443-servico-s3.md), [ADR 0448](0448-envio-em-partes-do-s3.md), [ADR 0449](0449-urls-pre-assinadas-do-s3.md), [ADR 0453](0453-envio-direto-ao-bucket.md), [ADR 0460](0460-listagem-por-prefixo-no-storage.md)

## Contexto

O serviço `s3` do `rors-storage` assina as requisições com uma SigV4 própria (ADR 0442). Todos os testes dele rodam contra um bucket falso, um servidor HTTP no próprio teste que confere a assinatura com o mesmo algoritmo. Isso prova que o cliente e o bucket falso concordam entre si, mas não que um serviço real aceita o que o cliente manda. Uma diferença de interpretação, por exemplo:
- na codificação do caminho,
- nos cabeçalhos assinados,
- no `encoding-type=url` da listagem,
- nas condições da cópia (`x-amz-copy-source-if-match`),
- no `If-None-Match` do envio direto,

passaria nos testes e só apareceria em produção.

Não há como testar no S3 da AWS. O ambiente disponível é um Coolify local, onde dá para subir um serviço compatível com S3. O escolhido foi o SeaweedFS.

## Decisão

1. **Um teste opcional contra um bucket de verdade.** O `the_s3_service_works_against_a_real_bucket` roda quando `RORS_TEST_S3_ENDPOINT` está definida, com `RORS_TEST_S3_BUCKET`, `RORS_TEST_S3_ACCESS_KEY_ID` e `RORS_TEST_S3_SECRET_ACCESS_KEY`. `RORS_TEST_S3_REGION` (padrão `us-east-1`) e `RORS_TEST_S3_PATH_STYLE` (padrão `true`) são opcionais. Sem as variáveis, o teste passa sem rodar, como os do PostgreSQL com `RORS_TEST_POSTGRES_URL`. Com `RORS_TEST_REQUIRE_S3=1`, a falta delas é uma falha.
2. **O mesmo roteiro nos dois buckets.** O roteiro fica numa função (`bucket_contract`), rodada no bucket real e, em toda execução da suíte, no bucket falso. Assim, o roteiro não apodrece entre uma rodada no bucket real e a próxima. Ele cobre:
   - gravar, conferir, ler e abrir com o `Last-Modified`;
   - ler em pedaços e só um trecho com `Range`;
   - o envio em partes acima de 5 MiB;
   - a listagem em páginas de dois;
   - a URL pré-assinada de download, inclusive a recusa de uma URL com a chave trocada;
   - o envio direto com o tamanho errado recusado e o certo confirmado;
   - a remoção de tudo.
3. **Isolado e limpo.** Cada execução grava sob `rors-teste/<processo>-<instante>/` e termina apagando o que gravou. No fim, confere que a listagem do prefixo está vazia.
4. **Segredos fora do teste.** As chaves só entram pelo ambiente. As mensagens de falha nomeiam as variáveis, nunca os valores, e os erros do `rors-storage` já não mostram o segredo (há teste para isso desde o ADR 0443). A documentação pede que as chaves fiquem fora do repositório.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um teste separado em `tests/`, só com a API pública | A leitura de um trecho (`into_range`) e os auxiliares de corpo em pedaços são internos ao crate. Duplicá-los criaria um segundo roteiro, que divergiria do primeiro. |
| Subir o SeaweedFS (ou um MinIO) pelo próprio teste com Docker | Os testes do workspace não dependem de Docker, e o host já tem serviços demais. O bucket vem de fora, como o PostgreSQL. |
| Rodar no CI com um bucket de serviço | Exige um segredo no repositório e um serviço pago ou mantido; essa é uma decisão de quem administra o repositório. Fica para depois. |
| Confiar no bucket falso | Ele confere a assinatura com o mesmo código que a gera. Um erro de entendimento da especificação passaria nos dois lados. |

## Consequências

- Uma rodada com `RORS_TEST_REQUIRE_S3=1` contra o SeaweedFS (ou o R2, ou o MinIO) mostra se o serviço `s3` funciona num bucket real. O que o serviço não suportar aparece como falha nomeada no roteiro.
- O roteiro roda sempre no bucket falso, então uma mudança que quebre o caminho comum aparece na suíte normal, sem o bucket real.
- O teste das URLs pré-assinadas fala só `http://`, o que basta para um bucket local, como o do Coolify. Um endpoint `https://` falha nesse passo com uma mensagem que diz isso.

## Resultado da primeira rodada

Em 2026-12-24, contra o SeaweedFS 4.59 (`chrislusf/seaweedfs:4.59`, `weed server -s3`) no Coolify local, com o bucket no caminho e o endpoint `http://127.0.0.1:28333`, `RORS_TEST_REQUIRE_S3=1 cargo test -p rors-storage real_bucket` passou o roteiro inteiro, sem nenhuma correção no serviço `s3`:

```text
running 3 tests
...
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 70 filtered out; finished in 3.69s
```

O SeaweedFS aceitou a assinatura SigV4 própria, o envio em partes, a listagem com `encoding-type=url` e `start-after`, as URLs pré-assinadas (e recusou a de chave trocada com `403`, e o envio direto com outro tamanho também), o envio direto e a cópia da confirmação. O roteiro não confere se o serviço aplica as condições (`If-None-Match: *` no envio direto, `x-amz-copy-source-if-match` na cópia): um serviço que as ignorasse também passaria, e o `rors-storage` já foi desenhado para não depender delas (ADR 0453).

## Fora deste incremento

- Rodar o teste no CI.
- As URLs pré-assinadas por `https://` no teste.
- O mesmo teste para a fila e para o mailer contra serviços reais (SMTP).
