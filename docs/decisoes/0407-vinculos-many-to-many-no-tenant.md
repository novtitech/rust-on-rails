# 0407. `link` e `unlink` da `many_to_many` no escopo do tenant

- **Status:** Proposta
- **Data:** 2026-12-23
- **Autores:** @edinaldo-novti
- **Relacionados:** [ADR 0387](0387-multi-tenant-por-linha.md), [ADR 0150](0150-many-to-many.md), [docs/04](../04-camada-de-dados.md)

## Contexto

O multi-tenant por linha ([ADR 0387](0387-multi-tenant-por-linha.md)) filtra tudo o que passa pelo `QueryOf`. A escrita na tabela de junção da `many_to_many` ([ADR 0150](0150-many-to-many.md)) não passa por ele: `issues::labels.link(issue, label, &db)` gravava a linha da junção sem olhar o tenant.

Por isso, dentro do escopo do tenant A, era possível:
- ligar um ticket de A a uma etiqueta do tenant B;
- ligar um ticket de B a uma etiqueta de A;
- desligar dois Records de B.

Bastava conhecer os ids. A leitura escondia o alvo de outro tenant, mas a linha cruzada ficava gravada. Também não havia o erro `RORS-DB-044` quando faltava o escopo. Era uma escrita que falhava aberta (OWASP A01).

## Decisão

1. **Antes de gravar ou apagar a linha da junção**, `link` e `unlink` conferem cada lado cujo Record tem tenant. A conferência é um `exists` pelo `QueryOf`, na mesma conexão ou transação do chamador.
2. **O lado de outro tenant é `404` (`RORS-DB-012`)**, o mesmo de um id que não existe. Isso não revela que o id existe em outro tenant.
3. **Sem escopo, `RORS-DB-044`**, como toda escrita de um Record com tenant. Dentro de `across_tenants`, a conferência passa, como nas outras escritas.
4. **O id inexistente continua `409` (`RORS-DB-014`)** quando o lado não tem tenant. Num lado com tenant, ele vira `404`, pela conferência que vem antes da FK.
5. **Records sem tenant não pagam nada:** a decisão é tomada pela constante `Record::TENANT` e não faz consulta.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Coluna do tenant na tabela de junção | Muda o schema de toda junção existente e duplica uma informação que os dois lados já têm. A conferência pelos lados funciona com a junção como está. |
| `INSERT … SELECT` que só insere se os dois lados forem do tenant | Um comando só, mas não distingue "já ligados" (`false`) de "outro tenant" (erro): os dois inserem zero linhas. |
| Deixar como estava e documentar | A falha aberta numa escrita é o tipo de erro que o [ADR 0387](0387-multi-tenant-por-linha.md) existe para impedir. |

## Consequências

- `link` e `unlink` de um Record com tenant fazem uma ou duas consultas a mais. Em transação, as consultas e a escrita correm na mesma conexão.
- Uma `many_to_many` entre Records com tenant, chamada fora de um escopo, passa a falhar com `RORS-DB-044`. Antes, ela gravava.

## Fora deste incremento

- Linhas cruzadas gravadas antes desta mudança não são apagadas. A leitura já esconde o alvo de outro tenant.
- O `has_many(.., through = ..)` grava a junção pelo Record de junção. Se esse Record tem tenant, a escrita já é filtrada. Se não tem, a conferência fica com o app.
