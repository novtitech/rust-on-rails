# 0439. Chave do `attachment` presa ao prefixo do campo

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0437](0437-tipo-attachment-nos-geradores.md), [ADR 0438](0438-upload-multipart.md), [ADR 0431](0431-armazenamento-de-arquivos.md)

## Contexto

No [ADR 0437](0437-tipo-attachment-nos-geradores.md), a coluna `<nome>_key` de um `attachment` era conferida por `StorageKey::check`, que só olha o formato. Qualquer chave bem formada passava, inclusive a de um arquivo que não é daquele campo: um relatório interno do app (`relatorios/mensal.csv`) ou o arquivo de outro Record.

Quando o download do campo existir, ele vai servir o arquivo da chave gravada no registro. Quem pode alterar o registro poderia então apontar a coluna para outro arquivo e baixá-lo. Esse é um caso de referência direta insegura a objeto (OWASP A01).

O upload grava cada arquivo numa chave nova sob um prefixo escolhido pelo app: `put_upload("prefixo", part)` gera `<prefixo>/<uuid v7>` ([ADR 0438](0438-upload-multipart.md)). Basta exigir que a chave da coluna fique sob o prefixo do upload daquele campo.

## Decisão

1. **`StorageKey::check_in(key, prefix) -> Result<(), String>`.**
   - Confere o formato, como `check`.
   - Exige que a chave comece por `prefix/` e tenha algo depois.
   - `leases/contractx/a.pdf` não passa por `leases/contract`, e o próprio prefixo também não.
   - O erro diz o prefixo esperado ("precisa ser um arquivo enviado em `leases/contract/`") e nunca repete a chave recebida.
2. **O prefixo de um `attachment` é `<tabela>/<campo>`.** `contract:attachment` em `Lease` aceita só chaves em `leases/contract/`.
   - O `Kind::Attachment` dos geradores carrega o prefixo, preenchido depois da leitura dos campos, como o nome dos enums.
3. **O changeset chama uma função gerada por campo.**
   - O `#[validate(custom = …)]` recebe só um caminho de função, sem argumentos. Por isso o `records.rs` ganha `fn contract_key_is_an_upload(key: &str) -> Result<(), String>`, que chama `StorageKey::check_in(key, "leases/contract")`.
   - O campo leva `#[validate(custom = contract_key_is_an_upload)]`.
   - O `generate api` reconhece a coluna pelo sufixo `_key_is_an_upload` no `custom`.
4. **Factory e testes seguem o prefixo.** A factory gera `"leases/contract/{n}.bin"`, e o teste do `resource` e do `generate api` manda `"leases/contract/exemplo.pdf"`.

O comportamento do [ADR 0437](0437-tipo-attachment-nos-geradores.md) muda antes de ser lançado: `StorageKey::check` continua público, mas os geradores deixam de usá-lo.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter `check` e conferir a chave no download | O valor errado já estaria no banco. Cada action de download teria de repetir a regra, e um esquecimento abre o arquivo. Conferir na escrita fecha a porta num lugar só. |
| Tabela de anexos com o dono de cada arquivo | Liga o upload ao Record e ao usuário, com migration e limpeza próprias. Resolve também a troca entre registros do mesmo campo, mas é um recurso inteiro. Fica para depois. |
| `custom = …` com argumentos na macro do changeset | Mudaria o contrato do `#[validate]` para um caso só. A função gerada tem uma linha e deixa a regra visível no código do app. |
| Prefixo só com o nome do campo (`contract/`) | Dois Records com um campo `contract` dividiriam o prefixo, e um aceitaria os arquivos do outro. |

## Consequências

- A coluna só aceita arquivos enviados ao upload do próprio campo. Uma chave de outro lugar dá `422` no campo e não chega ao banco.
- O teste de ponta a ponta com `rors new --preset api`, `generate resource` com dois `attachment`, `generate api`, `db migrate`, `cargo test` (com um teste à mão que manda `relatorios/mensal.csv` e recebe `422`) e `rors verify` está no PR.
- `StorageKey::check_in` entra na API pública.
- Limitação: dentro do mesmo campo, quem conhece a chave do arquivo de outro registro pode apontá-la no seu. A chave tem um UUID v7, com 74 bits aleatórios, e não aparece para quem não pode ver o registro. A tabela de anexos acima fecha esse caso. O [ADR 0441](0441-arquivo-unico-e-descartado.md) o fecha antes, com a coluna única.

## Fora deste incremento

- `scaffold` com campo de upload, action de upload e action de download geradas para o campo (chegou no [ADR 0440](0440-upload-no-scaffold.md)).
- Tabela de anexos com o dono de cada arquivo.
- Prefixo por tenant (`<tabela>/<org>/<campo>`) nos Records com `--tenant`.
