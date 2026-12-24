# 0454. Envio direto ao bucket no `scaffold` e no `uploadFile`

- **Status:** Proposta
- **Data:** 2026-12-24
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0453](0453-envio-direto-ao-bucket.md), [ADR 0440](0440-upload-no-scaffold.md), [ADR 0450](0450-download-pre-assinado-no-scaffold.md), [ADR 0439](0439-chave-do-attachment-presa-ao-campo.md), [ADR 0269](0269-usuario-e-sair-no-layout.md)

## Contexto

O [ADR 0453](0453-envio-direto-ao-bucket.md) criou o envio direto do navegador ao bucket: `presigned_upload` devolve a URL do `PUT` para a área dos pendentes, e `confirm_upload` copia o arquivo para a chave final. Ninguém usava isso ainda. O `scaffold` com `attachment` continuava mandando todo arquivo pela action de upload multipart ([ADR 0440](0440-upload-no-scaffold.md)), e o `uploadFile` do `@rors/react` só sabia fazer esse envio.

Ligar o envio direto numa action pede três passos que é fácil errar:

- traduzir os erros do storage para a resposta: `413` acima do limite, e não `500`;
- conferir que a chave devolvida pelo cliente é do prefixo do campo antes de confirmar. Sem isso, a confirmação poderia ser usada para saber se existe um arquivo de outro campo e qual o tamanho dele;
- recusar campos desconhecidos no corpo JSON.

Os projetos gerados antes têm o `web/src/rors/upload.ts` do ADR 0440, sem o envio direto. O `scaffold` só criava esse arquivo quando ele faltava.

## Decisão

1. **Duas funções de action no `Storage`, como o `put_upload`.** Elas devolvem `AppError`, prontas para a action, e as duas valem em todo serviço:
   - `start_direct_upload(prefix, &UploadRequest, prazo) -> Result<Option<DirectUpload>, AppError>` chama o `presigned_upload` e responde `413` acima de `storage.max_object_bytes`. Um prefixo ou prazo inválido é erro do programa e dá `500`, com o `RORS-STOR-*` só no log. No `disk` e no `memory` devolve `None`.
   - `finish_direct_upload(prefix, &UploadConfirmation) -> Result<Upload, AppError>` confere a chave com `StorageKey::check_in(chave, prefix)` antes de tocar o serviço e então chama o `confirm_upload`. As respostas:
     - chave fora do prefixo ou do formato: `422` com o campo `key`, sem repetir a chave recebida;
     - arquivo ainda não enviado: `409`, e o cliente pode enviar e confirmar de novo;
     - arquivo acima do limite: `413`, e o pendente já foi apagado;
     - arquivo confirmado: o `Upload`, com o nome e o tipo vazios, porque o arquivo não passou pela aplicação.

2. **Corpos tipados.** `UploadRequest { file_name, size }` e `UploadConfirmation { key }` recusam campos desconhecidos (`deny_unknown_fields`) e vêm pela fachada `rors::storage`.

3. **Duas actions por `attachment` no `scaffold`, com a policy do upload.**
   - `POST /<recurso>/uploads/<campo>/direct` (`<tabela>.start_upload_<campo>`) devolve o `DirectUpload`, com URL de 5 minutos, ou `null`.
   - `POST /<recurso>/uploads/<campo>/confirm` (`<tabela>.finish_upload_<campo>`) devolve o `Upload` com a chave a gravar.

   Elas usam o prefixo `<tabela>/<campo>` que o changeset aceita ([ADR 0439](0439-chave-do-attachment-presa-ao-campo.md)). O teste gerado confere o `null` fora do `s3`, a confirmação de um arquivo enviado, o `422` de outra chave e o `409` de uma chave não enviada.

4. **O `uploadFile(route, file, direct?)` tenta o envio direto e cai para o multipart.** Com `direct = { start, finish }`, ele pede a URL. Com uma URL na resposta, faz o `PUT` no bucket com os cabeçalhos devolvidos e `credentials: "omit"`, sem cookie e sem o token contra CSRF, e confirma. Com `null`, envia à action multipart como antes. O formulário gerado passa as duas rotas, e o mesmo código serve no desenvolvimento (`disk`) e em produção (`s3`). Os erros voltam como mensagens do campo, e os de validação (`errors.key`) aparecem no lugar do `detail` genérico.

