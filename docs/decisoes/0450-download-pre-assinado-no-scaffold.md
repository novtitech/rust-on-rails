# 0450. Download pré-assinado no `scaffold`

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0449](0449-urls-pre-assinadas-do-s3.md), [ADR 0440](0440-upload-no-scaffold.md), [ADR 0444](0444-leitura-do-s3-em-streaming.md)

## Contexto

O `scaffold` gera, para cada campo `attachment`, a action `GET /<recurso>/{id}/<campo>`, que serve o arquivo com `download_range` ([ADR 0440](0440-upload-no-scaffold.md)). Com o serviço `s3`, isso faz todo download passar pela aplicação: ela lê do bucket e repassa ao navegador, ocupando conexão e banda durante a transferência inteira.

O [ADR 0449](0449-urls-pre-assinadas-do-s3.md) criou `presigned_download`. A função devolve a URL assinada no `s3` e `None` no `disk` e no `memory`, para que a mesma action funcione nos três serviços. O ADR deixou para depois um atalho e o uso no `scaffold`, "se o padrão se repetir nos geradores". O `scaffold` é justamente esse caso.

## Decisão

1. **A action de download gerada redireciona no `s3`.** Ela chama `presigned_download(&key, &filename, Duration::from_secs(300))`:
   - com `Some(url)`, responde `Redirect::to(&url)` (`303`), e o navegador baixa direto do bucket;
   - com `None` (`disk` e `memory`), serve com `download_range`, como antes.

   O tipo de retorno passa de `Result<Download>` a `Result<Response>`.

2. **O código fica à vista, sem atalho no framework.**
   - O `if let Some(url)` fica no arquivo gerado. Quem lê a action vê que o arquivo pode sair do bucket, e quem não quer o redirecionamento apaga três linhas.
   - O `Download::redirect` e outros atalhos continuam fora: um segundo gerador que repita o padrão justificaria um.

3. **Prazo de 5 minutos, escrito na chamada.** É suficiente para o navegador seguir o redirecionamento e começar o download, que continua depois do prazo, porque a assinatura vale só para o início da requisição. É também curto o bastante para um link copiado do histórico perder a validade logo.

4. **O acesso não muda.**
   - A action continua com o mesmo acesso da página Show gerada: o registro é buscado com `find` antes da URL ser gerada.
   - Quem restringir a leitura na action restringe também a URL, porque ela só nasce depois da conferência.

5. **`Response` entra no `rors::prelude`**, ao lado de `Html`, `IntoResponse` e `Redirect`, para o código gerado não depender do `axum` diretamente.

6. **O link "Baixar" da página Show não muda.** Ele é um `<a href>`, e o navegador segue o `303` para outra origem sem precisar de CORS no bucket.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Manter o `download_range` no `scaffold` | Os downloads continuariam passando pela aplicação em produção, que é onde o `s3` é usado. |
| Um método `Storage::serve` que já decide entre redirecionar e servir | Esconde de quem lê a action que o arquivo pode sair de outro servidor. O [ADR 0449](0449-urls-pre-assinadas-do-s3.md) já recusou essa opção pelo mesmo motivo. |
| Uma chave de configuração para ligar o redirecionamento | O código é do projeto: tirar três linhas desliga. Uma chave a mais seria configuração para algo que o próprio código já decide. |
| Prazo maior (1 hora) | Não ajuda o download, que já começou, e aumenta o tempo em que um link copiado funciona. |

## Consequências

- Em produção com `s3`, os downloads do `scaffold` saem do bucket; a aplicação só assina.
- O `Range`, o `Last-Modified` e o `ETag` passam a ser os do bucket quando o serviço é `s3`.
- Os testes gerados rodam com o `memory` e continuam passando pelo `download_range`.
- Os projetos já gerados não mudam: a action está no código deles.

## Fora deste incremento

- O mesmo redirecionamento no `scaffold` com dono, que ainda recusa o campo `attachment`.
- O upload direto do navegador ao bucket (a API chegou no [ADR 0453](0453-envio-direto-ao-bucket.md), e o uso no `scaffold` no [ADR 0454](0454-envio-direto-no-scaffold.md)).
