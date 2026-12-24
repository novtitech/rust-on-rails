# 0437. Tipo de campo `attachment` nos geradores

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0418](0418-tipo-uuid-nos-geradores.md), [ADR 0004](0004-records-e-changesets.md)

## Contexto

O [docs/07](../07-cli.md) prevê o tipo de campo `attachment` nos geradores, ligado ao `rors-storage`. Até aqui, `photo:attachment` era recusado com a dica de guardar o caminho em `string`. Agora o `rors-storage` existe ([ADR 0431](0431-armazenamento-de-arquivos.md)), com a `StorageKey` como único endereço de um arquivo.

Um Record que referencia um arquivo precisa guardar a chave e garantir que ela é válida. Uma chave inválida gravada no banco só falharia mais tarde, na hora do download.

## Decisão

1. **`<nome>:attachment` vira a coluna `<nome>_key`.**
   - A coluna é uma `string` de até 512 bytes, o `MAX_KEY_BYTES` da `StorageKey`.
   - No Record e no changeset, o campo é `String`, ou `Option<String>` com `:null`.
   - O sufixo `_key` segue o `_id` das referências: o nome da coluna diz o que ela guarda.
   - `default=` não vale para `attachment`.
2. **O changeset confere a chave.** O campo recebe `#[validate(custom = rors::storage::StorageKey::check)]`. A função nova `StorageKey::check(&str) -> Result<(), String>` usa as mesmas regras de `StorageKey::new`, e a mensagem diz o problema sem repetir a chave. Uma chave inválida dá `422` no campo e nunca chega ao banco. O [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md) troca essa conferência por `StorageKey::check_in`, que também prende a chave ao prefixo `<tabela>/<campo>/`.
3. **Factory e testes gerados usam chaves válidas.**
   - A factory gera `"<nome>/{n}.bin"`, uma chave única por linha. Ela não cria o arquivo no storage.
   - O teste do `generate api` manda `"arquivos/exemplo.pdf"`. O `generate api` reconhece a coluna pelo `StorageKey::check` no changeset. Desde o [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md), as chaves ficam em `<tabela>/<campo>/`.
4. **O `scaffold` recusa `attachment` por enquanto.** O formulário de um arquivo é um campo de upload, e o upload multipart ainda não existe. Uma caixa de texto pedindo a chave seria inútil numa tela. A mensagem indica `rors generate resource`, em que a action recebe a chave de um arquivo já gravado, ou gerar sem o campo. A recusa sai quando o upload chegar.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Campo do tipo `StorageKey` no Record | Exigiria implementar os traits do `sqlx` para a `StorageKey`, o que liga o `rors-storage` ao `rors-record`. A `String` conferida no changeset dá a mesma garantia na escrita sem esse acoplamento. A leitura usa `StorageKey::new(&record.contract_key)?`. |
| Coluna com o nome do campo, sem sufixo | `contract: String` esconde que o valor é uma chave, e não o arquivo nem uma URL. O sufixo repete a convenção das referências. |
| `scaffold` com caixa de texto para a chave | Geraria uma tela que ninguém consegue usar, porque o usuário final não conhece chaves do storage. |
| Gravar o arquivo de exemplo na factory | A factory roda sem o serviço de storage (seeds, testes). A chave válida basta para os testes de contrato. |

## Consequências

- `rors g model/resource/api` com `attachment` gera código que passa no `rors verify` sem edição. O teste de ponta a ponta com `rors new --preset api`, `generate resource`, `generate api`, `db migrate`, `cargo test` e `rors verify` está no PR.
- A chave gravada é sempre válida para `StorageKey::new`.
- `StorageKey::check` entra na API pública.

## Fora deste incremento

- Upload multipart nas actions, com o `multer` aprovado (chegou no [ADR 0438](0438-upload-multipart.md)), e o `scaffold` com campo de upload (chegou no [ADR 0440](0440-upload-no-scaffold.md)).
- Apagar o arquivo do storage quando o Record é apagado (chegou no [ADR 0441](0441-arquivo-unico-e-descartado.md), no `scaffold`).
- Action de download gerada para o campo (chegou no [ADR 0440](0440-upload-no-scaffold.md)).
