# 0460. Listagem por prefixo no storage

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0441](0441-arquivo-unico-e-descartado.md), [ADR 0443](0443-servico-s3.md), [ADR 0453](0453-envio-direto-ao-bucket.md), [ADR 0459](0459-upload-no-scaffold-com-dono.md)

## Contexto

O `rors-storage` grava, lê, confere e apaga um arquivo por chave, mas não sabe dizer quais arquivos existem.

Isso falta para limpar o que sobra:
- os uploads enviados e nunca gravados num registro;
- os arquivos que um descarte com falha deixou ([ADR 0441](0441-arquivo-unico-e-descartado.md));
- as pastas de cada usuário no `scaffold --owner` ([ADR 0459](0459-upload-no-scaffold-com-dono.md)).

Os três ADRs deixaram essa limpeza para depois, e ela começa por uma listagem.

## Decisão

1. **`Storage::list(prefixo, after, limite)` devolve uma página.**
   - A página (`Listing`) traz os arquivos sob `prefixo/` em ordem de chave, cada um com chave, tamanho e data da última gravação (`StoredEntry`).
   - Traz também `next`, o cursor da próxima página, ou `None` na última.
   - O prefixo `""` lista o serviço inteiro.
   - O limite vai de 1 a `MAX_LIST_PAGE` (1000, o máximo do S3). Um valor fora disso vira o mais próximo.

2. **O prefixo vale por segmento, e a ordem é a das chaves.**
   - `leases` lista `leases/…`, nunca `leases2/…`, como o `check_in` do [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md).
   - A ordem é a dos bytes da chave nos três serviços, a mesma do S3. Por isso o cursor é a última chave devolvida, e a próxima página começa depois dela.

3. **No `s3`, a listagem é o `ListObjectsV2`.**
   - A consulta é `list-type=2`, com `prefix` (com a barra), `start-after` e `max-keys`, assinada como as outras requisições, na raiz do bucket.
   - A consulta pede `encoding-type=url`. A chave volta codificada (`%XX`, e `+` para espaço) e é decodificada antes de virar cursor. Sem isso, um objeto com `&` no nome viria como `&amp;`, e o `start-after` seguinte devolveria o mesmo objeto para sempre.
   - A resposta é lida até 2 MiB, dentro do prazo do serviço. Um XML sem chave ou sem tamanho legível dá `RORS-STOR-004`.
   - A resposta não é confiável, nem no sentido:
     - a página tem no máximo `limite` itens (o excesso vira próxima página);
     - só entram chaves sob o prefixo e depois do cursor;
     - o cursor precisa avançar e caber em 1024 bytes. Senão, `RORS-STOR-004`, em vez de uma varredura que não termina.
   - A página do S3 pode trazer objetos cujas chaves não são `StorageKey`: a área dos envios diretos pendentes (`.rors-uploads/`, [ADR 0453](0453-envio-direto-ao-bucket.md)) ou um objeto gravado fora da aplicação. Esses ficam fora da página, mas o cursor avança sobre eles. Por isso uma página pode vir vazia e ainda ter `next`: a varredura termina pelo `next`, nunca pela página vazia.

4. **No `disk`, a listagem percorre a pasta do prefixo.**
   - Os links simbólicos dentro da pasta não são seguidos: um link para fora da raiz não expõe nada. O caminho até a pasta do prefixo segue links, como o `get`.
   - Uma pasta cujo nome não forma chave (`.rors-tmp/`) não é visitada, e um nome que não é UTF-8 fica de fora.
   - O `read_dir` não tem ordem, então cada página percorre a árvore do prefixo, mas só guarda as `limite` menores chaves depois do cursor (um heap). A memória e as consultas de tamanho ficam proporcionais à página.
   - Uma pasta cujas chaves ficam todas antes do cursor, ou todas depois da maior chave guardada com a página cheia, não é visitada.
   - Acima de 1 milhão de entradas percorridas (`MAX_LIST_SCAN`), a listagem é recusada com `RORS-STOR-004` e a mensagem pede prefixos menores, em vez de consumir tempo sem fim.
   - Um arquivo apagado durante a listagem só fica de fora, e um prefixo que é um arquivo dá página vazia, como nos outros serviços.

5. **No `memory`, a listagem filtra o mapa**, que já está em ordem de chave.

6. **A falha do serviço é `RORS-STOR-004`, como as outras.** As variantes novas `StorageError::List` e `StorageError::ListTooLarge` dizem o prefixo, nunca o caminho no disco. Um prefixo fora do formato de chave, ou um cursor acima de 1024 bytes, é `RORS-STOR-002`.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Um `Stream` de todos os arquivos | Uma varredura longa seguraria a conexão com o bucket entre os itens e não retomaria de onde parou. A página com cursor pode continuar em outra execução de um job |
| O `ContinuationToken` do S3 como cursor | Não tem equivalente no `disk` e no `memory`. A última chave dá o mesmo resultado nos três, e o S3 aceita `start-after` |
| Um cursor opaco (tipo próprio) | O cursor precisa sobreviver entre execuções de um job, guardado como texto. Um `String` com tamanho limitado basta |
| Seguir links simbólicos no `disk` | Um link dentro da raiz exporia arquivos de fora dela |
| Guardar todos os arquivos da pasta e ordenar, no `disk` | A memória e as consultas de tamanho cresceriam com a pasta, não com a página. O heap das `limite` menores chaves dá o mesmo resultado |
| Ler a chave do XML sem `encoding-type=url` e decodificar as entidades | Também funcionaria para `&`, mas não para caracteres de controle, que o XML não representa. É a forma que a AWS recomenda |
| Abrir as pastas com `openat` (sem seguir link em nenhum passo) | Exigiria uma dependência nova (como `cap-std`). Quem troca uma pasta por link no meio da listagem já tem escrita no volume e domina o storage, assim como no `get` |

## Consequências

- A limpeza de órfãos pode ser escrita sobre a listagem: listar um prefixo, comparar com as chaves do banco e apagar o que ficou para trás.
- O `Signed` do cliente S3 passa a aceitar a raiz do bucket (`key: None`). O caminho assinado é `/` com o bucket no host e `/<bucket>` com `path_style`.
- O bucket falso dos testes passa a ler a consulta decodificada, como o S3. Antes, só valores sem caracteres especiais (`uploadId`) funcionavam.

## Fora deste incremento

- O `memory` percorre o mapa desde o começo a cada página. Ele só existe em `development` e `test`.

- A limpeza dos uploads órfãos em si: um job gerado pelo `scaffold`, que lista o prefixo de cada `attachment`, compara com a coluna e apaga os mais velhos que um prazo (chegou no [ADR 0461](0461-limpeza-dos-uploads-orfaos.md)).
- Listar só um nível (com `delimiter`), como pastas.
