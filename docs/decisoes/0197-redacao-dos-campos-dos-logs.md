# 0197. Redação dos campos sensíveis dos logs

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0191](0191-redacted-debug.md), [ADR 0152](0152-logs-tail.md), [docs/10](../10-observabilidade.md)

## Contexto

O `#[derive(RedactedDebug)]` (ADR 0191) protege os tipos: o `Debug` de um `User` não mostra o hash da senha. Um campo de log, porém, é escrito direto na chamada: `tracing::info!(password = %form.password, "..")` ou `token = %header` grava o valor no terminal, no coletor de logs e no buffer do painel, de onde o `logs_tail` do MCP o entrega a um agente. A docs/10 prevê a lista de nomes configurável e a redação dos campos dos logs estruturados.

## Decisão

1. **`log.filter_fields`** é uma lista de textos. O padrão são os mesmos nomes do `RedactedDebug`: `password`, `token`, `secret`, `authorization`, `api_key`, `cpf` e `card_number`.
   - Um campo é filtrado quando o nome contém um dos textos, sem diferenciar maiúsculas (`new_password`, `csrf_token`, `Api_Key`).
   - A lista configurada substitui a padrão, e uma lista vazia desliga.
   - Cada item tem de 1 a 64 letras ASCII, dígitos ou `_`, e a lista tem no máximo 64 itens. Fora disso, o boot falha com a chave no erro.
2. **O valor filtrado sai como `[FILTERED]`** nos campos dos eventos e dos spans:
   - no formato `pretty`, um formatador de campos embrulha o do `tracing-subscriber` e troca o valor na hora de escrever;
   - no formato `json`, o `tracing-subscriber` serializa os campos do evento sem passar pelo formatador de campos, então a linha pronta é filtrada: os objetos `fields`, `span` e `spans` (no span, o `name` é o nome dele, não um campo). Uma linha que não fosse um objeto JSON seria descartada em vez de sair sem filtro;
   - as linhas guardadas para o painel e para o `logs_tail` passam pela mesma lista.
3. **Uma lista por processo**, fixada pelo primeiro boot, como o próprio subscriber. O `init_tracing` público mantém a assinatura e usa a lista padrão; o boot do servidor, do worker e do agendador usa a da configuração.
4. **Custo:** com a lista vazia, os formatadores são os do `tracing-subscriber`. Com ela, cada campo custa uma comparação por item, e no `json` cada linha é lida e escrita de novo.

## Alternativas consideradas

- **Só o `RedactedDebug`:** não alcança um campo escrito com `%` ou `?` a partir de um `String`.
- **Uma camada que reescreve os eventos:** o `tracing` não permite alterar os valores de um evento; seria preciso reimplementar o formatador.
- **Escrever um formatador JSON próprio:** evitaria reler a linha, mas duplicaria o formato do `tracing-subscriber` (spans, horários, nomes dos campos) e poderia divergir dele.
- **Comparar o nome exato em vez de "contém":** `new_password` e `csrf_token` escapariam; a regra do `RedactedDebug` já é a de "contém".

## Consequências

- Um campo com nome sensível não chega ao terminal, ao coletor nem ao painel, mesmo escrito sem cuidado.
- Um campo cujo nome contém um dos textos sem ser segredo (`token_count`) também sai filtrado. A saída é renomear o campo ou trocar a lista.
- O valor dentro da mensagem (`info!("senha {}", s)`) não é filtrado: a regra vale para os campos, e a mensagem continua sendo responsabilidade de quem escreve.