5. **O `upload.ts` antigo é trocado só enquanto intacto.** É o mesmo critério do `rors g auth` com o `AppLayout` ([ADR 0269](0269-usuario-e-sair-no-layout.md)):
   - o arquivo igual, byte a byte, ao do ADR 0440 (guardado em `templates/legacy/upload-0440.ts`) vira o atual;
   - um arquivo editado fica como está, e o formulário gerado chama o `uploadFile` sem `direct`, só pelo multipart, para o projeto seguir passando no `typecheck`;
   - um arquivo ausente é criado.

   O gerador não sobrescreve arquivos do projeto; esta é a exceção controlada que o `rors g auth` já usa, porque só troca um conteúdo que o projeto nunca mudou. O `--dry-run` mostra a troca. Com o arquivo editado, as actions `/direct` e `/confirm` são geradas mesmo assim, com a mesma policy, para servirem quando o projeto atualizar o `uploadFile`.

6. **Fora do `s3`, a confirmação não apaga nada.** No `disk` e no `memory` não há área dos pendentes, e a chave já é o arquivo final. O `confirm_upload` desses serviços apagava o arquivo acima do limite. Com a action `/confirm`, quem passa a policy de escrita apagaria um arquivo já confirmado, gravado antes de o operador baixar `storage.max_object_bytes`. Agora o arquivo é recusado (`413`) e fica, como a chave final no `s3`, e como o [ADR 0453](0453-envio-direto-ao-bucket.md) já descrevia ("só confere o arquivo"). A revisão de segurança deste incremento achou o problema, e um teste reproduz o caso.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Gerar o mapeamento de erros e a conferência do prefixo dentro de cada action | Repetiria em todo projeto o código que decide entre `413`, `409`, `422` e `500`. Esquecer o `check_in` passaria despercebido, e a confirmação viraria um jeito de sondar arquivos de outro campo. O `put_upload` já é a função de action sobre o `put_stream`; estas duas são a mesma camada sobre `presigned_upload` e `confirm_upload` |
| Uma action só, que decide entre a URL e o multipart pelo corpo | Misturaria JSON e `multipart/form-data` na mesma rota, com o `body_limit` de 26 MiB valendo para o pedido JSON |
| Sempre sobrescrever o `upload.ts` | Apagaria os ajustes do projeto; o gerador nunca sobrescreve um arquivo editado |
| Trocar o envio multipart pelo direto, sem alternativa | O `disk` e o `memory` não têm URL; o desenvolvimento e os testes ficariam sem upload |
| Uma função nova no TS (`uploadFileDirect`) | Duas funções para o mesmo fim; o parâmetro opcional mantém as chamadas antigas compilando |

## Consequências

- No `s3`, o arquivo do formulário gerado vai direto ao bucket, e a aplicação só assina a URL e confirma. No `disk` e no `memory`, nada muda para o usuário.
- Para o envio direto funcionar em produção, o bucket precisa da regra de CORS e da regra de ciclo de vida em `.rors-uploads/` ([docs/11](../11-deploy.md)). Sem a de CORS, o `PUT` do navegador falha, e o campo mostra "Não foi possível enviar o arquivo".
- A action multipart continua gerada: é a alternativa fora do `s3` e para projetos com `upload.ts` editado.
- As actions novas valem a policy das escritas, mas a chave ainda não fica presa a quem a pediu. Quem pode escrever e conhece a chave de um envio de outra pessoa ainda não confirmado pode confirmá-lo. A `/confirm` também diz se uma chave do prefixo existe (`200` com o tamanho, ou `409`). Isso não dá poder novo, porque o changeset já aceita qualquer chave do prefixo, e a chave tem um UUID v7, difícil de adivinhar.
- As duas funções somam API pública ao `rors-storage`, que já tinha o par `presigned_upload` e `confirm_upload`; a justificativa está na primeira linha da tabela de alternativas.

## Fora deste incremento

- Prender a chave a quem a pediu (chave assinada ou guardada na sessão) e o upload no scaffold com dono (chegou no [ADR 0459](0459-upload-no-scaffold-com-dono.md), pela pasta do usuário no caminho da chave).
- Limitar quantas URLs cada usuário pede.
- Envio em partes direto do navegador, para arquivos acima de 5 GiB.
- Barra de progresso no campo de arquivo (o `fetch` não informa o progresso do envio).
