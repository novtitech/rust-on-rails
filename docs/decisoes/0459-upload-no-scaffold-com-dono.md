# 0459. Upload no `scaffold` com dono

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0440](0440-upload-no-scaffold.md), [ADR 0454](0454-envio-direto-no-scaffold.md), [ADR 0071](0071-scaffold-com-dono.md), [ADR 0377](0377-scaffold-com-dono-le-pelo-escopo.md), [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md), [ADR 0441](0441-arquivo-unico-e-descartado.md), [ADR 0458](0458-tipos-aceitos-no-attachment.md)

## Contexto

O `scaffold --owner` gera Records que pertencem ao usuário logado. O dono vem da sessão, as leituras passam pelo escopo `<Record>Policy`, e o registro de outro usuário responde `404`. Até aqui ele recusava campos `attachment` ([ADR 0440](0440-upload-no-scaffold.md)). O gerador ainda não tinha uma resposta para a pergunta que o dono traz: de quem é o arquivo?

Sem dono, a coluna aceita qualquer chave do prefixo do campo (`<tabela>/<campo>/`, [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md)). Com dono, isso não basta. Quem soubesse a chave de um arquivo de outro usuário poderia gravá-la no próprio registro e baixá-lo pela action de download. A coluna única ([ADR 0441](0441-arquivo-unico-e-descartado.md)) só impede isso se o arquivo já estiver num registro. Um arquivo enviado e ainda não gravado, ou de um registro apagado com descarte que falhou, ficaria exposto. A chave é um UUID v7, difícil de adivinhar, mas chaves vazam: em logs, no histórico do navegador, em capturas de tela.

O [ADR 0454](0454-envio-direto-no-scaffold.md) deixou como pendência prender a chave a quem pediu o envio.

## Decisão

1. **Cada usuário envia para a própria pasta.**
   - Com dono, as actions de upload, de envio direto e de confirmação exigem login e usam o prefixo `<tabela>/<campo>/<id do usuário>`.
   - A confirmação de uma chave de outra pasta dá `422`, pelo `check_in` que o `finish_direct_upload` já faz.
   - Não há registro para a policy `manage_<record>` decidir. As três actions declaram `skip_authz = "cada usuário envia só para a própria pasta"`, como o cadastro com dono.
   - Qualquer conta logada pode enviar, e cada envio vale até `storage.max_object_bytes`. Por isso o upload e o começo do envio direto saem com `rate_limit = "30/min"` (por IP, [ADR 0141](0141-rate-limit-por-action.md)). Sem isso, o único freio seria o limite global de requisições. No `scaffold` sem dono, o upload passa pela policy gerada, que nega em produção até ser escrita, e não ganha o limite.

2. **O cadastro e a alteração só aceitam chaves da pasta do dono.**
   - A action gera `<tabela>_files_of(owner, &input)`, que confere cada `attachment` com `StorageKey::check_in(chave, "<tabela>/<campo>/<id>")` e responde `422` no campo para a chave de outra pasta.
   - No cadastro, o dono é o usuário logado. Na alteração, é o dono do registro, que a policy já garantiu ser o usuário logado.
   - A conferência vem depois das checagens de referência com dono. Assim, a referência a um registro de outro usuário continua respondendo `404`, como antes.
   - O `check_in` estático do changeset (`<tabela>/<campo>/`) continua como segunda barreira. A pasta do usuário fica dentro dele.
   - Como o `check_in` exige o `/` depois do prefixo, a pasta `notes/photo/1` não aceita uma chave de `notes/photo/12/`.

3. **Só o dono baixa.** O download lê o registro como a página de detalhe: pelo escopo do dono e pela policy. O arquivo de outro usuário responde `404`, sem revelar que o registro existe.

4. **A alteração e a exclusão descartam o arquivo substituído**, como no `scaffold` sem dono ([ADR 0441](0441-arquivo-unico-e-descartado.md)).

5. **A factory grava a chave na pasta do dono** (`notes/photo/{user_id}/{n}.png`). Assim, um registro de exemplo pode ser alterado sem trocar o arquivo.

