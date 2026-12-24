# 0438. Upload multipart (`Multipart`, `Part`, `Storage::put_upload`)

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0431](0431-armazenamento-de-arquivos.md), [ADR 0433](0433-gravacao-em-streaming-no-storage.md), [ADR 0437](0437-tipo-attachment-nos-geradores.md), [ADR 0139](0139-body-limit-por-action.md)

## Contexto

O `rors-storage` grava em *streaming* ([ADR 0433](0433-gravacao-em-streaming-no-storage.md)), mas uma action ainda não tinha como receber um arquivo de formulário HTML. Esses arquivos chegam em `multipart/form-data`. O tipo `attachment` dos geradores ([ADR 0437](0437-tipo-attachment-nos-geradores.md)) e o `scaffold` dependem desse caminho.

Ler `multipart/form-data` é parsing de entrada não confiável, com *boundaries*, cabeçalhos por parte e codificações. Escrever um parser próprio contraria a regra de segurança de não reinventar esse tipo de código. Em 2026-12-23, o mantenedor aprovou a crate `multer`, que é a base do `Multipart` do axum.

## Decisão

1. **A dependência vem pela feature `multipart` do `axum` no `rors-web`.**
   - Ela traz o `multer` 3.1, com MIT e `#![forbid(unsafe_code)]`, e por ele o `encoding_rs` 0.8, o `core_detect` 1.0 e o `multiversion_no_op` 1.0.
   - O `cargo deny check` passou com advisories, bans, licenças e fontes ok. A BSD-3-Clause do `encoding_rs`, que cobre os dados do padrão WHATWG, já está na lista permitida.
   - O agente `auditor-dependencias` aprovou com ressalvas, tratadas nos itens abaixo e nas consequências.
2. **O extrator `Multipart` envolve o do axum com o contrato do rors.**
   - As partes são lidas em ordem com `next_part()`, e o corpo nunca é juntado na memória.
   - Os erros saem em problem+json com códigos que já existiam:
     - `415` (`RORS-WEB-415`) para um corpo que não é multipart;
     - `400` (`RORS-WEB-400`) para um corpo malformado ou interrompido;
     - `413` (`RORS-WEB-413`) acima do limite de corpo.
   - Os limites são explícitos:
     - o corpo inteiro segue o `body_limit` da action ([ADR 0139](0139-body-limit-por-action.md)), que o `Multipart` do axum respeita pelo `DefaultBodyLimit`, com 2 MiB sem `body_limit`;
     - o formulário tem até 64 partes (`MAX_PARTS`), porque muitas partes pequenas são um vetor de consumo de CPU.
3. **`Part`: uma parte, com os dados do cliente tratados como não confiáveis.**
   - `file_name()` sai limpo pela mesma regra do `Download` (sem diretórios, sem controles, até 200 caracteres). Serve para mostrar ao usuário, nunca como caminho ou chave.
   - `content_type()` é a dica do cliente e não é conferido.
   - `text()` lê um campo de texto com até 64 KiB (`MAX_TEXT_PART_BYTES`), só em UTF-8.
   - Como `Stream` de `Result<Bytes, io::Error>`, a parte entrega o arquivo em pedaços. Um corpo acima do limite vira erro com `ErrorKind::FileTooLarge`.
4. **`Storage::put_upload(prefix, part) -> Result<Upload, AppError>`.**
   - Gera a chave `<prefix>/<uuid v7>`, que nunca deriva do nome enviado, e grava em *streaming* com `put_stream`. Valem os dois tetos: o `body_limit` da action e `storage.max_object_bytes`.
   - Devolve o `Upload`, com `key`, `size`, `file_name` e `content_type` e serializável em JSON, para a action gravar a chave no Record (`<campo>_key`).
   - Os erros:
     - `413` acima de qualquer limite, inclusive quando o corpo estoura no meio do arquivo;
     - `400` para upload interrompido;
     - `500` para falha do serviço ou prefixo inválido, com o `RORS-STOR-*` só no log.

     Em todos os casos, nada é gravado.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Parser próprio de multipart | É parsing de entrada hostil (*boundaries*, cabeçalhos, codificações), com risco de DoS e de leitura errada. O `multer` é maduro, sem `unsafe` e mantido pelo projeto Rocket. |
| `multer` direto, sem a feature do axum | Repetiria a integração com o corpo e com o `DefaultBodyLimit` que o axum já faz. Pela feature, o `body_limit` por action vale sem código novo. |
| Deixar a feature `multipart` opcional numa feature do `rors` | Esta foi a sugestão da auditoria para reduzir superfície. O custo líquido é de 4 crates pequenas, e todo app web acaba recebendo formulários. A feature pode virar opcional se o peso do grafo pesar. |
| Expor o `Multipart` do axum sem envolver | As rejeições do axum saem em texto puro, fora do problem+json, e sem limite de partes. O nome do arquivo também chegaria cru. |
| Chave derivada do nome enviado | O nome vem do cliente, então abre colisão, sobrescrita e caracteres hostis. O UUID v7 sob um prefixo da aplicação não depende dele. |

## Consequências

- Uma action recebe arquivos de formulário e os grava no storage com a memória limitada a um pedaço por vez.
- O teste de ponta a ponta no hello cobre:
  - o upload com nome hostil;
  - os dois limites de tamanho;
  - o corpo `415`;
  - as 65 partes;
  - o corpo cortado.

  O estouro do limite no meio do arquivo é coberto por teste unitário com pedaços que chegam aos poucos. É assim que o `multer` lê da rede: ele lê adiante só o que já chegou.
- O `TestApp` entrega o corpo inteiro de uma vez. Por isso, em teste de ponta a ponta, o limite estoura já no `next_part`, e a resposta é a mesma: `413`.
- Pontos a acompanhar, apontados pela auditoria: a linha `multer` 4 (hoje em `rc`) e o `core_detect`, sem release desde 2021, mas estável e usado só em x86. A revisão fica para 2027-06.

## Fora deste incremento

- O `Multipart<T>` tipado e validado previsto no [docs/08](../08-sistema-web.md).
- O `scaffold` com campo de upload para `attachment` (chegou no [ADR 0440](0440-upload-no-scaffold.md)).
- A conferência do tipo real do arquivo pelo conteúdo (*magic bytes*) (chegou no [ADR 0456](0456-tipo-do-arquivo-pelo-conteudo.md)).
