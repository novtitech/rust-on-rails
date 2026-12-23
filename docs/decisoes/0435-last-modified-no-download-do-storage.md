# 0435. `Last-Modified` no download do storage

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md), [ADR 0342](0342-last-modified-no-download.md), [ADR 0330](0330-last-modified.md)

## Contexto

O `Storage::download` do [ADR 0434](0434-leitura-em-streaming-e-download-do-storage.md) envia o arquivo inteiro a cada requisição. O `Download::file` já põe o `Last-Modified` da data do arquivo ([ADR 0342](0342-last-modified-no-download.md)). Com `.revalidate()`, o middleware condicional ([ADR 0330](0330-last-modified.md)) responde `304` sem corpo quando o `If-Modified-Since` não é anterior a essa data. O download do storage não tinha a data, então não podia ser revalidado.

## Decisão

1. **`StoredFile::modified() -> Option<SystemTime>`.** É a data da última gravação:
   - no `disk`, é a data de modificação do arquivo aberto, lida pelo mesmo `fstat` do tamanho;
   - no `memory`, é a hora do `put` ou do `put_stream`, guardada junto do conteúdo.

   Como a gravação atômica cria um arquivo novo a cada `put`, a data muda a cada gravação.
2. **`Download::last_modified(LastModified)` no `rors-web`.** Põe o cabeçalho em qualquer `Download`, como o `Download::file` faz com a data do arquivo. O tipo `LastModified` já é público e é usado nas actions comuns.
3. **`Storage::download` preenche o `Last-Modified`.** O padrão continua `no-store`, e o middleware não revalida resposta `no-store`. O `304` só acontece quando a action escolhe `.revalidate()`, que deixa a cópia só no navegador (`private, no-cache`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| `ETag` em vez de `Last-Modified` | Para um download em *streaming*, o `ETag` precisaria de um checksum guardado por arquivo, porque o automático só cobre corpo de tamanho limitado em memória. Isso pede metadados por arquivo, que ainda não existem. O `Last-Modified` sai do sistema de arquivos sem custo. |
| Revalidar por padrão no download do storage | Arquivos do storage costumam ter dados do usuário. O padrão `no-store` não deixa cópia, e a revalidação é escolha explícita da action, como no `Download::file`. |
| Data com resolução abaixo do segundo | A data HTTP tem resolução de segundo. Duas gravações no mesmo segundo dão o mesmo `Last-Modified`, que é a limitação conhecida do cabeçalho. O `ETag` por checksum resolve esse caso quando os metadados existirem. |

## Consequências

- Downloads do storage repetidos com `.revalidate()` custam um `304` sem corpo enquanto o arquivo não mudar.
- `Download::last_modified` e `StoredFile::modified` entram na API pública.
- Ao reiniciar, o `memory` perde as datas junto com o conteúdo, como já era esperado dele.

## Fora deste incremento

- `ETag` por checksum guardado por arquivo, que resolve as gravações no mesmo segundo.
- Pedidos parciais (`Range` e `206`) (chegaram no [ADR 0436](0436-pedidos-parciais-no-download-do-storage.md)).