6. **O `rors g api` recusa um Record com dono e arquivo.**
   - A API com dono reaproveita o `<Record>Input` do `actions.rs` e gravaria a chave sem conferir a pasta.
   - A recusa olha os campos do changeset, não o texto do `actions.rs`: um `attachment` acrescentado à mão, ou uma `<tabela>_files_of` renomeada, também conta.
   - A mensagem indica as actions do scaffold, ou chamar `<tabela>_files_of`, que é `pub(super)`, na action escrita à mão.

7. **O teste gerado prova as invariantes.**
   - Sem login, o upload dá `401`.
   - A chave começa com a pasta da Ana.
   - A Bia não confirma a chave da Ana (`422`) e não baixa o arquivo dela (`404`).
   - A Ana não grava um arquivo da pasta da Bia (`422` no campo), nem no cadastro nem na alteração.
   - Uma pasta que só começa como a da Ana (`<id>0/`) também é recusada.
   - Apagar o registro descarta o arquivo.
   - O corpo válido dos outros testes leva chaves da pasta da Ana (`valid_of(ana_id)`).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Uma tabela de uploads com o dono de cada chave | Um modelo e uma migration a mais por projeto, e uma consulta a cada gravação. A pasta no próprio caminho da chave dá a mesma garantia sem estado |
| Um token assinado no `DirectUpload` | Resolve só o envio direto. O multipart e a gravação no registro continuariam sem dono |
| Confiar na coluna única e na chave difícil de adivinhar | A coluna única não protege o arquivo enviado e ainda não gravado, nem o que sobrou de um descarte que falhou. A chave vaza |
| Conferir a pasta no changeset | O changeset não conhece o usuário logado. O dono chega pela action, com o `into_form(user.id)` |
| Gerar a API com dono chamando a conferência | Também mudaria o teste gerado da API, que hoje manda o corpo válido sem arquivo. Fica para um incremento próprio |

## Consequências

- O `scaffold --owner` aceita `attachment` e `attachment{png,jpeg}`, com o mesmo formulário e o mesmo envio direto do `scaffold` sem dono.
- As chaves gravadas com dono têm um nível a mais (`notes/photo/7/0193….png`). Uma chave gravada antes, fora da pasta, é recusada na próxima alteração do registro até o arquivo ser enviado de novo. Isso só acontece com dados inseridos à mão, porque o `scaffold --owner` não gerava upload.
- O id do usuário aparece no caminho da chave. Isso não é segredo: o próprio usuário já vê o `user_id` na resposta JSON do registro, e só o dono baixa.
- Qualquer usuário logado pode encher a própria pasta com arquivos que nunca grava num registro. O limite de corpo e o `storage.max_object_bytes` valem por arquivo, e o `rate_limit` limita o ritmo por IP. Uma cota por usuário e a limpeza dos enviados que nunca foram gravados ([ADR 0441](0441-arquivo-unico-e-descartado.md)) ficam para depois.
- A regra da pasta vale nas actions geradas, não no changeset. O `<Record>Form` continua aceitando qualquer chave sob `<tabela>/<campo>/`, e o changeset não tem uma validação do struct inteiro que conheça o `user_id`. Por isso um job, uma seed ou uma action escrita à mão que grave pelo `<Record>Form` precisa chamar `<tabela>_files_of`.
- Uma policy própria que deixe alguém além do dono alterar o registro (uma equipe ou um admin) esbarra na pasta do dono. A conferência usa o `user_id` do registro, então quem não é o dono não consegue trocar o arquivo (`422`). Isso falha fechado: para liberar, ajuste a action.

## Fora deste incremento

- A API com dono para Records com arquivo.
- Cota de arquivos por usuário e limpeza dos enviados que nunca foram gravados (a listagem chegou no [ADR 0460](0460-listagem-por-prefixo-no-storage.md)).
- A conferência da pasta no próprio changeset, com uma validação do struct inteiro.
- Limite de URLs de envio direto por usuário.
