# 0431. `rors-storage`: arquivos por chave validada, serviços `disk` e `memory`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0023](0023-mailer.md), [ADR 0426](0426-webhooks-enviados.md), [docs/03](../03-arquitetura-interna.md), [docs/17](../17-configuracao-e-modularidade.md)

## Contexto

O `rors-storage` está planejado no mapa de crates ([docs/03](../03-arquitetura-interna.md)) como o equivalente do Active Storage, com uploads, variantes de imagem, S3, GCS, Azure, disco e URLs assinadas. Outros recursos já dependem dele no desenho: o tipo de campo `attachment` dos geradores ([docs/07](../07-cli.md)), o *claim check* da mensageria ([docs/16](../16-mensageria.md)) e o storage compatível com S3 do deploy ([docs/11](../11-deploy.md)).

Hoje, quem quer guardar um arquivo grava direto no disco com `std::fs`. Isso traz três riscos:
- o caminho vem montado de entrada externa, o que abre *path traversal*;
- a gravação não é atômica, e quem lê pode ver o arquivo pela metade;
- nada limita o tamanho.

Todo o resto (uploads, variantes, S3) precisa antes de uma porta única, que é o que este incremento entrega.

## Decisão

1. **A crate `rors-storage` e a fachada `rors::storage`.** A ligação segue o padrão do mailer ([ADR 0023](0023-mailer.md)):
   - `.storage()` em `App::builder()` registra um gancho de boot que confere `[storage]` e insere um `Arc<Storage>` nos serviços;
   - nas actions e nos jobs, o acesso é por `ctx.storage()`, que vem de `CtxStorageExt`;
   - chamar `ctx.storage()` sem `.storage()` é bug do app, então entra em pânico com `RORS-STOR-005`, como `ctx.mailer()`.
2. **A chave é o único endereço (`StorageKey`).** Nenhuma API recebe caminho. A chave é formada por segmentos de `[A-Za-z0-9._-]` separados por `/`, com até 512 bytes. São recusados:
   - os segmentos vazios, `.` e `..`;
   - `/` no começo ou no fim;
   - o prefixo reservado `.rors`, onde ficam as gravações em andamento.

   A recusa é `RORS-STOR-002`, e a mensagem diz o problema sem repetir a chave, que pode vir de fora. Para chaves novas, `StorageKey::generate("prefixo")` gera `prefixo/<uuid v7>`.
3. **As operações.** São `put`, que devolve o tamanho gravado, `get`, que devolve `Option<Bytes>`, `exists` e `delete`, que devolve `false` se a chave não existia. Todas são assíncronas, para que um serviço remoto entre depois sem mudar a assinatura.
4. **O serviço `disk`, que é o padrão.**
   - **Um arquivo por chave** sob `storage.root`, que tem padrão `storage`. A raiz é relativa ao projeto ou absoluta, e `..` é recusado. O boot cria a pasta.
   - **Gravação atômica:** o arquivo é escrito em `<root>/.rors-tmp/<uuid>` e depois renomeado para o destino. Como `.rors-tmp/` está na mesma raiz, a renomeação acontece no mesmo sistema de arquivos. Quem lê vê o arquivo antigo inteiro ou o novo inteiro.
   - **Falha de I/O:** é `RORS-STOR-004`. A mensagem traz a ação, a chave e o tipo do erro, nunca o caminho no disco.
5. **O serviço `memory`.** Guarda os arquivos num mapa em memória e serve para testes. Fora de `development` e `test` ele é recusado no boot, porque perderia os arquivos ao reiniciar. A recusa falha fechada.
6. **O limite `storage.max_object_bytes`.**
   - O padrão é 25 MiB, e a faixa vai de 1 byte a 5 GiB.
   - O `put` acima do limite é recusado antes de gravar (`RORS-STOR-003`).
   - O `get` também recusa o arquivo acima do limite, conferindo o tamanho no disco antes de ler. Assim, um arquivo posto ali por fora não estoura a memória.
7. **Configuração.**
   - As três chaves entram em `KEY_DOCS`.
   - `[storage]` usa `deny_unknown_fields`, então uma chave com erro de digitação falha no boot.
   - Qualquer valor inválido também falha no boot, com `RORS-STOR-001`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| API que recebe `Path` e confina com `canonicalize` | O `canonicalize` exige que o caminho exista e é sensível a links simbólicos e a corridas. Com a chave validada, a recusa acontece por construção e não depende do disco. |
| Crate `object_store` (Apache Arrow) desde já | Ela traz S3, GCS e Azure, mas é uma dependência grande e nova, que pede aprovação. A porta própria permite adotá-la depois como um serviço a mais, sem mudar a API. |
| Gravar direto no destino com `tokio::fs::write` | Uma queda no meio da escrita deixa o arquivo truncado, e quem lê ao mesmo tempo vê parte dele. |
| `memory` liberado em qualquer ambiente | Seria um padrão que falha aberto, porque os arquivos somem no reinício sem aviso. |
| Sem limite de tamanho por padrão | Um único arquivo poderia esgotar o disco ou a memória, o que é um vetor de DoS. |

## Consequências

- Gravar, ler e apagar arquivos passa a ter uma porta segura por padrão. Uploads, variantes e serviços remotos entram por trás dela.
- O `get` carrega o arquivo inteiro na memória, limitado por `storage.max_object_bytes`. Leitura em *streaming* fica para quando houver download grande. Ela chegou no [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md).
- O `disk` não faz `fsync`. A renomeação garante que o arquivo nunca aparece pela metade, mas uma queda de energia logo após o `put` pode perder a gravação. Isso basta para arquivos de aplicação, e a durabilidade forte fica para os serviços remotos.
- Uma gravação interrompida por queda do processo pode deixar sobra em `.rors-tmp/`. Essa sobra não é visível por chave nenhuma. O boot passou a limpá-la depois de 24 horas ([ADR 0432](0432-limpeza-das-sobras-do-storage.md)).
- O hello não liga `.storage()`. Os testes de contrato ligam o serviço no próprio teste, com a raiz num diretório temporário.

## Fora deste incremento

- Upload multipart em actions: pede o crate `multer`, que precisa de aprovação (aprovado em 2026-12-23; chegou no [ADR 0438](0438-upload-multipart.md)).
- Serviços S3, GCS e Azure, e URLs assinadas para download direto (a assinatura SigV4, base do S3, chegou no [ADR 0442](0442-assinatura-sigv4-propria.md), e o serviço `s3`, no [ADR 0443](0443-servico-s3.md)).
- Variantes de imagem.
- O tipo de campo `attachment` nos geradores (chegou no [ADR 0437](0437-tipo-attachment-nos-geradores.md)).
- O *claim check* da mensageria.
- Leitura e escrita em *streaming* (a escrita chegou no [ADR 0433](0433-gravacao-em-streaming-no-storage.md), a leitura no [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md)).
- Limpeza das sobras de `.rors-tmp/` no boot (chegou no [ADR 0432](0432-limpeza-das-sobras-do-storage.md)).
- Metadados por arquivo: tipo de conteúdo e checksum.
