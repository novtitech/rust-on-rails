# 0181. Quebra de compatibilidade do `openapi.json`

- **Status:** Proposta
- **Data:** 2026-12-09
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0075](0075-documento-openapi.md), [ADR 0016](0016-contratos-typescript.md), [docs/08 §8.4](../08-sistema-web.md)

## Contexto

A docs/08 prevê o snapshot do OpenAPI como teste de contrato: "uma quebra de compatibilidade falha o CI e exige uma nova versão". O `rors contracts --check` já falha com qualquer diferença entre o código e o `openapi.json` versionado. Mas o `rors contracts` grava o arquivo novo sem distinguir uma operação nova, que é compatível, de uma operação removida, que quebra clientes. Depois disso, o `--check` passa, e a quebra entra no repositório sem ninguém decidir por ela.

## Decisão

1. **O `rors contracts` compara o `openapi.json` novo com o versionado** antes de gravar e recusa as quebras com `RORS-CONTRACT-006`, listando cada uma. Nada é gravado. Contam como quebra:
   - uma operação (método e caminho) removida;
   - um parâmetro removido ou que passou a ser obrigatório;
   - um corpo de requisição que passou a ser exigido;
   - um status de sucesso que mudou;
   - num esquema de `components`, uma propriedade removida ou com outro tipo (`type`, `$ref`, `format` ou `enum`);
   - nos esquemas que chegam no corpo de uma requisição, direta ou indiretamente, uma propriedade que passou a ser obrigatória.
2. **Não são quebras:** uma operação nova, um parâmetro opcional novo e um campo novo numa resposta, mesmo obrigatório.
3. **Saídas para quem precisa da mudança:**
   - publicá-la numa versão nova (`rors g api <Record> --version v2`), mantendo a antiga;
   - ou confirmar a quebra com `rors contracts --allow-breaking`, uma opção de nome explícito.
4. **O `--check` continua recusando qualquer diferença** (`RORS-CONTRACT-003`) e, quando o `openapi.json` está entre os arquivos desatualizados, lista também as quebras. O CI mostra o motivo sem rodar outro comando.
5. **Sem `openapi.json` anterior**, nada a comparar. Um arquivo anterior que não é JSON conta como quebra e exige a confirmação.
6. **A comparação é conservadora** (`rors_contract::breaking::breaking_changes`): aponta o que pode quebrar um cliente que já funciona, sem provar que nada mais quebra. Mudanças dentro de esquemas aninhados sem nome, como `oneOf` e restrições de tamanho, ficam de fora (as variantes do `oneOf` dos enums chegaram no ADR 0295).

## Alternativas consideradas

- **Só o `--check` no CI:** é o estado anterior. Regenerar o arquivo apaga a evidência.
- **Comparar com a última tag do Git:** depende do histórico e do Git instalado. O arquivo versionado já é a versão publicada para o repositório.

## Consequências

- **Positivas:** uma quebra de contrato vira uma decisão explícita, com a lista do que quebra.
- **Negativas:** a regra é por forma, não por uso. Uma quebra numa operação que ninguém usa também exige `--allow-breaking`.
