# 0199. Campos esparsos aninhados

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0168](0168-campos-esparsos.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

O extrator `Fields` (ADR 0168) escolhe os campos de primeiro nível da resposta: `?fields=id,name`. Um Resource com associações (o autor de um post, as etiquetas de um produto) vem inteiro, mesmo quando o cliente quer só o nome do autor. A docs/08 prevê os campos aninhados.

## Decisão

1. **Sintaxe:** um caminho com `.` escolhe os campos de um objeto aninhado: `?fields=id,author.name`. Cada nível segue a regra de hoje (letras ASCII, dígitos e `_`), e um caminho tem no máximo 4 níveis. Os limites de 64 caminhos e 1 KiB continuam. Um nível vazio (`author.`, `.name`, `a..b`) ou o quinto nível é `400` antes da action.
2. **Listas aninhadas:** num campo que é lista de objetos, o caminho vale para cada objeto (`tags.slug`), como no primeiro nível.
3. **O campo inteiro vence:** `author` sozinho mantém o objeto inteiro, mesmo junto de `author.name`, em qualquer ordem.
4. **`null`:** um aninhado `null` (`reviewer.name` sem revisor) continua `null`, sem erro.
5. **Erros:** um nome que o objeto aninhado não tem é `400` (`RORS-WEB-400`) com o caminho inteiro (`author.senha`) e os nomes disponíveis naquele nível. Pedir campos de um valor que não é objeto (`id.valor`) é `400`.
6. **API:** `Fields::names()` devolve os caminhos como foram pedidos, e `Fields::includes("author")` é verdadeiro quando há `author` ou `author.name`, para a action decidir se carrega a associação. O OpenAPI descreve a sintaxe no parâmetro `fields`.

## Alternativas consideradas

- **A sintaxe do JSON:API (`fields[author]=name`):** o tipo de cada recurso entra na query e exige o `include`; o caminho com `.` diz a mesma coisa num parâmetro só, que o RoRs já usa.
- **Parênteses (`author(name,id)`):** mais compacto, mas exige um parser com aninhamento e escapes. O `.` cabe na regra de nomes atual.
- **Sem limite de níveis:** a recursão e a mensagem de erro cresceriam com a entrada; 4 níveis cobrem os Resources com associação de associação.

## Consequências

- O cliente pede só o que mostra também nas associações, e um campo interno do aninhado (o e-mail do autor) não sai a menos que seja pedido.
- A escolha continua sobre o JSON serializado: a action ainda carrega a associação inteira. A projeção no SQL continua planejada.
- `?fields=a.b`, antes `400`, passa a ser aceito: nenhuma resposta que funcionava muda.
