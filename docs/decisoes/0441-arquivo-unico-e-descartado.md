# 0441. Arquivo de um `attachment` único por registro e descartado ao sair

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md), [ADR 0440](0440-upload-no-scaffold.md), [ADR 0395](0395-indice-unico-por-tenant.md)

## Contexto

Com o upload no `scaffold` ([ADR 0440](0440-upload-no-scaffold.md)), cada troca de arquivo e cada registro apagado deixavam o arquivo antigo no storage para sempre.

Apagar o arquivo junto com o registro só é seguro se nenhum outro registro apontar para ele. Até aqui, nada impedia que dois registros guardassem a mesma chave. O [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md) registrou essa limitação: quem conhece a chave do arquivo de outro registro do mesmo campo pode gravá-la no seu e baixar o arquivo. Com a limpeza, a mesma brecha passaria a apagar o arquivo alheio, bastando apagar o próprio registro.

## Decisão

1. **A coluna de um `attachment` é única.**
   - O gerador marca o campo como `uniq` por padrão. A migration cria a coluna com `.unique()`, ou o índice único nas outras formas.
   - Num Record com tenant, o índice único cobre a tabela inteira, e não o par organização e coluna: o storage não separa os tenants.
   - Gravar uma chave que já é de outro registro dá `409` ou `422`. A brecha do [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md) se fecha: a chave de um arquivo só serve ao registro que a gravou primeiro.
2. **`Storage::discard(&str)`.**
   - Apaga o arquivo sem devolver erro.
   - Uma chave inválida ou uma falha do serviço vão para o log (`warn`). O registro já foi gravado, e falhar depois não o desfaz.
   - O arquivo que sobrar não é servido por ninguém. Os projetos gerados não dependem de `tracing`; por isso o log fica no framework.
3. **O `scaffold` descarta o arquivo que sai do registro.**
   - O `update` guarda uma cópia do registro antes de gravar e, depois de gravar, chama `discard_replaced_<tabela>_files(&ctx, &before, Some(&registro))`. Essa função descarta cada chave que mudou, ou que virou `null` num campo opcional.
   - O `delete` apaga o registro e chama a mesma função sem o registro novo, descartando todos os arquivos.
4. **Teste gerado.**
   - O teste do `attachment` confere que a mesma chave não entra em um segundo registro.
   - Depois envia um segundo arquivo, troca a chave pelo `PATCH` e confere que o primeiro saiu do storage.
   - Por fim, apaga o registro e confere que o segundo também saiu.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Contar no banco quantos registros apontam para a chave antes de apagar | A contagem e a exclusão não são atômicas sem bloqueio, e a leitura do arquivo por outro registro continuaria possível. A coluna única resolve as duas coisas na gravação. |
| Apagar o arquivo antes de gravar o registro | Se a gravação falhar (`422`, `409`, banco fora), o registro fica apontando para um arquivo que não existe mais. |
| Devolver erro quando o descarte falha | O registro já mudou, e o cliente receberia um `500` por algo que deu certo. O arquivo órfão é inofensivo, e o log avisa. |
| Índice único por organização num Record com tenant | Duas organizações poderiam gravar a mesma chave, e uma apagaria o arquivo da outra. |
| Tabela de anexos com o dono de cada arquivo | Continua possível no futuro. A coluna única já dá a posse exclusiva sem outra tabela. |

## Consequências

- `Storage::discard` entra na API pública.
- Os testes gerados que criam mais de um registro com o mesmo corpo de exemplo recebem `409` se o corpo tiver um `attachment`. Os geradores atuais criam um registro por teste com o corpo de exemplo.
- Ficam órfãos os uploads nunca usados num registro e os arquivos cujo descarte falhou.
- O teste de ponta a ponta com o preset `api` (`generate resource`, `generate api`) e com o `fullstack` (`generate auth`, `generate scaffold`, `cargo test`, `npm run typecheck`, `rors verify`) está no PR.

## Fora deste incremento

- Limpeza periódica dos uploads órfãos (por idade e sem registro) (chegou no [ADR 0461](0461-limpeza-dos-uploads-orfaos.md), sobre a listagem do [ADR 0460](0460-listagem-por-prefixo-no-storage.md)).
- Descarte no `rors generate resource`, em que o projeto ainda não usa o storage.
- Upload no scaffold com dono (`--owner`) (chegou no [ADR 0459](0459-upload-no-scaffold-com-dono.md)).
